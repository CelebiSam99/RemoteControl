//! Yerel ağ cihaz keşfi: UDP yayın (broadcast). Merkezi sunucu, mDNS kütüphanesi veya internet gerekmez.
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const MAGIC: &str = "RC-DISCOVERY-1";

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Beacon {
    magic: String,
    id: String,
    name: String,
    port: u16,
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub addr: SocketAddr,
    pub last_seen: Instant,
}

pub type PeerMap = Arc<Mutex<HashMap<String, Peer>>>;

pub struct Discovery {
    pub peers: PeerMap,
    cancel: CancellationToken,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn bind_udp(port: u16) -> std::io::Result<std::net::UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    s.set_broadcast(true)?;
    s.bind(&SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)).into())?;
    s.set_nonblocking(true)?;
    Ok(s.into())
}

/// Yayın hedefleri: genel yayın + her arayüzün yönlendirilmiş yayın adresi.
pub fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    let mut v = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port)];
    if let Ok(ifs) = if_addrs::get_if_addrs() {
        for i in ifs {
            if let if_addrs::IfAddr::V4(a) = i.addr {
                if a.ip.is_loopback() {
                    continue;
                }
                let b = a.broadcast.unwrap_or_else(|| {
                    let ip = u32::from(a.ip);
                    let mask = u32::from(a.netmask);
                    Ipv4Addr::from(ip | !mask)
                });
                let sa = SocketAddr::new(IpAddr::V4(b), port);
                if !v.contains(&sa) {
                    v.push(sa);
                }
            }
        }
    }
    v
}

impl Discovery {
    /// `disc_port`: UDP keşif portu. `extra_targets`: ek hedefler (testlerde 127.0.0.1 için).
    pub fn start(
        id: String,
        name: String,
        tcp_port: u16,
        disc_port: u16,
        extra_targets: Vec<SocketAddr>,
    ) -> std::io::Result<Discovery> {
        let std_sock = bind_udp(disc_port)?;
        let sock = Arc::new(tokio::net::UdpSocket::from_std(std_sock)?);
        let peers: PeerMap = Arc::new(Mutex::new(HashMap::new()));
        let cancel = CancellationToken::new();

        // Yayıncı
        {
            let sock = sock.clone();
            let cancel = cancel.clone();
            let beacon = serde_json::to_vec(&Beacon { magic: MAGIC.into(), id: id.clone(), name, port: tcp_port }).unwrap();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(2));
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = tick.tick() => {
                            // Ağ arayüzleri değişebilir; her turda yeniden hesapla.
                            let mut targets = broadcast_targets(disc_port);
                            targets.extend(extra_targets.iter().cloned());
                            for t in targets {
                                let _ = sock.send_to(&beacon, t).await;
                            }
                        }
                    }
                }
            });
        }
        // Dinleyici
        {
            let peers = peers.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        r = sock.recv_from(&mut buf) => {
                            let Ok((n, from)) = r else { continue };
                            let Ok(b) = serde_json::from_slice::<Beacon>(&buf[..n]) else { continue };
                            if b.magic != MAGIC || b.id == id || b.name.len() > 128 || b.id.len() > 32 { continue; }
                            let mut m = peers.lock().unwrap();
                            m.insert(b.id.clone(), Peer {
                                id: b.id, name: b.name,
                                addr: SocketAddr::new(from.ip(), b.port),
                                last_seen: Instant::now(),
                            });
                            m.retain(|_, p| p.last_seen.elapsed() < Duration::from_secs(10));
                        }
                    }
                }
            });
        }
        Ok(Discovery { peers, cancel })
    }

    /// Son 8 saniyede görülen cihazlar, ada göre sıralı.
    pub fn list(&self) -> Vec<Peer> {
        let mut v: Vec<Peer> = self
            .peers
            .lock()
            .unwrap()
            .values()
            .filter(|p| p.last_seen.elapsed() < Duration::from_secs(8))
            .cloned()
            .collect();
        v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        v
    }
}
