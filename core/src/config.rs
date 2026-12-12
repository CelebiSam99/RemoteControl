//! Yerel ayarlar, cihaz kimliği, denetim kaydı. Her şey yerel diskte tutulur.
use crate::security;
use crate::tls::Identity;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TrustedDevice {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RecentEntry {
    pub addr: String,
    pub host_id: String,
    pub name: String,
    pub alias: String,
    pub favorite: bool,
    pub last_connected: i64,
    pub last_duration_secs: u64,
    pub total_secs: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub device_id: String,
    pub device_name: String,
    pub language: String,
    pub dark_theme: bool,
    pub pw_salt: String,
    pub pw_key: String,
    pub pw_iters: u32,
    pub require_approval: bool,
    pub allow_ips: Vec<String>,
    pub block_ips: Vec<String>,
    pub trusted_devices: Vec<TrustedDevice>,
    pub recent: Vec<RecentEntry>,
    pub shared_folder: String,
    pub inbox_folder: String,
    pub perm_control: bool,
    pub perm_clipboard: bool,
    pub perm_files: bool,
    pub listen_port: u16,
    pub host_enabled: bool,
    pub max_fps: u8,
    pub cert_hex: String,
    pub key_hex: String,
    /// Görüntüleyici tarafı: cihaz kimliği -> sabitlenmiş sertifika parmak izi (TOFU)
    pub pinned: Vec<(String, String)>,
    #[serde(default)]
    pub auto_start: bool,
}

pub fn new_device_id() -> String {
    use rand::Rng;
    let n: u32 = rand::rngs::OsRng.gen_range(100_000_000..1_000_000_000);
    n.to_string()
}

pub fn format_id(id: &str) -> String {
    if id.len() == 9 {
        format!("{} {} {}", &id[..3], &id[3..6], &id[6..])
    } else {
        id.to_string()
    }
}

impl Config {
    fn fresh(inbox: String) -> (Config, String) {
        let pw = security::random_password(8);
        let salt = security::random_bytes::<16>();
        let key = security::derive_key(&pw, &salt, security::PBKDF2_ITERS);
        let name = hostname::get().ok().and_then(|h| h.into_string().ok()).unwrap_or_else(|| "Bilgisayar".into());
        let id = Identity::generate(&name).expect("sertifika");
        (
            Config {
                device_id: new_device_id(),
                device_name: name,
                language: "tr".into(),
                dark_theme: true,
                pw_salt: hex::encode(salt),
                pw_key: hex::encode(key),
                pw_iters: security::PBKDF2_ITERS,
                require_approval: true,
                allow_ips: vec![],
                block_ips: vec![],
                trusted_devices: vec![],
                recent: vec![],
                shared_folder: String::new(),
                inbox_folder: inbox,
                perm_control: true,
                perm_clipboard: true,
                perm_files: true,
                listen_port: crate::proto::DEFAULT_PORT,
                host_enabled: true,
                max_fps: 30,
                cert_hex: hex::encode(&id.cert_der),
                key_hex: hex::encode(&id.key_der),
                pinned: vec![],
                auto_start: false,
            },
            pw,
        )
    }

    pub fn identity(&self) -> Result<Identity> {
        Ok(Identity { cert_der: hex::decode(&self.cert_hex)?, key_der: hex::decode(&self.key_hex)? })
    }

    pub fn password_key(&self) -> Result<[u8; 32]> {
        let v = hex::decode(&self.pw_key)?;
        v.try_into().map_err(|_| anyhow::anyhow!("bozuk parola anahtarı"))
    }

    pub fn salt(&self) -> Result<Vec<u8>> {
        Ok(hex::decode(&self.pw_salt)?)
    }

    pub fn set_password(&mut self, password: &str) {
        let salt = security::random_bytes::<16>();
        self.pw_salt = hex::encode(salt);
        self.pw_iters = security::PBKDF2_ITERS;
        self.pw_key = hex::encode(security::derive_key(password, &salt, self.pw_iters));
    }
}

pub struct ConfigStore {
    pub dir: PathBuf,
    inner: Mutex<Config>,
    /// İlk çalıştırmada üretilen parola (yalnız bellekte, bir kez gösterilir).
    pub initial_password: Mutex<Option<String>>,
}

/// Taşınabilir mod: exe adında "Portable" geçiyorsa ya da exe yanında `portable.flag` varsa
/// veriler exe klasöründeki `RemoteControlData` içinde tutulur; aksi halde %APPDATA%.
pub fn default_data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if let Some(parent) = exe.parent() {
            if name.contains("portable") || parent.join("portable.flag").exists() {
                return parent.join("RemoteControlData");
            }
        }
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("RemoteControl")
}

