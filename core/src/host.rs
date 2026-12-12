//! Ana bilgisayar (ekranı paylaşılan taraf): dinler, doğrular, onay ister, ekranı akıtır, girişi uygular.
use crate::clip::ClipSync;
use crate::codec::{FrameEncoder, RateControl};
use crate::config::ConfigStore;
use crate::net::{read_msg_len, read_msg_timeout, write_msg};
use crate::platform::{InputInjector, Platform, ScreenFactory};
use crate::proto::*;
use crate::security::{self, Lockout};
use crate::tls;
use crate::transfer::{self, Transfer};
use anyhow::{anyhow, Result};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send>>;

#[derive(Clone, Debug)]
pub struct IncomingRequest {
    pub peer: SocketAddr,
    pub client_name: String,
    pub client_id: String,
    /// Ayarlardaki varsayılan izinler (kullanıcı onay penceresinde değiştirebilir)
    pub defaults: Permissions,
}

pub enum Approval {
    Deny,
    Allow(Permissions),
}

pub type Approver = Arc<dyn Fn(IncomingRequest) -> BoxFut<Approval> + Send + Sync>;

#[derive(Clone, Debug)]
pub struct SessionView {
    pub id: u64,
    pub peer: SocketAddr,
    pub name: String,
    pub client_id: String,
    pub perms: Permissions,
    pub control_enabled: bool,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub secs: u64,
}

#[derive(Clone, Debug)]
pub enum HostEvent {
    SessionStarted(SessionView),
    SessionEnded { id: u64, peer: String, name: String, secs: u64, reason: String },
    AuthFailed { peer: String, reason: String },
    FileActivity { peer: String, text: String },
    Log(String),
}

struct Live {
    id: u64,
    peer: SocketAddr,
    name: String,
    client_id: String,
    perms: Permissions,
    control: Arc<AtomicBool>,
    tx: Arc<AtomicU64>,
    rx: Arc<AtomicU64>,
    kill: CancellationToken,
    token: [u8; 16],
    started: Instant,
}

impl Live {
    fn view(&self) -> SessionView {
        SessionView {
            id: self.id,
            peer: self.peer,
            name: self.name.clone(),
            client_id: self.client_id.clone(),
            perms: self.perms,
            control_enabled: self.control.load(Ordering::Relaxed),
            tx_bytes: self.tx.load(Ordering::Relaxed),
            rx_bytes: self.rx.load(Ordering::Relaxed),
            secs: self.started.elapsed().as_secs(),
        }
    }
}

struct Shared {
    cfg: Arc<ConfigStore>,
    platform: Platform,
    approver: Approver,
    events: mpsc::UnboundedSender<HostEvent>,
    acceptor: tokio_rustls::TlsAcceptor,
    fp: [u8; 32],
    lockout: Lockout,
    sessions: Mutex<HashMap<u64, Arc<Live>>>,
    next: AtomicU64,
    resume: Mutex<HashMap<(IpAddr, String), (Instant, Permissions)>>,
    max_sessions: usize,
}

pub struct HostServer {
    shared: Arc<Shared>,
}

impl HostServer {
    pub fn new(
        cfg: Arc<ConfigStore>,
        platform: Platform,
        approver: Approver,
        events: mpsc::UnboundedSender<HostEvent>,
    ) -> Result<Arc<HostServer>> {
        let id = cfg.get().identity()?;
        Ok(Arc::new(HostServer {
            shared: Arc::new(Shared {
                acceptor: tls::acceptor(&id)?,
                fp: id.fingerprint(),
                cfg,
                platform,
                approver,
                events,
                lockout: Lockout::default(),
                sessions: Mutex::new(HashMap::new()),
                next: AtomicU64::new(1),
                resume: Mutex::new(HashMap::new()),
                max_sessions: 3,
            }),
        }))
    }

