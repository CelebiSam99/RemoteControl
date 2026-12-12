//! Görüntüleyici (uzak bilgisayarı gören/kontrol eden taraf).
use crate::clip::ClipSync;
use crate::codec::{decode_rect, DecodedRect};
use crate::net::{read_msg_len, read_msg_timeout, write_msg};
use crate::platform::ClipboardFactory;
use crate::proto::*;
use crate::security;
use crate::tls;
use crate::transfer::{self, ReceiveSummary, Transfer};
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub enum ConnectError {
    /// Ağ sorunu: yeniden denemek anlamlı olabilir.
    Network(String),
    /// Parola/onay/izin sorunu: yeniden denemek anlamsız.
    Auth(String),
    /// Cihazın sertifikası daha önce sabitlenenden farklı.
    CertChanged { expected: String, got: [u8; 32] },
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::Network(m) | ConnectError::Auth(m) => write!(f, "{m}"),
            ConnectError::CertChanged { .. } => write!(
                f,
                "Bu cihazın güvenlik sertifikası daha önce kaydedilenden farklı. Cihaz yeniden kurulmuş olabilir ya da araya biri girmiş olabilir."
            ),
        }
    }
}

impl std::error::Error for ConnectError {}

fn net_err<E: fmt::Display>(ctx: &str, e: E) -> ConnectError {
    ConnectError::Network(format!("{ctx}: {e}"))
}

#[derive(Clone)]
pub struct ViewerParams {
    pub addr: SocketAddr,
    pub password: String,
    pub my_name: String,
    pub my_id: String,
    pub clipboard: ClipboardFactory,
    pub clipboard_enabled: bool,
    /// Daha önce sabitlenmiş sertifika parmak izi (varsa uyuşmalı)
    pub pinned_fp: Option<[u8; 32]>,
    /// Kullanıcı değişen sertifikayı bilerek kabul ettiyse true
    pub accept_new_cert: bool,
}

#[derive(Default)]
pub struct ViewerStats {
    pub rx_bytes: AtomicU64,
    pub tx_bytes: AtomicU64,
    pub frames: AtomicU64,
    pub rtt_ms: AtomicU64,
    pub width: AtomicU32,
    pub height: AtomicU32,
}

pub struct DecodedFrame {
    pub monitor: u32,
    pub width: u32,
    pub height: u32,
    pub rects: Vec<DecodedRect>,
}

pub enum ViewerEvent {
    Frame(DecodedFrame),
    ControlState(bool),
    Closed { reason: String, graceful: bool },
}

/// Dosya kanalı açmak için gerekenler.
#[derive(Clone)]
pub struct FileCtx {
    pub addr: SocketAddr,
    pub token: [u8; 16],
    pub fp: [u8; 32],
    pub my_name: String,
    pub my_id: String,
}

pub struct ViewerSession {
    pub info: AuthResult,
    pub peer_fp: [u8; 32],
    pub host_id: String,
    pub addr: SocketAddr,
    pub stats: Arc<ViewerStats>,
    pub events: mpsc::UnboundedReceiver<ViewerEvent>,
    pub clip_enabled: Arc<AtomicBool>,
    out_tx: mpsc::UnboundedSender<Msg>,
    cancel: CancellationToken,
    file_ctx: FileCtx,
    rt: tokio::runtime::Handle,
    _clip: Option<Arc<ClipSync>>,
}

async fn tls_connect(addr: SocketAddr) -> Result<tokio_rustls::client::TlsStream<TcpStream>, ConnectError> {
    let tcp = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr))
        .await
        .map_err(|_| ConnectError::Network("Bağlantı zaman aşımına uğradı (cihaz kapalı, adres yanlış ya da güvenlik duvarı engelliyor olabilir)".into()))?
        .map_err(|e| net_err("Bağlanılamadı", e))?;
    let _ = tcp.set_nodelay(true);
    let conn = tls::connector().map_err(|e| net_err("TLS", e))?;
    tokio::time::timeout(Duration::from_secs(10), conn.connect(tls::server_name(), tcp))
        .await
        .map_err(|_| ConnectError::Network("TLS el sıkışması zaman aşımı".into()))?
        .map_err(|e| net_err("Güvenli bağlantı kurulamadı", e))
}

