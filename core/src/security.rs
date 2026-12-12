//! Parola türetme, challenge-response, IP kuralları ve kaba kuvvet engelleme.
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

type HmacSha256 = Hmac<Sha256>;

pub const PBKDF2_ITERS: u32 = 120_000;

pub fn derive_key(password: &str, salt: &[u8], iters: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iters, &mut out);
    out
}

fn mac_for(key: &[u8; 32], nonce: &[u8; 32], fp: &[u8; 32]) -> HmacSha256 {
    let mut m = <HmacSha256 as Mac>::new_from_slice(key).expect("hmac anahtar");
    m.update(b"rc-auth-v1");
    m.update(nonce);
    // TLS sertifika parmak izine bağlama: ortadaki adam saldırısında MAC tutmaz.
    m.update(fp);
    m
}

pub fn auth_mac(key: &[u8; 32], nonce: &[u8; 32], fp: &[u8; 32]) -> [u8; 32] {
    mac_for(key, nonce, fp).finalize().into_bytes().into()
}

/// Sabit zamanlı doğrulama.
pub fn verify_mac(key: &[u8; 32], nonce: &[u8; 32], fp: &[u8; 32], mac: &[u8; 32]) -> bool {
    mac_for(key, nonce, fp).verify_slice(mac).is_ok()
}

fn ipv4_cidr_match(rule: &str, ip: IpAddr) -> Option<bool> {
    let (net, bits) = rule.split_once('/')?;
    let net: std::net::Ipv4Addr = net.trim().parse().ok()?;
    let bits: u32 = bits.trim().parse().ok()?;
    if bits > 32 {
        return None;
    }
    let ip = match ip {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(v6) => v6.to_ipv4_mapped()?,
    };
    let mask: u32 = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
    Some((u32::from(net) & mask) == (u32::from(ip) & mask))
}

/// Kural biçimleri: tam IP ("192.168.1.5"), CIDR ("192.168.1.0/24"), önek ("192.168.1.").
pub fn rule_matches(rule: &str, ip: IpAddr) -> bool {
    let rule = rule.trim();
    if rule.is_empty() {
        return false;
    }
    if rule.contains('/') {
        return ipv4_cidr_match(rule, ip).unwrap_or(false);
    }
    if let Ok(r) = rule.parse::<IpAddr>() {
        return r == ip;
    }
    ip.to_string().starts_with(rule)
}

/// Engel listesi önceliklidir. İzin listesi boşsa herkese izin verilir.
pub fn ip_allowed(ip: IpAddr, allow: &[String], block: &[String]) -> bool {
    if block.iter().any(|r| rule_matches(r, ip)) {
        return false;
    }
    allow.is_empty() || allow.iter().any(|r| rule_matches(r, ip))
}

struct Entry {
    fails: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

/// IP başına başarısız deneme sayacı.
pub struct Lockout {
    map: Mutex<HashMap<IpAddr, Entry>>,
    pub max_fails: u32,
    pub window: Duration,
    pub lock_for: Duration,
}

impl Default for Lockout {
    fn default() -> Self {
        Self::new(5, Duration::from_secs(300), Duration::from_secs(300))
    }
}

impl Lockout {
    pub fn new(max_fails: u32, window: Duration, lock_for: Duration) -> Self {
        Self { map: Mutex::new(HashMap::new()), max_fails, window, lock_for }
    }

    /// Err(kalan_saniye) dönerse IP geçici olarak engellidir.
    pub fn check(&self, ip: IpAddr) -> Result<(), u64> {
        let mut m = self.map.lock().unwrap();
        if let Some(e) = m.get_mut(&ip) {
            if let Some(until) = e.locked_until {
                let now = Instant::now();
                if now < until {
                    return Err((until - now).as_secs() + 1);
                }
                m.remove(&ip);
            }
        }
        Ok(())
    }

    /// Başarısız denemeyi kaydeder; kilitlendiyse true döner.
    pub fn fail(&self, ip: IpAddr) -> bool {
        let mut m = self.map.lock().unwrap();
        let now = Instant::now();
        let e = m.entry(ip).or_insert(Entry { fails: 0, window_start: now, locked_until: None });
        if now.duration_since(e.window_start) > self.window {
            e.fails = 0;
            e.window_start = now;
        }
        e.fails += 1;
        if e.fails >= self.max_fails {
            e.locked_until = Some(now + self.lock_for);
            true
        } else {
            false
        }
    }

    pub fn success(&self, ip: IpAddr) {
        self.map.lock().unwrap().remove(&ip);
    }
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    use rand::RngCore;
    let mut b = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b
}

/// Okunabilir, karışmayan karakterlerden rastgele parola.
pub fn random_password(len: usize) -> String {
    use rand::Rng;
    const CH: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut r = rand::rngs::OsRng;
    (0..len).map(|_| CH[r.gen_range(0..CH.len())] as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_roundtrip_and_binding() {
        let k = derive_key("parola", b"tuz", 1000);
        let n = random_bytes::<32>();
        let fp = random_bytes::<32>();
        let m = auth_mac(&k, &n, &fp);
        assert!(verify_mac(&k, &n, &fp, &m));
        let other_fp = random_bytes::<32>();
        assert!(!verify_mac(&k, &n, &other_fp, &m), "farklı sertifika kabul edilmemeli");
        let k2 = derive_key("yanlis", b"tuz", 1000);
        assert!(!verify_mac(&k2, &n, &fp, &m));
    }

    #[test]
    fn ip_rules() {
        let ip: IpAddr = "192.168.1.77".parse().unwrap();
        assert!(ip_allowed(ip, &[], &[]));
        assert!(ip_allowed(ip, &["192.168.1.0/24".into()], &[]));
        assert!(!ip_allowed(ip, &["10.0.0.0/8".into()], &[]));
        assert!(ip_allowed(ip, &["192.168.1.".into()], &[]));
        assert!(ip_allowed(ip, &["192.168.1.77".into()], &[]));
        assert!(!ip_allowed(ip, &[], &["192.168.1.77".into()]));
        assert!(!ip_allowed(ip, &["192.168.1.0/24".into()], &["192.168.1.64/26".into()]));
    }

    #[test]
    fn lockout_after_failures() {
        let l = Lockout::new(3, Duration::from_secs(60), Duration::from_secs(60));
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert!(l.check(ip).is_ok());
        assert!(!l.fail(ip));
        assert!(!l.fail(ip));
        assert!(l.fail(ip));
        assert!(l.check(ip).is_err());
        l.success(ip);
        assert!(l.check(ip).is_ok());
    }
}