    /// Bağlantıları kabul eder; `shutdown` iptal edilene kadar çalışır.
    pub async fn serve(self: &Arc<Self>, listener: TcpListener, shutdown: CancellationToken) {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                r = listener.accept() => {
                    let Ok((tcp, peer)) = r else {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    };
                    let sh = self.shared.clone();
                    tokio::spawn(async move {
                        if let Err(e) = handle_conn(sh.clone(), tcp, peer).await {
                            let _ = sh.events.send(HostEvent::Log(format!("{peer}: {e}")));
                        }
                    });
                }
            }
        }
        self.kill_all();
    }

    pub fn sessions(&self) -> Vec<SessionView> {
        let mut v: Vec<_> = self.shared.sessions.lock().unwrap().values().map(|l| l.view()).collect();
        v.sort_by_key(|s| s.id);
        v
    }

    pub fn kill(&self, id: u64) {
        if let Some(l) = self.shared.sessions.lock().unwrap().get(&id) {
            l.kill.cancel();
        }
    }

    /// Panik düğmesi: tüm etkin bağlantıları anında keser.
    pub fn kill_all(&self) {
        for l in self.shared.sessions.lock().unwrap().values() {
            l.kill.cancel();
        }
    }

    /// Uzaktan girişi geçici olarak kilitle/aç (görüntü akmaya devam eder).
    pub fn set_control(&self, id: u64, enabled: bool) {
        if let Some(l) = self.shared.sessions.lock().unwrap().get(&id) {
            l.control.store(enabled, Ordering::Relaxed);
        }
    }
}

fn audit(sh: &Shared, kind: &str, peer: &SocketAddr, who: &str, detail: &str) {
    let line = sh.cfg.audit(kind, &peer.ip().to_string(), who, detail);
    let _ = sh.events.send(HostEvent::Log(line));
}

async fn handle_conn(sh: Arc<Shared>, tcp: TcpStream, peer: SocketAddr) -> Result<()> {
    let _ = tcp.set_nodelay(true);
    let cfg = sh.cfg.get();
    // TLS'den önce ucuz kontroller
    if !security::ip_allowed(peer.ip(), &cfg.allow_ips, &cfg.block_ips) {
        audit(&sh, "ENGELLENDİ", &peer, "-", "IP kuralı");
        return Ok(());
    }
    if let Err(secs) = sh.lockout.check(peer.ip()) {
        audit(&sh, "ENGELLENDİ", &peer, "-", &format!("çok fazla başarısız deneme, {secs} sn kilitli"));
        return Ok(());
    }
    let mut s = tokio::time::timeout(Duration::from_secs(10), sh.acceptor.accept(tcp))
        .await
        .map_err(|_| anyhow!("TLS zaman aşımı"))??;
    let hello: ClientHello = read_msg_timeout(&mut s, 10).await?;
    if hello.client_name.len() > 128 || hello.client_id.len() > 64 {
        return Ok(());
    }
    if hello.version != PROTO_VERSION {
        write_msg(&mut s, &HostHello::Refused(format!("Sürüm uyuşmuyor (karşı taraf {}, bu cihaz {PROTO_VERSION})", hello.version))).await?;
        return Ok(());
    }
    match hello.channel.clone() {
        Channel::Main => main_session(sh, s, peer, hello).await,
        Channel::File { token } => file_channel(sh, s, peer, token).await,
    }
}

fn clamp_perms(p: Permissions, cfg: &crate::config::Config) -> Permissions {
    Permissions { control: p.control && cfg.perm_control, clipboard: p.clipboard && cfg.perm_clipboard, files: p.files && cfg.perm_files }
}

async fn deny<S: AsyncWrite + Unpin>(s: &mut S, reason: &str) -> Result<()> {
    write_msg(
        s,
        &AuthResult {
            ok: false,
            reason: reason.into(),
            token: [0; 16],
            perms: Permissions::default(),
            host_name: String::new(),
            monitors: vec![],
            shared_folder: false,
        },
    )
    .await?;
    Ok(())
}