pub async fn connect(p: ViewerParams) -> Result<ViewerSession, ConnectError> {
    let mut s = tls_connect(p.addr).await?;
    let fp = tls::peer_fingerprint(s.get_ref().1).map_err(|e| net_err("Sertifika", e))?;
    if let Some(pin) = p.pinned_fp {
        if pin != fp && !p.accept_new_cert {
            return Err(ConnectError::CertChanged { expected: hex::encode(pin), got: fp });
        }
    }
    write_msg(
        &mut s,
        &ClientHello { version: PROTO_VERSION, channel: Channel::Main, client_name: p.my_name.clone(), client_id: p.my_id.clone() },
    )
    .await
    .map_err(|e| net_err("Gönderilemedi", e))?;
    let hh: HostHello = read_msg_timeout(&mut s, 10)
        .await
        .map_err(|e| net_err("Karşı taraf yanıt vermedi (IP kuralı veya kilit nedeniyle reddedilmiş olabilir)", e))?;
    let (nonce, salt, iters, host_id) = match hh {
        HostHello::Challenge { nonce, salt, iters, host_id, .. } => (nonce, salt, iters, host_id),
        HostHello::Refused(m) => return Err(ConnectError::Auth(m)),
        HostHello::FileOk => return Err(ConnectError::Network("beklenmeyen yanıt".into())),
    };
    if !(1_000..=2_000_000).contains(&iters) {
        return Err(ConnectError::Auth("Karşı tarafın parola ayarı geçersiz".into()));
    }
    let pw = p.password.clone();
    let key = tokio::task::spawn_blocking(move || security::derive_key(&pw, &salt, iters))
        .await
        .map_err(|e| net_err("iç hata", e))?;
    let mac = security::auth_mac(&key, &nonce, &fp);
    write_msg(&mut s, &AuthResponse { hmac: mac }).await.map_err(|e| net_err("Gönderilemedi", e))?;
    // Onay için kullanıcı bekleniyor olabilir
    let res: AuthResult = read_msg_timeout(&mut s, 60)
        .await
        .map_err(|e| net_err("Karşı taraf onay vermedi / yanıt gelmedi", e))?;
    if !res.ok {
        return Err(ConnectError::Auth(res.reason));
    }

    let (rd, wr) = tokio::io::split(s);
    let stats = Arc::new(ViewerStats::default());
    let cancel = CancellationToken::new();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Msg>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<ViewerEvent>();

    // Yazıcı
    {
        let stats = stats.clone();
        let cancel = cancel.clone();
        let mut wr = wr;
        tokio::spawn(async move {
            while let Some(m) = out_rx.recv().await {
                let bye = matches!(m, Msg::Bye(_));
                match write_msg(&mut wr, &m).await {
                    Ok(n) => {
                        stats.tx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    Err(_) => break,
                }
                if bye {
                    break;
                }
            }
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut wr).await;
            cancel.cancel();
        });
    }

    // Çözücü iş parçacığı
    let (dec_tx, mut dec_rx) = mpsc::unbounded_channel::<FrameUpdate>();
    {
        let ev_tx = ev_tx.clone();
        let out_tx = out_tx.clone();
        let stats = stats.clone();
        std::thread::Builder::new()
            .name("cozucu".into())
            .spawn(move || {
                while let Some(u) = dec_rx.blocking_recv() {
                    let mut rects = Vec::with_capacity(u.rects.len());
                    let mut bad = false;
                    for r in &u.rects {
                        match decode_rect(r, u.width, u.height) {
                            Ok(d) => rects.push(d),
                            Err(_) => bad = true,
                        }
                    }
                    stats.width.store(u.width, Ordering::Relaxed);
                    stats.height.store(u.height, Ordering::Relaxed);
                    stats.frames.fetch_add(1, Ordering::Relaxed);
                    let _ = ev_tx.send(ViewerEvent::Frame(DecodedFrame { monitor: u.monitor, width: u.width, height: u.height, rects }));
                    if bad {
                        let _ = out_tx.send(Msg::RequestKeyframe);
                    }
                    let _ = out_tx.send(Msg::FrameAck(u.seq));
                }
            })
            .expect("çözücü");
    }

    // Pano
    let clip_enabled = Arc::new(AtomicBool::new(p.clipboard_enabled && res.perms.clipboard));
    let clip: Option<Arc<ClipSync>> = if res.perms.clipboard {
        let o = out_tx.clone();
        Some(Arc::new(ClipSync::spawn(p.clipboard.clone(), clip_enabled.clone(), move |t| {
            let _ = o.send(Msg::Clipboard(t));
        })))
    } else {
        None
    };

    // Okuyucu
    {
        let stats = stats.clone();
        let cancel = cancel.clone();
        let ev_tx = ev_tx.clone();
        let clip = clip.clone();
        let clip_enabled = clip_enabled.clone();
        let t0 = Instant::now();
        let mut rd = rd;
        tokio::spawn(async move {
            let (reason, graceful) = loop {
                let r = tokio::select! {
                    _ = cancel.cancelled() => break ("bağlantı kapatıldı".to_string(), true),
                    r = tokio::time::timeout(Duration::from_secs(15), read_msg_len::<_, Msg>(&mut rd)) => r,
                };
                match r {
                    Err(_) => break ("karşı taraf yanıt vermiyor (zaman aşımı)".to_string(), false),
                    Ok(Err(e)) => break (format!("bağlantı koptu ({e})"), false),
                    Ok(Ok((m, n))) => {
                        stats.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                        match m {
                            Msg::Frame(u) => {
                                let _ = dec_tx.send(u);
                            }
                            Msg::ControlState(c) => {
                                let _ = ev_tx.send(ViewerEvent::ControlState(c));
                            }
                            Msg::Pong(n) => {
                                let now = t0.elapsed().as_millis() as u64;
                                stats.rtt_ms.store(now.saturating_sub(n), Ordering::Relaxed);
                            }
                            Msg::Clipboard(t) => {
                                if clip_enabled.load(Ordering::Relaxed) {
                                    if let Some(c) = &clip {
                                        c.set_local(t);
                                    }
                                }
                            }
                            Msg::Bye(r) => break (r, true),
                            _ => {}
                        }
                    }
                }
            };
            let _ = ev_tx.send(ViewerEvent::Closed { reason, graceful });
            cancel.cancel();
        });
    }
    // Ping
    {
        let out_tx = out_tx.clone();
        let cancel = cancel.clone();
        let t0 = Instant::now();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(2));
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tick.tick() => { if out_tx.send(Msg::Ping(t0.elapsed().as_millis() as u64)).is_err() { break; } }
                }
            }
        });
    }

    let file_ctx = FileCtx { addr: p.addr, token: res.token, fp, my_name: p.my_name.clone(), my_id: p.my_id.clone() };
    Ok(ViewerSession { info: res, peer_fp: fp, host_id, addr: p.addr, stats, events: ev_rx, clip_enabled, out_tx, cancel, file_ctx, rt: tokio::runtime::Handle::current(), _clip: clip })
}

