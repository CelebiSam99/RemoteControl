//! Dosya/klasör aktarımı (ayrı TLS bağlantısı üzerinde), paylaşımlı klasör gezinme.
//! Alıcı, gönderenin yolunu hiçbir zaman güvenmez: her bileşen doğrulanır.
use crate::net::{read_msg, write_msg};
use crate::proto::{DirEntry, EntryReply, FileMsg};
use anyhow::{anyhow, bail, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

pub const CHUNK: usize = 256 * 1024;
pub const PART_EXT: &str = ".rcpart";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TState {
    Running,
    Paused,
    Done,
    Cancelled,
    Failed(String),
}

/// Bir aktarımın denetimi ve ilerlemesi (arayüz ile paylaşılır).
pub struct Transfer {
    pub cancel: CancellationToken,
    paused: AtomicBool,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub files_done: AtomicU64,
    pub current: Mutex<String>,
    pub state: Mutex<TState>,
    started: Instant,
    sample: Mutex<(Instant, u64, f64)>,
}

impl Transfer {
    pub fn new() -> std::sync::Arc<Transfer> {
        std::sync::Arc::new(Transfer {
            cancel: CancellationToken::new(),
            paused: AtomicBool::new(false),
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            current: Mutex::new(String::new()),
            state: Mutex::new(TState::Running),
            started: Instant::now(),
            sample: Mutex::new((Instant::now(), 0, 0.0)),
        })
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        if *s == TState::Running {
            *s = TState::Paused;
        }
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        if *s == TState::Paused {
            *s = TState::Running;
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
        let mut s = self.state.lock().unwrap();
        if matches!(*s, TState::Running | TState::Paused) {
            *s = TState::Cancelled;
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> TState {
        self.state.lock().unwrap().clone()
    }

    fn finish(&self, r: &Result<()>) {
        let mut s = self.state.lock().unwrap();
        match r {
            Ok(()) => *s = TState::Done,
            Err(e) => {
                if self.cancel.is_cancelled() {
                    *s = TState::Cancelled
                } else {
                    *s = TState::Failed(e.to_string())
                }
            }
        }
    }

    /// (tamamlanan, toplam, bayt/sn, kalan sn). Hız üstel ortalama ile yumuşatılır.
    pub fn stats(&self) -> (u64, u64, f64, Option<u64>) {
        let done = self.done.load(Ordering::Relaxed);
        let total = self.total.load(Ordering::Relaxed);
        let mut s = self.sample.lock().unwrap();
        let dt = s.0.elapsed().as_secs_f64();
        if dt >= 0.4 {
            let inst = (done.saturating_sub(s.1)) as f64 / dt;
            s.2 = if s.2 == 0.0 { inst } else { s.2 * 0.6 + inst * 0.4 };
            s.0 = Instant::now();
            s.1 = done;
        }
        let speed = s.2;
        let eta = if speed > 1.0 && total > done { Some(((total - done) as f64 / speed) as u64) } else { None };
        (done, total, speed, eta)
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    async fn wait_if_paused(&self) -> Result<()> {
        while self.is_paused() {
            if self.cancel.is_cancelled() {
                bail!("iptal edildi");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if self.cancel.is_cancelled() {
            bail!("iptal edildi");
        }
        Ok(())
    }

    fn set_current(&self, s: &str) {
        *self.current.lock().unwrap() = s.to_string();
    }
}

// ------------------------------------------------------------------ yol güvenliği

const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn component_ok(c: &str) -> bool {
    if c.is_empty() || c == "." || c == ".." || c.len() > 255 {
        return false;
    }
    if c.ends_with('.') || c.ends_with(' ') {
        return false;
    }
    if c.chars().any(|ch| ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return false;
    }
    let stem = c.split('.').next().unwrap_or("").to_lowercase();
    !RESERVED.contains(&stem.as_str())
}

/// Karşı taraftan gelen göreli yolu doğrular ('/' ayraçlı). Hedef kökün dışına çıkamaz.
pub fn sanitize_rel(rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.len() > 4096 {
        bail!("geçersiz yol");
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() > 64 {
        bail!("yol çok derin");
    }
    let mut p = PathBuf::new();
    for c in parts {
        if !component_ok(c) {
            bail!("güvenli olmayan yol bileşeni: {c:?}");
        }
        p.push(c);
    }
    Ok(p)
}

/// Paylaşılan klasör içinde göreli bir yolu çöz (boş = kök). Sembolik bağlantı kaçışını da engeller.
pub fn resolve_shared(root: &Path, rel: &str) -> Result<PathBuf> {
    let root_c = std::fs::canonicalize(root).map_err(|_| anyhow!("paylaşılan klasör erişilemiyor"))?;
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        return Ok(root_c);
    }
    let joined = root_c.join(sanitize_rel(rel)?);
    let c = std::fs::canonicalize(&joined).map_err(|_| anyhow!("bulunamadı"))?;
    if !c.starts_with(&root_c) {
        bail!("paylaşılan klasör dışına çıkılamaz");
    }
    Ok(c)
}

pub fn list_dir(dir: &Path) -> Result<Vec<DirEntry>> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let Ok(md) = e.metadata() else { continue };
        let ft = e.file_type().ok();
        if ft.map(|t| t.is_symlink()).unwrap_or(false) {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(PART_EXT) {
            continue;
        }
        let modified = md
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        v.push(DirEntry { name, is_dir: md.is_dir(), size: if md.is_dir() { 0 } else { md.len() }, modified });
    }
    v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(v)
}

fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for i in 1..10_000 {
        let c = p.with_file_name(format!("{stem} ({i}){ext}"));
        if !c.exists() {
            return c;
        }
    }
    p.to_path_buf()
}

// ------------------------------------------------------------------ gönderme

#[derive(Clone, Debug)]
pub struct PlanItem {
    pub abs: PathBuf,
    pub rel: String,
    pub is_dir: bool,
    pub size: u64,
}

fn walk(abs: &Path, rel: String, out: &mut Vec<PlanItem>, depth: usize) -> Result<()> {
    if depth > 60 {
        return Ok(());
    }
    let md = std::fs::symlink_metadata(abs)?;
    if md.file_type().is_symlink() {
        return Ok(()); // sembolik bağlantılar izlenmez
    }
    if md.is_dir() {
        out.push(PlanItem { abs: abs.to_path_buf(), rel: rel.clone(), is_dir: true, size: 0 });
        let mut kids: Vec<_> = std::fs::read_dir(abs)?.filter_map(|e| e.ok()).collect();
        kids.sort_by_key(|e| e.file_name());
        for k in kids {
            let name = k.file_name().to_string_lossy().to_string();
            if !component_ok(&name) || name.ends_with(PART_EXT) {
                continue; // alıcının kabul etmeyeceği adlar atlanır
            }
            walk(&k.path(), format!("{rel}/{name}"), out, depth + 1)?;
        }
    } else if md.is_file() {
        out.push(PlanItem { abs: abs.to_path_buf(), rel, is_dir: false, size: md.len() });
    }
    Ok(())
}

pub fn make_plan(paths: &[PathBuf]) -> Result<(Vec<PlanItem>, u64)> {
    let mut items = Vec::new();
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| anyhow!("ad alınamadı: {}", p.display()))?;
        if !component_ok(&name) {
            bail!("aktarılamayan dosya adı: {name}");
        }
        walk(p, name, &mut items, 0)?;
    }
    let total = items.iter().map(|i| i.size).sum();
    Ok((items, total))
}

pub async fn send_stream<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, items: &[PlanItem], tr: &Transfer) -> Result<()> {
    let r = send_inner(s, items, tr).await;
    if r.is_err() {
        let _ = write_msg(s, &FileMsg::Cancel).await;
    }
    tr.finish(&r);
    r
}

async fn cancellable_read<S: AsyncRead + Unpin>(s: &mut S, tr: &Transfer) -> Result<FileMsg> {
    tokio::select! {
        _ = tr.cancel.cancelled() => bail!("iptal edildi"),
        m = read_msg::<_, FileMsg>(s) => m,
    }
}

async fn send_inner<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, items: &[PlanItem], tr: &Transfer) -> Result<()> {
    let total: u64 = items.iter().map(|i| i.size).sum();
    tr.total.store(total, Ordering::SeqCst);
    write_msg(s, &FileMsg::Plan { total }).await?;
    let mut buf = vec![0u8; CHUNK];
    for it in items {
        tr.wait_if_paused().await?;
        tr.set_current(&it.rel);
        write_msg(s, &FileMsg::Entry { rel: it.rel.clone(), size: it.size, is_dir: it.is_dir }).await?;
        let reply = match cancellable_read(s, tr).await? {
            FileMsg::EntryReply(r) => r,
            FileMsg::Error(e) => bail!("karşı taraf: {e}"),
            FileMsg::Cancel => bail!("karşı taraf iptal etti"),
            _ => bail!("beklenmeyen yanıt"),
        };
        let resume = match reply {
            EntryReply::Accept { resume_from } => resume_from,
            EntryReply::Skip => {
                tr.done.fetch_add(it.size, Ordering::SeqCst);
                continue;
            }
            EntryReply::Reject(m) => bail!("karşı taraf reddetti ({}): {m}", it.rel),
        };
        if it.is_dir {
            continue;
        }
        if resume > it.size {
            bail!("geçersiz devam konumu");
        }
        let mut f = tokio::fs::File::open(&it.abs).await.map_err(|e| anyhow!("{} açılamadı: {e}", it.rel))?;
        let mut hasher = Sha256::new();
        // devam: önceki kısmı yalnızca özet için oku
        let mut left = resume;
        while left > 0 {
            let n = f.read(&mut buf[..(left as usize).min(CHUNK)]).await?;
            if n == 0 {
                bail!("dosya kısaldı: {}", it.rel);
            }
            hasher.update(&buf[..n]);
            left -= n as u64;
        }
        tr.done.fetch_add(resume, Ordering::SeqCst);
        let mut remaining = it.size - resume;
        while remaining > 0 {
            tr.wait_if_paused().await?;
            let want = (remaining as usize).min(CHUNK);
            let n = f.read(&mut buf[..want]).await?;
            if n == 0 {
                bail!("dosya aktarım sırasında kısaldı: {}", it.rel);
            }
            hasher.update(&buf[..n]);
            write_msg(s, &FileMsg::Data(buf[..n].to_vec())).await?;
            remaining -= n as u64;
            tr.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        write_msg(s, &FileMsg::EntryEnd { sha256: hasher.finalize().into() }).await?;
        match cancellable_read(s, tr).await? {
            FileMsg::EntryResult { ok: true, .. } => {
                tr.files_done.fetch_add(1, Ordering::Relaxed);
            }
            FileMsg::EntryResult { ok: false, msg } => bail!("bütünlük/yazma hatası ({}): {msg}", it.rel),
            FileMsg::Error(e) => bail!("karşı taraf: {e}"),
            _ => bail!("beklenmeyen yanıt"),
        }
    }
    write_msg(s, &FileMsg::Done).await?;
    Ok(())
}

// ------------------------------------------------------------------ alma

#[derive(Debug, Default, Clone)]
pub struct ReceiveSummary {
    pub files: u64,
    pub bytes: u64,
    pub saved: Vec<PathBuf>,
}

pub async fn receive_stream<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    dest_root: &Path,
    tr: &Transfer,
) -> Result<ReceiveSummary> {
    let r = receive_inner(s, dest_root, tr).await;
    if let Err(e) = &r {
        let _ = write_msg(s, &FileMsg::Error(e.to_string())).await;
    }
    tr.finish(&r.as_ref().map(|_| ()).map_err(|e| anyhow!(e.to_string())));
    r
}

async fn recv_msg<S: AsyncRead + Unpin>(s: &mut S, tr: &Transfer) -> Result<FileMsg> {
    // Duraklatıldığında okumayı bırak: TCP geri basıncı göndereni de durdurur.
    tr.wait_if_paused().await?;
    cancellable_read(s, tr).await
}

async fn receive_inner<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, dest_root: &Path, tr: &Transfer) -> Result<ReceiveSummary> {
    tokio::fs::create_dir_all(dest_root).await.map_err(|e| anyhow!("hedef klasör oluşturulamadı: {e}"))?;
    let mut sum = ReceiveSummary::default();
    match recv_msg(s, tr).await? {
        FileMsg::Plan { total } => tr.total.store(total, Ordering::SeqCst),
        FileMsg::Error(e) => bail!("karşı taraf: {e}"),
        _ => bail!("aktarım planı bekleniyordu"),
    }
    loop {
        match recv_msg(s, tr).await? {
            FileMsg::Done => return Ok(sum),
            FileMsg::Cancel => bail!("karşı taraf iptal etti"),
            FileMsg::Error(e) => bail!("karşı taraf: {e}"),
            FileMsg::Entry { rel, size, is_dir } => {
                let relp = match sanitize_rel(&rel) {
                    Ok(p) => p,
                    Err(e) => {
                        write_msg(s, &FileMsg::EntryReply(EntryReply::Reject(e.to_string()))).await?;
                        bail!("güvenlik: {e}");
                    }
                };
                tr.set_current(&rel);
                let target = dest_root.join(&relp);
                if is_dir {
                    tokio::fs::create_dir_all(&target).await?;
                    write_msg(s, &FileMsg::EntryReply(EntryReply::Accept { resume_from: 0 })).await?;
                    continue;
                }
                if let Some(parent) = target.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                let part = PathBuf::from(format!("{}{}", target.display(), PART_EXT));
                let mut resume = match tokio::fs::metadata(&part).await {
                    Ok(m) if m.is_file() && m.len() <= size => m.len(),
                    Ok(_) => {
                        let _ = tokio::fs::remove_file(&part).await;
                        0
                    }
                    Err(_) => 0,
                };
                let mut hasher = Sha256::new();
                if resume > 0 {
                    // Mevcut kısmın özetini devam ettir
                    let mut f = tokio::fs::File::open(&part).await?;
                    let mut b = vec![0u8; CHUNK];
                    let mut left = resume;
                    while left > 0 {
                        let n = f.read(&mut b[..(left as usize).min(CHUNK)]).await?;
                        if n == 0 {
                            resume -= left;
                            break;
                        }
                        hasher.update(&b[..n]);
                        left -= n as u64;
                    }
                }
                write_msg(s, &FileMsg::EntryReply(EntryReply::Accept { resume_from: resume })).await?;
                let mut out = tokio::fs::OpenOptions::new().create(true).write(true).open(&part).await?;
                out.set_len(resume).await?;
                out.seek(std::io::SeekFrom::Start(resume)).await?;
                let mut written = resume;
                tr.done.fetch_add(resume, Ordering::SeqCst);
                loop {
                    match recv_msg(s, tr).await? {
                        FileMsg::Data(b) => {
                            written += b.len() as u64;
                            if written > size {
                                bail!("beklenenden fazla veri: {rel}");
                            }
                            hasher.update(&b);
                            out.write_all(&b).await?;
                            tr.done.fetch_add(b.len() as u64, Ordering::Relaxed);
                        }
                        FileMsg::EntryEnd { sha256 } => {
                            out.flush().await?;
                            drop(out);
                            let got: [u8; 32] = hasher.finalize().into();
                            if written != size || got != sha256 {
                                let _ = tokio::fs::remove_file(&part).await;
                                write_msg(s, &FileMsg::EntryResult { ok: false, msg: "özet uyuşmuyor".into() }).await?;
                                bail!("dosya bütünlüğü doğrulanamadı: {rel}");
                            }
                            let final_path = unique_path(&target);
                            tokio::fs::rename(&part, &final_path).await?;
                            write_msg(s, &FileMsg::EntryResult { ok: true, msg: final_path.display().to_string() }).await?;
                            sum.files += 1;
                            sum.bytes += size;
                            sum.saved.push(final_path);
                            tr.files_done.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                        FileMsg::Cancel => bail!("karşı taraf iptal etti"),
                        FileMsg::Error(e) => bail!("karşı taraf: {e}"),
                        _ => bail!("beklenmeyen mesaj"),
                    }
                }
            }
            _ => bail!("beklenmeyen mesaj"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngCore;
    use tokio::io::duplex;

    #[test]
    fn sanitize_blocks_traversal() {
        for bad in ["../x", "a/../../x", "/etc/passwd", "C:/x", "a\\b", "a/./b", "", "CON", "nul.txt", "a/b:c", "x.", "a//b"] {
            assert!(sanitize_rel(bad).is_err(), "{bad:?} reddedilmeli");
        }
        assert!(sanitize_rel("klasör/dosya (1).txt").is_ok());
        assert!(sanitize_rel("Türkçe/ğüşıöç İĞÜŞÖÇ.docx").is_ok());
    }

    #[test]
    fn shared_resolution_cannot_escape() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("pay");
        std::fs::create_dir_all(root.join("alt")).unwrap();
        std::fs::write(d.path().join("gizli.txt"), b"x").unwrap();
        std::fs::write(root.join("alt/a.txt"), b"x").unwrap();
        assert!(resolve_shared(&root, "alt/a.txt").is_ok());
        assert!(resolve_shared(&root, "../gizli.txt").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path().join("gizli.txt"), root.join("link.txt")).unwrap();
            assert!(resolve_shared(&root, "link.txt").is_err(), "symlink kaçışı engellenmeli");
        }
    }

    fn mk_tree(root: &Path) -> Vec<PathBuf> {
        let mut r = rand::thread_rng();
        std::fs::create_dir_all(root.join("proje/alt/derin")).unwrap();
        let mut big = vec![0u8; 3 * 1024 * 1024 + 123];
        r.fill_bytes(&mut big);
        std::fs::write(root.join("proje/buyuk.bin"), &big).unwrap();
        std::fs::write(root.join("proje/alt/küçük ğ.txt"), "merhaba").unwrap();
        std::fs::write(root.join("proje/alt/derin/bos.dat"), b"").unwrap();
        std::fs::write(root.join("tek.txt"), "tek dosya").unwrap();
        vec![root.join("proje"), root.join("tek.txt")]
    }

    fn same(a: &Path, b: &Path) -> bool {
        std::fs::read(a).unwrap() == std::fs::read(b).unwrap()
    }

    #[tokio::test]
    async fn folder_roundtrip_with_integrity() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let paths = mk_tree(src.path());
        let (items, total) = make_plan(&paths).unwrap();
        let (mut a, mut b) = duplex(1 << 20);
        let ts = Transfer::new();
        let tr = Transfer::new();
        let d2 = dst.path().to_path_buf();
        let tr2 = tr.clone();
        let rx = tokio::spawn(async move { receive_stream(&mut b, &d2, &tr2).await });
        send_stream(&mut a, &items, &ts).await.unwrap();
        let sum = rx.await.unwrap().unwrap();
        assert_eq!(sum.files, 4);
        assert_eq!(ts.done.load(Ordering::SeqCst), total);
        assert_eq!(ts.state(), TState::Done);
        assert!(same(&src.path().join("proje/buyuk.bin"), &dst.path().join("proje/buyuk.bin")));
        assert!(same(&src.path().join("proje/alt/küçük ğ.txt"), &dst.path().join("proje/alt/küçük ğ.txt")));
        assert!(dst.path().join("proje/alt/derin/bos.dat").exists());
        assert!(same(&src.path().join("tek.txt"), &dst.path().join("tek.txt")));
    }

    #[tokio::test]
    async fn cancel_then_resume_completes_correctly() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let mut r = rand::thread_rng();
        let mut big = vec![0u8; 8 * 1024 * 1024];
        r.fill_bytes(&mut big);
        std::fs::write(src.path().join("dev.bin"), &big).unwrap();
        let (items, _) = make_plan(&[src.path().join("dev.bin")]).unwrap();

        // 1. deneme: yarıda iptal
        {
            let (mut a, mut b) = duplex(64 * 1024);
            let ts = Transfer::new();
            let tr = Transfer::new();
            let d2 = dst.path().to_path_buf();
            let tr2 = tr.clone();
            let ts2 = ts.clone();
            let rx = tokio::spawn(async move { receive_stream(&mut b, &d2, &tr2).await });
            let items2 = items.clone();
            let tx = tokio::spawn(async move { send_stream(&mut a, &items2, &ts2).await });
            loop {
                if ts.done.load(Ordering::Relaxed) > 2 * 1024 * 1024 {
                    ts.cancel();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            assert!(tx.await.unwrap().is_err());
            assert!(rx.await.unwrap().is_err());
            assert_eq!(ts.state(), TState::Cancelled);
        }
        let part = dst.path().join(format!("dev.bin{PART_EXT}"));
        let plen = std::fs::metadata(&part).expect(".rcpart kalmalı").len();
        assert!(plen > 0 && plen < big.len() as u64);
        assert!(!dst.path().join("dev.bin").exists(), "yarım dosya nihai adla görünmemeli");

        // 2. deneme: kaldığı yerden devam
        let (mut a, mut b) = duplex(1 << 20);
        let ts = Transfer::new();
        let tr = Transfer::new();
        let d2 = dst.path().to_path_buf();
        let tr2 = tr.clone();
        let rx = tokio::spawn(async move { receive_stream(&mut b, &d2, &tr2).await });
        send_stream(&mut a, &items, &ts).await.unwrap();
        rx.await.unwrap().unwrap();
        assert_eq!(std::fs::read(dst.path().join("dev.bin")).unwrap(), big);
        assert!(!part.exists());
    }

    #[tokio::test]
    async fn receiver_rejects_wrong_hash_and_traversal() {
        // yanlış özet
        let dst = tempfile::tempdir().unwrap();
        let (mut a, mut b) = duplex(1 << 16);
        let tr = Transfer::new();
        let d2 = dst.path().to_path_buf();
        let rx = tokio::spawn(async move { receive_stream(&mut b, &d2, &tr).await });
        write_msg(&mut a, &FileMsg::Plan { total: 3 }).await.unwrap();
        write_msg(&mut a, &FileMsg::Entry { rel: "x.txt".into(), size: 3, is_dir: false }).await.unwrap();
        let _: FileMsg = read_msg(&mut a).await.unwrap();
        write_msg(&mut a, &FileMsg::Data(b"abc".to_vec())).await.unwrap();
        write_msg(&mut a, &FileMsg::EntryEnd { sha256: [7u8; 32] }).await.unwrap();
        match read_msg::<_, FileMsg>(&mut a).await.unwrap() {
            FileMsg::EntryResult { ok, .. } => assert!(!ok),
            m => panic!("beklenmeyen: {m:?}"),
        }
        assert!(rx.await.unwrap().is_err());
        assert!(!dst.path().join("x.txt").exists());

        // yol geçişi
        let (mut a, mut b) = duplex(1 << 16);
        let tr = Transfer::new();
        let d2 = dst.path().to_path_buf();
        let rx = tokio::spawn(async move { receive_stream(&mut b, &d2, &tr).await });
        write_msg(&mut a, &FileMsg::Plan { total: 1 }).await.unwrap();
        write_msg(&mut a, &FileMsg::Entry { rel: "../kacis.txt".into(), size: 1, is_dir: false }).await.unwrap();
        match read_msg::<_, FileMsg>(&mut a).await.unwrap() {
            FileMsg::EntryReply(EntryReply::Reject(_)) => {}
            m => panic!("reddedilmeliydi: {m:?}"),
        }
        assert!(rx.await.unwrap().is_err());
        assert!(!dst.path().parent().unwrap().join("kacis.txt").exists());
    }

    #[tokio::test]
    async fn pause_blocks_progress() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("f.bin"), vec![1u8; 6 * 1024 * 1024]).unwrap();
        let (items, _) = make_plan(&[src.path().join("f.bin")]).unwrap();
        let (mut a, mut b) = duplex(64 * 1024);
        let ts = Transfer::new();
        let tr = Transfer::new();
        let d2 = dst.path().to_path_buf();
        let tr2 = tr.clone();
        let rx = tokio::spawn(async move { receive_stream(&mut b, &d2, &tr2).await });
        let ts2 = ts.clone();
        let tx = tokio::spawn(async move { send_stream(&mut a, &items, &ts2).await });
        while ts.done.load(Ordering::Relaxed) < 512 * 1024 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        ts.pause();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let d1 = ts.done.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let d2v = ts.done.load(Ordering::Relaxed);
        assert!(d2v - d1 <= CHUNK as u64, "duraklatılmışken ilerlememeli ({d1} -> {d2v})");
        assert_eq!(ts.state(), TState::Paused);
        ts.resume();
        tx.await.unwrap().unwrap();
        rx.await.unwrap().unwrap();
        assert_eq!(std::fs::metadata(dst.path().join("f.bin")).unwrap().len(), 6 * 1024 * 1024);
    }
}