async fn main_session(
    sh: Arc<Shared>,
    mut s: tokio_rustls::server::TlsStream<TcpStream>,
    peer: SocketAddr,
    hello: ClientHello,
) -> Result<()> {
    let cfg = sh.cfg.get();
    if sh.sessions.lock().unwrap().len() >= sh.max_sessions {
        write_msg(&mut s, &HostHello::Refused("Çok fazla etkin oturum".into())).await?;
        return Ok(());
    }
    let key = cfg.password_key()?;
    let nonce = security::random_bytes::<32>();
    write_msg(
        &mut s,
        &HostHello::Challenge { nonce, salt: cfg.salt()?, iters: cfg.pw_iters, host_name: cfg.device_name.clone(), host_id: cfg.device_id.clone() },
    )
    .await?;
    let resp: AuthResponse = read_msg_timeout(&mut s, 15).await?;
    let who = format!("{} ({})", hello.client_name, hello.client_id);
    if !security::verify_mac(&key, &nonce, &sh.fp, &resp.hmac) {
        let locked = sh.lockout.fail(peer.ip());
        audit(&sh, "BAŞARISIZ", &peer, &who, if locked { "yanlış parola; IP geçici kilitlendi" } else { "yanlış parola" });
        let _ = sh.events.send(HostEvent::AuthFailed { peer: peer.to_string(), reason: "yanlış parola".into() });
        deny(&mut s, "Parola yanlış").await?;
        return Ok(());
    }
    sh.lockout.success(peer.ip());

    // Onay
    let defaults = Permissions { control: cfg.perm_control, clipboard: cfg.perm_clipboard, files: cfg.perm_files };
    let trusted = cfg.trusted_devices.iter().any(|d| d.id == hello.client_id);
    let resumed = {
        let mut r = sh.resume.lock().unwrap();
        r.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(120));
        r.remove(&(peer.ip(), hello.client_id.clone())).map(|(_, p)| p)
    };
    let (perms, how) = if let Some(p) = resumed {
        (p, "yeniden bağlanma penceresi")
    } else if trusted {
        (defaults, "önceden yetkili cihaz")
    } else if !cfg.require_approval {
        (defaults, "onay gerekmiyor (ayar)")
    } else {
        let req = IncomingRequest { peer, client_name: hello.client_name.clone(), client_id: hello.client_id.clone(), defaults };
        match tokio::time::timeout(Duration::from_secs(45), (sh.approver)(req)).await {
            Ok(Approval::Allow(p)) => (p, "kullanıcı onayı"),
            Ok(Approval::Deny) => {
                audit(&sh, "REDDEDİLDİ", &peer, &who, "kullanıcı reddetti");
                deny(&mut s, "Bağlantı karşı taraftaki kullanıcı tarafından reddedildi").await?;
                return Ok(());
            }
            Err(_) => {
                audit(&sh, "REDDEDİLDİ", &peer, &who, "onay zaman aşımı");
                deny(&mut s, "Onay beklenirken zaman aşımı").await?;
                return Ok(());
            }
        }
    };
    let perms = clamp_perms(perms, &cfg);

    // Ekran yakalamayı başlat (monitör listesi için)
    let (out_tx, out_rx) = mpsc::channel::<Msg>(4);
    let cap = match CaptureWorker::start(sh.platform.screen.clone(), out_tx.clone(), cfg.max_fps).await {
        Ok(c) => c,
        Err(e) => {
            audit(&sh, "HATA", &peer, &who, &format!("ekran yakalama başlatılamadı: {e}"));
            deny(&mut s, &format!("Ekran yakalama başlatılamadı: {e}")).await?;
            return Ok(());
        }
    };
    let monitors = cap.monitors.clone();
    let mut injector: Option<Box<dyn InputInjector>> = None;
    if perms.control {
        match (sh.platform.input)() {
            Ok(i) => injector = Some(i),
            Err(e) => {
                let _ = sh.events.send(HostEvent::Log(format!("Giriş denetimi kullanılamıyor: {e}")));
            }
        }
    }
    let effective = Permissions { control: perms.control && injector.is_some(), ..perms };

    let id = sh.next.fetch_add(1, Ordering::SeqCst);
    let live = Arc::new(Live {
        id,
        peer,
        name: hello.client_name.clone(),
        client_id: hello.client_id.clone(),
        perms: effective,
        control: Arc::new(AtomicBool::new(effective.control)),
        tx: Arc::new(AtomicU64::new(0)),
        rx: Arc::new(AtomicU64::new(0)),
        kill: CancellationToken::new(),
        token: security::random_bytes::<16>(),
        started: Instant::now(),
    });

    write_msg(
        &mut s,
        &AuthResult {
            ok: true,
            reason: String::new(),
            token: live.token,
            perms: effective,
            host_name: cfg.device_name.clone(),
            monitors: monitors.clone(),
            shared_folder: !cfg.shared_folder.is_empty(),
        },
    )
    .await?;
    sh.sessions.lock().unwrap().insert(id, live.clone());
    audit(
        &sh,
        "BAŞARILI",
        &peer,
        &who,
        &format!("oturum #{id} ({how}); kontrol={} pano={} dosya={}", effective.control, effective.clipboard, effective.files),
    );
    let _ = sh.events.send(HostEvent::SessionStarted(live.view()));

    let reason = run_session(&sh, s, live.clone(), cap, out_tx, out_rx, monitors, injector).await;

    live.kill.cancel(); // bağlı dosya kanallarını da kapat
    sh.sessions.lock().unwrap().remove(&id);
    let secs = live.started.elapsed().as_secs();
    let graceful = reason.1;
    if !graceful {
        sh.resume.lock().unwrap().insert((peer.ip(), hello.client_id.clone()), (Instant::now(), effective));
    }
    audit(&sh, "OTURUM SONU", &peer, &who, &format!("#{id}, {secs} sn: {}", reason.0));
    let _ = sh.events.send(HostEvent::SessionEnded { id, peer: peer.to_string(), name: live.name.clone(), secs, reason: reason.0 });
    Ok(())
}