impl ViewerSession {
    pub fn send_input(&self, ev: InputEvent) {
        let _ = self.out_tx.send(Msg::Input(ev));
    }
    pub fn select_monitor(&self, i: u32) {
        let _ = self.out_tx.send(Msg::SelectMonitor(i));
    }
    pub fn set_quality(&self, q: QualityMode) {
        let _ = self.out_tx.send(Msg::SetQuality(q));
    }
    pub fn send_clipboard(&self, text: String) {
        let _ = self.out_tx.send(Msg::Clipboard(text));
    }
    pub fn request_keyframe(&self) {
        let _ = self.out_tx.send(Msg::RequestKeyframe);
    }
    /// Güvenli kapanış: Bye gönderilir; ağ takılırsa 2 sn sonra zorla kapatılır.
    /// Tokio çalışma zamanı dışındaki (arayüz) iş parçacıklarından çağrılabilir.
    pub fn disconnect(&self) {
        let _ = self.out_tx.send(Msg::Bye("Görüntüleyici bağlantıyı kapattı".into()));
        let c = self.cancel.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            c.cancel();
        });
    }
    pub fn is_closed(&self) -> bool {
        self.cancel.is_cancelled()
    }
    pub fn file_ctx(&self) -> FileCtx {
        self.file_ctx.clone()
    }
}