impl ConfigStore {
    pub fn open(dir: &Path) -> Result<Arc<ConfigStore>> {
        std::fs::create_dir_all(dir).with_context(|| format!("klasör oluşturulamadı: {}", dir.display()))?;
        let path = dir.join("config.json");
        let default_inbox = dirs::download_dir()
            .unwrap_or_else(|| dir.to_path_buf())
            .join("RemoteControl-Gelen")
            .to_string_lossy()
            .to_string();
        let (cfg, init_pw) = if path.exists() {
            let txt = std::fs::read_to_string(&path)?;
            match serde_json::from_str::<Config>(&txt) {
                Ok(c) => (c, None),
                Err(e) => {
                    // Bozuk dosyayı yedekle ve yeniden başla (çökme sonrası güvenli toparlanma).
                    let _ = std::fs::rename(&path, dir.join("config.bozuk.json"));
                    eprintln!("config okunamadı ({e}); yedeklendi, yeniden oluşturuluyor");
                    let (c, pw) = Config::fresh(default_inbox);
                    (c, Some(pw))
                }
            }
        } else {
            let (c, pw) = Config::fresh(default_inbox);
            (c, Some(pw))
        };
        let store = Arc::new(ConfigStore { dir: dir.to_path_buf(), inner: Mutex::new(cfg), initial_password: Mutex::new(init_pw) });
        store.save()?;
        Ok(store)
    }

    pub fn get(&self) -> Config {
        self.inner.lock().unwrap().clone()
    }

    pub fn update<R>(&self, f: impl FnOnce(&mut Config) -> R) -> R {
        let r = f(&mut self.inner.lock().unwrap());
        if let Err(e) = self.save() {
            eprintln!("config kaydedilemedi: {e}");
        }
        r
    }

    pub fn save(&self) -> Result<()> {
        let cfg = self.inner.lock().unwrap().clone();
        let txt = serde_json::to_string_pretty(&cfg)?;
        // Atomik yazım: yarım dosya kalmasın.
        let tmp = self.dir.join("config.json.tmp");
        std::fs::write(&tmp, txt)?;
        std::fs::rename(&tmp, self.dir.join("config.json"))?;
        Ok(())
    }

    /// Bağlantı denetim kaydı (başarılı ve başarısız).
    pub fn audit(&self, kind: &str, ip: &str, who: &str, detail: &str) -> String {
        let line = format!(
            "{} | {} | {} | {} | {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            kind,
            ip,
            who.replace('|', "/"),
            detail.replace(['\n', '|'], " ")
        );
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("connections.log")) {
            let _ = writeln!(f, "{line}");
        }
        line
    }

    pub fn note_recent(&self, addr: &str, host_id: &str, name: &str, secs: u64) {
        let now = chrono::Local::now().timestamp();
        self.update(|c| {
            if let Some(r) = c.recent.iter_mut().find(|r| r.addr == addr || (!host_id.is_empty() && r.host_id == host_id)) {
                r.addr = addr.to_string();
                r.host_id = host_id.to_string();
                r.name = name.to_string();
                r.last_connected = now;
                r.last_duration_secs = secs;
                r.total_secs += secs;
            } else {
                c.recent.push(RecentEntry {
                    addr: addr.into(),
                    host_id: host_id.into(),
                    name: name.into(),
                    alias: String::new(),
                    favorite: false,
                    last_connected: now,
                    last_duration_secs: secs,
                    total_secs: secs,
                });
            }
            c.recent.sort_by(|a, b| b.favorite.cmp(&a.favorite).then(b.last_connected.cmp(&a.last_connected)));
            c.recent.truncate(50);
        });
    }
}