/// (neden, düzgün_kapanış)
#[allow(clippy::too_many_arguments)]
async fn run_session<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    sh: &Arc<Shared>,
    stream: S,
    live: Arc<Live>,
    cap: CaptureWorker,
    out_tx: mpsc::Sender<Msg>,
    mut out_rx: mpsc::Receiver<Msg>,
    monitors: Vec<MonitorInfo>,
    mut injector: Option<Box<dyn InputInjector>>,
) -> (String, bool) {
    let (mut rd, mut wr) = tokio::io::split(stream);

    // Yazıcı: Bye yazıldıktan sonra biter.
    let txc = live.tx.clone();
    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            let bye = matches!(m, Msg::Bye(_));
            match write_msg(&mut wr, &m).await {
                Ok(n) => {
                    txc.fetch_add(n as u64, Ordering::Relaxed);
                }
                Err(_) => break,
            }
            if bye {
                break;
            }
        }
    });

    // Okuyucu (iptal güvenli olması için ayrı görev)
    let (in_tx, mut in_rx) = mpsc::channel::<Result<Msg, String>>(64);
    let rxc = live.rx.clone();
    let reader = tokio::spawn(async move {
        loop {
            match tokio::time::timeout(Duration::from_secs(15), read_msg_len::<_, Msg>(&mut rd)).await {
                Ok(Ok((m, n))) => {
                    rxc.fetch_add(n as u64, Ordering::Relaxed);
                    if in_tx.send(Ok(m)).await.is_err() {
                        break;
                    }
                }
                Ok(Err(e)) => {
                    let _ = in_tx.send(Err(format!("bağlantı koptu ({e})"))).await;
                    break;
                }
                Err(_) => {
                    let _ = in_tx.send(Err("karşı taraf yanıt vermiyor (zaman aşımı)".into())).await;
                    break;
                }
            }
        }
    });

    // Pano
    let clip_enabled = Arc::new(AtomicBool::new(live.perms.clipboard));
    let clip = if live.perms.clipboard {
        let o = out_tx.clone();
        Some(ClipSync::spawn(sh.platform.clipboard.clone(), clip_enabled.clone(), move |t| {
            let _ = o.try_send(Msg::Clipboard(t));
        }))
    } else {
        None
    };

    let cur_mon = cap.initial_monitor;
    let mut cur = monitors.iter().find(|m| m.index == cur_mon).cloned().unwrap_or_else(|| monitors[0].clone());
    let mut last_control = live.control.load(Ordering::Relaxed);
    let _ = out_tx.send(Msg::ControlState(last_control)).await;
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    let mut input_err_logged = false;

    let result: (String, bool) = loop {
        tokio::select! {
            _ = live.kill.cancelled() => {
                let _ = out_tx.send(Msg::Bye("Bağlantı ana bilgisayar tarafından sonlandırıldı".into())).await;
                break ("ana bilgisayar sonlandırdı".to_string(), true);
            }
            _ = tick.tick() => {
                let c = live.control.load(Ordering::Relaxed);
                if c != last_control {
                    last_control = c;
                    if !c { if let Some(i) = injector.as_mut() { i.release_all(); } }
                    let _ = out_tx.send(Msg::ControlState(c)).await;
                }
            }
            m = in_rx.recv() => {
                let Some(m) = m else { break ("okuyucu kapandı".to_string(), false) };
                let m = match m { Ok(m) => m, Err(e) => break (e, false) };
                match m {
                    Msg::Input(ev) => {
                        if live.perms.control && live.control.load(Ordering::Relaxed) {
                            if let Some(i) = injector.as_mut() {
                                if let Err(e) = i.inject(&cur, &ev) {
                                    if !input_err_logged {
                                        input_err_logged = true;
                                        let _ = sh.events.send(HostEvent::Log(format!("giriş uygulanamadı: {e}")));
                                    }
                                }
                            }
                        }
                    }
                    Msg::SelectMonitor(i) => {
                        if let Some(mi) = monitors.iter().find(|m| m.index == i) {
                            cur = mi.clone();
                            cap.cmd(CapCmd::Select(i));
                        }
                    }
                    Msg::SetQuality(q) => cap.cmd(CapCmd::Quality(q)),
                    Msg::RequestKeyframe => cap.cmd(CapCmd::Keyframe),
                    Msg::FrameAck(n) => cap.cmd(CapCmd::Ack(n)),
                    Msg::Clipboard(t) => {
                        if let Some(c) = &clip { c.set_local(t); }
                    }
                    Msg::Ping(n) => { let _ = out_tx.send(Msg::Pong(n)).await; }
                    Msg::Bye(r) => break (format!("karşı taraf ayrıldı: {r}"), true),
                    _ => {}
                }
            }
        }
    };

    cap.stop();
    if let Some(i) = injector.as_mut() {
        i.release_all();
    }
    // Bye'ın yazılması için kısa süre tanı
    let _ = tokio::time::timeout(Duration::from_millis(800), writer).await;
    reader.abort();
    drop(clip);
    result
}