impl Drop for ViewerSession {
    fn drop(&mut self) {
        let _ = self.out_tx.send(Msg::Bye("Görüntüleyici kapandı".into()));
        let c = self.cancel.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            c.cancel();
        });
    }
}

// ------------------------------------------------------------------ dosya işlemleri (görüntüleyici)

async fn open_file_channel(ctx: &FileCtx) -> Result<tokio_rustls::client::TlsStream<TcpStream>, ConnectError> {
    let mut s = tls_connect(ctx.addr).await?;
    let fp = tls::peer_fingerprint(s.get_ref().1).map_err(|e| net_err("Sertifika", e))?;
    if fp != ctx.fp {
        // Belirteç, ana kanaldaki doğrulanmış cihaza ait değilse hiç gönderilmez.
        return Err(ConnectError::Auth("Dosya kanalındaki cihaz sertifikası ana bağlantıyla uyuşmuyor; işlem durduruldu".into()));
    }
    write_msg(
        &mut s,
        &ClientHello { version: PROTO_VERSION, channel: Channel::File { token: ctx.token }, client_name: ctx.my_name.clone(), client_id: ctx.my_id.clone() },
    )
    .await
    .map_err(|e| net_err("Gönderilemedi", e))?;
    match read_msg_timeout::<_, HostHello>(&mut s, 10).await.map_err(|e| net_err("Yanıt yok", e))? {
        HostHello::FileOk => Ok(s),
        HostHello::Refused(m) => Err(ConnectError::Auth(m)),
        _ => Err(ConnectError::Network("beklenmeyen yanıt".into())),
    }
}

/// Dosya/klasörleri ana bilgisayarın "gelen" klasörüne gönderir.
pub async fn upload(ctx: &FileCtx, paths: Vec<PathBuf>, tr: &Transfer) -> anyhow::Result<()> {
    let (items, _) = transfer::make_plan(&paths)?;
    let mut s = open_file_channel(ctx).await?;
    write_msg(&mut s, &FileMsg::StartUpload).await?;
    let r = transfer::send_stream(&mut s, &items, tr).await;
    let _ = tokio::io::AsyncWriteExt::shutdown(&mut s).await;
    r
}

/// Ana bilgisayarın paylaşılan klasöründen (göreli yol) `dest` klasörüne indirir.
pub async fn download(ctx: &FileCtx, remote: &str, dest: &std::path::Path, tr: &Transfer) -> anyhow::Result<ReceiveSummary> {
    let mut s = open_file_channel(ctx).await?;
    write_msg(&mut s, &FileMsg::StartDownload { path: remote.to_string() }).await?;
    transfer::receive_stream(&mut s, dest, tr).await
}

pub async fn list_remote(ctx: &FileCtx, path: &str) -> anyhow::Result<Vec<DirEntry>> {
    let mut s = open_file_channel(ctx).await?;
    write_msg(&mut s, &FileMsg::ListDir { path: path.to_string() }).await?;
    match read_msg_timeout::<_, FileMsg>(&mut s, 15).await? {
        FileMsg::DirListing { error: Some(e), .. } => Err(anyhow::anyhow!(e)),
        FileMsg::DirListing { entries, .. } => Ok(entries),
        _ => Err(anyhow::anyhow!("beklenmeyen yanıt")),
    }
}