// ----------------------------------------------------------------- yakalama iş parçacığı

pub enum CapCmd {
    Select(u32),
    Quality(QualityMode),
    Keyframe,
    Ack(u64),
}

pub struct CaptureWorker {
    cmd_tx: std::sync::mpsc::Sender<CapCmd>,
    stop: Arc<AtomicBool>,
    pub monitors: Vec<MonitorInfo>,
    pub initial_monitor: u32,
}

impl CaptureWorker {
    pub async fn start(factory: ScreenFactory, out: mpsc::Sender<Msg>, max_fps: u8) -> Result<CaptureWorker> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<CapCmd>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(Vec<MonitorInfo>, u32), String>>();
        std::thread::Builder::new()
            .name("yakalama".into())
            .spawn(move || {
                let mut src = match factory() {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let mons = match src.monitors() {
                    Ok(m) if !m.is_empty() => m,
                    Ok(_) => {
                        let _ = ready_tx.send(Err("monitör bulunamadı".into()));
                        return;
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let first = mons.iter().find(|m| m.primary).unwrap_or(&mons[0]).index;
                if src.select(first).is_err() {
                    let _ = ready_tx.send(Err("monitör seçilemedi".into()));
                    return;
                }
                let _ = ready_tx.send(Ok((mons, first)));
                capture_loop(src, first, cmd_rx, out, stop2, max_fps);
            })?;
        let (monitors, initial_monitor) = tokio::time::timeout(Duration::from_secs(10), ready_rx)
            .await
            .map_err(|_| anyhow!("ekran yakalama zaman aşımı"))?
            .map_err(|_| anyhow!("yakalama iş parçacığı çöktü"))?
            .map_err(|e| anyhow!(e))?;
        Ok(CaptureWorker { cmd_tx, stop, monitors, initial_monitor })
    }

    pub fn cmd(&self, c: CapCmd) {
        let _ = self.cmd_tx.send(c);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

const MAX_INFLIGHT: usize = 2;

fn capture_loop(
    mut src: Box<dyn crate::platform::ScreenSource>,
    mut cur_mon: u32,
    cmd_rx: std::sync::mpsc::Receiver<CapCmd>,
    out: mpsc::Sender<Msg>,
    stop: Arc<AtomicBool>,
    max_fps: u8,
) {
    use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
    let mut enc = FrameEncoder::new();
    let mut rc = RateControl::new(QualityMode::Auto { max_fps });
    let mut sent: VecDeque<(u64, Instant)> = VecDeque::new();
    let mut next_at = Instant::now();
    let mut errors = 0u32;
    // DXGI değişmeyen ekranda kare vermez; keyframe istenirse son kare yeniden kodlanır.
    let mut last: Option<crate::platform::RawFrame> = None;

    macro_rules! handle {
        ($c:expr) => {
            match $c {
                CapCmd::Select(i) => {
                    if src.select(i).is_ok() {
                        cur_mon = i;
                        enc.force_keyframe();
                        sent.clear();
                        last = None;
                    }
                }
                CapCmd::Quality(q) => rc.set_mode(q),
                CapCmd::Keyframe => enc.force_keyframe(),
                CapCmd::Ack(n) => {
                    while let Some(&(seq, t)) = sent.front() {
                        if seq <= n {
                            rc.on_ack(t.elapsed().as_millis() as u64);
                            sent.pop_front();
                        } else {
                            break;
                        }
                    }
                }
            }
        };
    }

    loop {
        if stop.load(Ordering::Relaxed) || out.is_closed() {
            return;
        }
        loop {
            match cmd_rx.try_recv() {
                Ok(c) => handle!(c),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if sent.len() >= MAX_INFLIGHT {
            match cmd_rx.recv_timeout(Duration::from_millis(10)) {
                Ok(c) => handle!(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }
        let now = Instant::now();
        if now < next_at {
            std::thread::sleep((next_at - now).min(Duration::from_millis(10)));
            continue;
        }
        next_at = now + Duration::from_millis(1000 / rc.fps.max(1) as u64);
        let mut fresh = false;
        match src.grab() {
            Ok(Some(f)) => {
                errors = 0;
                last = Some(f);
                fresh = true;
            }
            Ok(None) => errors = 0,
            Err(_) => {
                errors += 1;
                if errors > 200 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        }
        let frame = if fresh || enc.needs_key() { last.as_ref() } else { None };
        match frame {
            Some(f) => {
                if let Ok(Some(u)) = enc.encode(cur_mon, f.width, f.height, &f.bgra, rc.quality) {
                    sent.push_back((u.seq, Instant::now()));
                    if out.blocking_send(Msg::Frame(u)).is_err() {
                        return;
                    }
                }
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

// ----------------------------------------------------------------- dosya kanalı

async fn file_channel(
    sh: Arc<Shared>,
    mut s: tokio_rustls::server::TlsStream<TcpStream>,
    peer: SocketAddr,
    token: [u8; 16],
) -> Result<()> {
    let live = sh
        .sessions
        .lock()
        .unwrap()
        .values()
        .find(|l| l.token == token && l.peer.ip() == peer.ip() && l.perms.files)
        .cloned();
    let Some(live) = live else {
        audit(&sh, "BAŞARISIZ", &peer, "-", "geçersiz dosya kanalı belirteci veya dosya izni yok");
        write_msg(&mut s, &HostHello::Refused("Dosya aktarımı için yetkiniz yok".into())).await?;
        return Ok(());
    };
    write_msg(&mut s, &HostHello::FileOk).await?;
    let first: FileMsg = read_msg_timeout(&mut s, 15).await?;
    let cfg = sh.cfg.get();
    let note = |text: String| {
        let _ = sh.events.send(HostEvent::FileActivity { peer: peer.to_string(), text });
    };
    match first {
        FileMsg::ListDir { path } => {
            let reply = if cfg.shared_folder.is_empty() {
                FileMsg::DirListing { path, entries: vec![], error: Some("Paylaşılan klasör ayarlanmamış".into()) }
            } else {
                match transfer::resolve_shared(std::path::Path::new(&cfg.shared_folder), &path)
                    .and_then(|p| if p.is_dir() { transfer::list_dir(&p) } else { Err(anyhow!("klasör değil")) })
                {
                    Ok(entries) => FileMsg::DirListing { path, entries, error: None },
                    Err(e) => FileMsg::DirListing { path, entries: vec![], error: Some(e.to_string()) },
                }
            };
            write_msg(&mut s, &reply).await?;
        }
        FileMsg::StartUpload => {
            let tr = Transfer::new();
            watch_kill(&live, &tr);
            note("Dosya alınıyor (gelen klasörüne)".into());
            let res = transfer::receive_stream(&mut s, std::path::Path::new(&cfg.inbox_folder), &tr).await;
            match res {
                Ok(sum) => {
                    let names: Vec<String> = sum.saved.iter().take(3).map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).collect();
                    audit(&sh, "DOSYA", &peer, &live.name, &format!("yükleme: {} dosya, {} bayt ({})", sum.files, sum.bytes, names.join(", ")));
                    note(format!("{} dosya alındı → {}", sum.files, cfg.inbox_folder));
                }
                Err(e) => {
                    audit(&sh, "DOSYA", &peer, &live.name, &format!("yükleme başarısız: {e}"));
                    note(format!("Dosya alımı tamamlanamadı: {e}"));
                }
            }
        }
        FileMsg::StartDownload { path } => {
            let tr = Transfer::new();
            watch_kill(&live, &tr);
            if cfg.shared_folder.is_empty() {
                write_msg(&mut s, &FileMsg::Error("Paylaşılan klasör ayarlanmamış".into())).await?;
                return Ok(());
            }
            let planned = transfer::resolve_shared(std::path::Path::new(&cfg.shared_folder), &path)
                .and_then(|p| transfer::make_plan(&[p]));
            match planned {
                Ok((items, _)) => {
                    note(format!("Dosya gönderiliyor: {path}"));
                    let res = transfer::send_stream(&mut s, &items, &tr).await;
                    audit(
                        &sh,
                        "DOSYA",
                        &peer,
                        &live.name,
                        &match &res {
                            Ok(()) => format!("indirme: {path}"),
                            Err(e) => format!("indirme başarısız ({path}): {e}"),
                        },
                    );
                }
                Err(e) => {
                    write_msg(&mut s, &FileMsg::Error(e.to_string())).await?;
                }
            }
        }
        _ => {
            write_msg(&mut s, &FileMsg::Error("beklenmeyen istek".into())).await?;
        }
    }
    let _ = tokio::io::AsyncWriteExt::shutdown(&mut s).await;
    Ok(())
}

fn watch_kill(live: &Arc<Live>, tr: &Arc<Transfer>) {
    let k = live.kill.clone();
    let t = tr.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = k.cancelled() => t.cancel(),
            _ = t.cancel.cancelled() => {}
        }
    });
}
