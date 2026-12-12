//! Uçtan uca testler: gerçek TCP + TLS 1.3 + kimlik doğrulama + protokol, loopback üzerinde.
//! Ekran/giriş/pano yalnızca bu testlerde sahte uygulamalarla değiştirilir (ürün kodunda sahte görüntü yoktur).
use anyhow::{bail, Result};
use rc_core::config::ConfigStore;
use rc_core::host::*;
use rc_core::platform::*;
use rc_core::proto::*;
use rc_core::viewer::{self, ConnectError, ViewerEvent, ViewerParams, ViewerSession};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

// ------------------------------------------------------------ sahte platform

struct MockScreen {
    cur: u32,
    n: u64,
    animate: Arc<AtomicBool>,
    delivered: bool,
}

impl ScreenSource for MockScreen {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>> {
        Ok(vec![
            MonitorInfo { index: 0, name: "M0".into(), x: 0, y: 0, w: 320, h: 200, primary: true },
            MonitorInfo { index: 1, name: "M1".into(), x: 320, y: 0, w: 200, h: 150, primary: false },
        ])
    }
    fn select(&mut self, i: u32) -> Result<()> {
        if i > 1 {
            bail!("yok");
        }
        self.cur = i;
        self.delivered = false;
        Ok(())
    }
    fn grab(&mut self) -> Result<Option<RawFrame>> {
        // DXGI gibi: ekran değişmiyorsa yeni kare yok
        if !self.animate.load(Ordering::Relaxed) && self.delivered {
            std::thread::sleep(Duration::from_millis(5));
            return Ok(None);
        }
        self.delivered = true;
        let (w, h) = if self.cur == 0 { (320usize, 200usize) } else { (200, 150) };
        // BGRA: monitör 0 kırmızı, monitör 1 mavi
        let px: [u8; 4] = if self.cur == 0 { [30, 30, 200, 255] } else { [200, 30, 30, 255] };
        let mut buf = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            buf.extend_from_slice(&px);
        }
        let pos = if self.animate.load(Ordering::Relaxed) {
            self.n += 1;
            ((self.n * 7) % (w as u64 - 40)) as usize
        } else {
            0
        };
        for y in 100.min(h - 40)..100.min(h - 40) + 40 {
            for x in pos..pos + 40 {
                let i = (y * w + x) * 4;
                buf[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        Ok(Some(RawFrame { width: w as u32, height: h as u32, bgra: buf }))
    }
}

type InputLog = Arc<Mutex<Vec<(u32, InputEvent)>>>;

struct MockInput {
    log: InputLog,
    released: Arc<AtomicUsize>,
}

impl InputInjector for MockInput {
    fn inject(&mut self, m: &MonitorInfo, ev: &InputEvent) -> Result<()> {
        self.log.lock().unwrap().push((m.index, ev.clone()));
        Ok(())
    }
    fn release_all(&mut self) {
        self.released.fetch_add(1, Ordering::SeqCst);
    }
}

struct MockClip(Arc<Mutex<String>>);
impl ClipboardIf for MockClip {
    fn get(&mut self) -> Option<String> {
        Some(self.0.lock().unwrap().clone())
    }
    fn set(&mut self, t: &str) {
        *self.0.lock().unwrap() = t.to_string();
    }
}

fn clip_factory(c: Arc<Mutex<String>>) -> ClipboardFactory {
    Arc::new(move || Box::new(MockClip(c.clone())))
}

// ------------------------------------------------------------ ortam

struct Env {
    host: Arc<HostServer>,
    addr: SocketAddr,
    pw: String,
    cfg: Arc<ConfigStore>,
    dir: tempfile::TempDir,
    input_log: InputLog,
    released: Arc<AtomicUsize>,
    host_clip: Arc<Mutex<String>>,
    animate: Arc<AtomicBool>,
    approve: Arc<Mutex<Option<Permissions>>>,
    approvals: Arc<AtomicUsize>,
    #[allow(dead_code)]
    events: mpsc::UnboundedReceiver<HostEvent>,
    shutdown: CancellationToken,
}

impl Drop for Env {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

const ALL: Permissions = Permissions { control: true, clipboard: true, files: true };

async fn start_host() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ConfigStore::open(&dir.path().join("cfg")).unwrap();
    let pw = cfg.initial_password.lock().unwrap().clone().expect("ilk parola");
    let shared = dir.path().join("paylasilan");
    std::fs::create_dir_all(&shared).unwrap();
    cfg.update(|c| {
        c.inbox_folder = dir.path().join("gelen").to_string_lossy().to_string();
        c.shared_folder = shared.to_string_lossy().to_string();
    });
    let animate = Arc::new(AtomicBool::new(true));
    let input_log: InputLog = Arc::new(Mutex::new(vec![]));
    let released = Arc::new(AtomicUsize::new(0));
    let host_clip = Arc::new(Mutex::new(String::new()));
    let (a2, il2, rel2) = (animate.clone(), input_log.clone(), released.clone());
    let platform = Platform {
        screen: Arc::new(move || Ok(Box::new(MockScreen { cur: 0, n: 0, animate: a2.clone(), delivered: false }) as Box<dyn ScreenSource>)),
        input: Arc::new(move || Ok(Box::new(MockInput { log: il2.clone(), released: rel2.clone() }) as Box<dyn InputInjector>)),
        clipboard: clip_factory(host_clip.clone()),
    };
    let approve: Arc<Mutex<Option<Permissions>>> = Arc::new(Mutex::new(Some(ALL)));
    let approvals = Arc::new(AtomicUsize::new(0));
    let (ap, apc) = (approve.clone(), approvals.clone());
    let approver: Approver = Arc::new(move |_req| {
        apc.fetch_add(1, Ordering::SeqCst);
        let r = *ap.lock().unwrap();
        Box::pin(async move {
            match r {
                Some(p) => Approval::Allow(p),
                None => Approval::Deny,
            }
        })
    });
    let (etx, erx) = mpsc::unbounded_channel();
    let host = HostServer::new(cfg.clone(), platform, approver, etx).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    let (h2, s2) = (host.clone(), shutdown.clone());
    tokio::spawn(async move { h2.serve(listener, s2).await });
    Env { host, addr, pw, cfg, dir, input_log, released, host_clip, animate, approve, approvals, events: erx, shutdown }
}

fn params(env: &Env, pw: &str, clip: Arc<Mutex<String>>) -> ViewerParams {
    ViewerParams {
        addr: env.addr,
        password: pw.to_string(),
        my_name: "Test Görüntüleyici".into(),
        my_id: "123456789".into(),
        clipboard: clip_factory(clip),
        clipboard_enabled: true,
        pinned_fp: None,
        accept_new_cert: false,
    }
}

struct Canvas {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

impl Canvas {
    fn new() -> Self {
        Canvas { w: 0, h: 0, rgba: vec![] }
    }
    fn apply(&mut self, f: &viewer::DecodedFrame) {
        if f.width != self.w || f.height != self.h {
            self.w = f.width;
            self.h = f.height;
            self.rgba = vec![0; (f.width * f.height * 4) as usize];
        }
        for r in &f.rects {
            for row in 0..r.h {
                let dst = (((r.y + row) * self.w + r.x) * 4) as usize;
                let src = (row * r.w * 4) as usize;
                self.rgba[dst..dst + (r.w * 4) as usize].copy_from_slice(&r.rgba[src..src + (r.w * 4) as usize]);
            }
        }
    }
    fn px(&self, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Seen {
    Frame(u32),
    Control(bool),
    Closed(String, bool),
}

async fn pump(s: &mut ViewerSession, c: &mut Canvas, d: Duration) -> Vec<Seen> {
    let end = Instant::now() + d;
    let mut v = vec![];
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match tokio::time::timeout(left, s.events.recv()).await {
            Ok(Some(ViewerEvent::Frame(f))) => {
                c.apply(&f);
                v.push(Seen::Frame(f.monitor));
            }
            Ok(Some(ViewerEvent::ControlState(b))) => v.push(Seen::Control(b)),
            Ok(Some(ViewerEvent::Closed { reason, graceful })) => {
                v.push(Seen::Closed(reason, graceful));
                break;
            }
            _ => break,
        }
    }
    v
}

async fn wait_until<F: FnMut() -> bool>(secs: u64, mut f: F) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    f()
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (*x as i32 - *y as i32).abs() < 25)
}

// ------------------------------------------------------------ testler

#[tokio::test]
async fn stream_input_clipboard_monitors_and_control_lock() {
    let env = start_host().await;
    let vclip = Arc::new(Mutex::new(String::new()));
    let mut s = viewer::connect(params(&env, &env.pw, vclip.clone())).await.expect("bağlanmalı");
    assert!(s.info.ok && s.info.perms == ALL);
    assert_eq!(s.info.monitors.len(), 2);
    assert_eq!(env.approvals.load(Ordering::SeqCst), 1, "onay istenmeli");

    // görüntü: monitör 0 kırmızı zemin
    let mut cv = Canvas::new();
    let seen = pump(&mut s, &mut cv, Duration::from_millis(800)).await;
    assert!(seen.iter().any(|e| *e == Seen::Frame(0)), "kare gelmeli");
    assert_eq!((cv.w, cv.h), (320, 200));
    assert!(close(cv.px(300, 10), [200, 30, 30]), "kırmızı zemin: {:?}", cv.px(300, 10));
    assert!(s.stats.frames.load(Ordering::Relaxed) > 3, "akış sürmeli (30fps hedefi)");

    // giriş: normalleştirilmiş fare + tuş + metin
    s.send_input(InputEvent::MouseMove { x: 32768, y: 16384 });
    s.send_input(InputEvent::MouseButton { button: 0, down: true });
    s.send_input(InputEvent::MouseButton { button: 0, down: false });
    s.send_input(InputEvent::Key { vk: 0x11, down: true });
    s.send_input(InputEvent::Key { vk: 0x43, down: true });
    s.send_input(InputEvent::Text("ğüşıöç İĞÜŞÖÇ".into()));
    assert!(wait_until(3, || env.input_log.lock().unwrap().len() >= 6).await);
    {
        let log = env.input_log.lock().unwrap();
        assert!(log.iter().all(|(m, _)| *m == 0));
        assert_eq!(log[0].1, InputEvent::MouseMove { x: 32768, y: 16384 });
        assert_eq!(log[5].1, InputEvent::Text("ğüşıöç İĞÜŞÖÇ".into()), "Türkçe karakterler bozulmadan iletilmeli");
    }

    // monitör değiştir
    s.select_monitor(1);
    let seen = pump(&mut s, &mut cv, Duration::from_millis(900)).await;
    assert!(seen.iter().any(|e| *e == Seen::Frame(1)), "monitör 1 karesi gelmeli");
    assert_eq!((cv.w, cv.h), (200, 150));
    assert!(close(cv.px(190, 10), [30, 30, 200]), "mavi zemin: {:?}", cv.px(190, 10));
    let before = env.input_log.lock().unwrap().len();
    s.send_input(InputEvent::MouseMove { x: 1, y: 2 });
    assert!(wait_until(3, || env.input_log.lock().unwrap().len() > before).await);
    assert_eq!(env.input_log.lock().unwrap().last().unwrap().0, 1, "giriş seçili monitöre gitmeli");

    // değişmeyen ekran tekrar gönderilmemeli
    env.animate.store(false, Ordering::Relaxed);
    let _ = pump(&mut s, &mut cv, Duration::from_millis(500)).await;
    let n0 = s.stats.frames.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let n1 = s.stats.frames.load(Ordering::Relaxed);
    assert!(n1 - n0 <= 1, "durağan ekranda kare gönderilmemeli ({n0}->{n1})");
    // durağan ekranda keyframe istenirse son kare yeniden gönderilmeli
    let _ = pump(&mut s, &mut cv, Duration::from_millis(200)).await;
    s.request_keyframe();
    let seen = pump(&mut s, &mut cv, Duration::from_millis(800)).await;
    assert!(seen.iter().any(|e| matches!(e, Seen::Frame(_))), "keyframe isteği durağan ekranda yanıtsız kaldı");
    env.animate.store(true, Ordering::Relaxed);

    // pano: iki yön
    *env.host_clip.lock().unwrap() = "ana bilgisayar panosu çğ".into();
    assert!(wait_until(4, || *vclip.lock().unwrap() == "ana bilgisayar panosu çğ").await, "host -> viewer pano");
    *vclip.lock().unwrap() = "görüntüleyici panosu".into();
    assert!(wait_until(4, || *env.host_clip.lock().unwrap() == "görüntüleyici panosu").await, "viewer -> host pano");
    // kapatılınca eşitlenmez
    s.clip_enabled.store(false, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(400)).await;
    *vclip.lock().unwrap() = "gizli kalmalı".into();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(*env.host_clip.lock().unwrap(), "görüntüleyici panosu", "pano kapalıyken aktarılmamalı");

    // ana bilgisayar kontrolü kilitler
    let sid = env.host.sessions()[0].id;
    env.host.set_control(sid, false);
    let seen = pump(&mut s, &mut cv, Duration::from_millis(1200)).await;
    assert!(seen.contains(&Seen::Control(false)), "görüntüleyiciye bildirilmeli: {seen:?}");
    let n = env.input_log.lock().unwrap().len();
    s.send_input(InputEvent::MouseMove { x: 5, y: 5 });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(env.input_log.lock().unwrap().len(), n, "kilitliyken giriş uygulanmamalı");
    env.host.set_control(sid, true);
    let seen = pump(&mut s, &mut cv, Duration::from_millis(1200)).await;
    assert!(seen.contains(&Seen::Control(true)));
    s.send_input(InputEvent::MouseMove { x: 6, y: 6 });
    assert!(wait_until(3, || env.input_log.lock().unwrap().len() > n).await);

    // istatistikler + düzgün çıkış
    assert!(s.stats.rx_bytes.load(Ordering::Relaxed) > 1000 && s.stats.tx_bytes.load(Ordering::Relaxed) > 100);
    s.disconnect();
    assert!(wait_until(3, || env.host.sessions().is_empty()).await);
    assert!(env.released.load(Ordering::SeqCst) >= 1, "basılı tuşlar bırakılmalı");
    let log = std::fs::read_to_string(env.cfg.dir.join("connections.log")).unwrap();
    assert!(log.contains("BAŞARILI") && log.contains("OTURUM SONU"), "{log}");
}

#[tokio::test]
async fn wrong_password_refused_then_locked_out() {
    let env = start_host().await;
    let c = Arc::new(Mutex::new(String::new()));
    for _ in 0..5 {
        match viewer::connect(params(&env, "yanlis-parola", c.clone())).await {
            Err(ConnectError::Auth(m)) => assert!(m.contains("Parola")),
            Err(e) => panic!("beklenmeyen hata: {e}"),
            Ok(_) => panic!("yanlış parola kabul edildi!"),
        }
    }
    assert_eq!(env.approvals.load(Ordering::SeqCst), 0, "parola yanlışken kullanıcıya onay sorulmamalı");
    // 6. deneme: doğru parola olsa bile IP kilitli
    match viewer::connect(params(&env, &env.pw, c.clone())).await {
        Err(ConnectError::Network(_)) => {}
        Err(e) => panic!("kilit beklenirdi: {e}"),
        Ok(_) => panic!("kilitli IP bağlanabildi!"),
    }
    let log = std::fs::read_to_string(env.cfg.dir.join("connections.log")).unwrap();
    assert_eq!(log.matches("BAŞARISIZ").count(), 5);
    assert!(log.contains("ENGELLENDİ") && log.contains("kilitlendi"));
}

#[tokio::test]
async fn approval_denied_and_reduced_permissions_and_trusted_device() {
    let env = start_host().await;
    let c = Arc::new(Mutex::new(String::new()));
    *env.approve.lock().unwrap() = None;
    match viewer::connect(params(&env, &env.pw, c.clone())).await {
        Err(ConnectError::Auth(m)) => assert!(m.contains("reddedildi"), "{m}"),
        _ => panic!("reddedilmeliydi"),
    }
    assert!(env.host.sessions().is_empty());

    // yalnızca izleme: kontrol/pano/dosya yok
    *env.approve.lock().unwrap() = Some(Permissions::default());
    let mut s = viewer::connect(params(&env, &env.pw, c.clone())).await.unwrap();
    assert_eq!(s.info.perms, Permissions::default());
    let mut cv = Canvas::new();
    assert!(!pump(&mut s, &mut cv, Duration::from_millis(600)).await.is_empty(), "görüntü yine de akmalı");
    s.send_input(InputEvent::MouseMove { x: 1, y: 1 });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(env.input_log.lock().unwrap().is_empty(), "kontrol izni yokken giriş uygulanmamalı");
    let ctx = s.file_ctx();
    let tr = rc_core::transfer::Transfer::new();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x").unwrap();
    assert!(viewer::upload(&ctx, vec![dir.path().join("a.txt")], &tr).await.is_err(), "dosya izni yokken yükleme reddedilmeli");
    s.disconnect();
    drop(s);

    // önceden yetkili cihaz: onay sorulmaz (parola yine gerekir)
    env.cfg.update(|c| c.trusted_devices.push(rc_core::config::TrustedDevice { id: "123456789".into(), name: "x".into() }));
    let before = env.approvals.load(Ordering::SeqCst);
    let s2 = viewer::connect(params(&env, &env.pw, c.clone())).await.unwrap();
    assert_eq!(env.approvals.load(Ordering::SeqCst), before);
    drop(s2);
    let s3 = viewer::connect(params(&env, "yanlis", c)).await;
    assert!(matches!(s3, Err(ConnectError::Auth(_))), "yetkili cihaz bile parolasız bağlanamaz");
}

#[tokio::test]
async fn ip_rules_block_before_handshake() {
    let env = start_host().await;
    let c = Arc::new(Mutex::new(String::new()));
    env.cfg.update(|c| c.block_ips = vec!["127.0.0.1".into()]);
    assert!(matches!(viewer::connect(params(&env, &env.pw, c.clone())).await, Err(ConnectError::Network(_))));
    env.cfg.update(|c| {
        c.block_ips.clear();
        c.allow_ips = vec!["10.1.2.0/24".into()];
    });
    assert!(matches!(viewer::connect(params(&env, &env.pw, c.clone())).await, Err(ConnectError::Network(_))));
    env.cfg.update(|c| c.allow_ips = vec!["127.0.0.0/8".into()]);
    assert!(viewer::connect(params(&env, &env.pw, c)).await.is_ok());
    let log = std::fs::read_to_string(env.cfg.dir.join("connections.log")).unwrap();
    assert!(log.matches("ENGELLENDİ").count() == 2 && log.contains("IP kuralı"));
}

#[tokio::test]
async fn panic_button_kills_active_session() {
    let env = start_host().await;
    let c = Arc::new(Mutex::new(String::new()));
    let mut s = viewer::connect(params(&env, &env.pw, c)).await.unwrap();
    let mut cv = Canvas::new();
    let _ = pump(&mut s, &mut cv, Duration::from_millis(300)).await;
    assert_eq!(env.host.sessions().len(), 1);
    env.host.kill_all();
    let mut closed = None;
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && closed.is_none() {
        for e in pump(&mut s, &mut cv, Duration::from_millis(200)).await {
            if let Seen::Closed(r, g) = e {
                closed = Some((r, g));
            }
        }
    }
    let (reason, graceful) = closed.expect("oturum kapanmalı");
    assert!(reason.contains("sonlandırıldı") && graceful, "{reason}");
    assert!(wait_until(3, || env.host.sessions().is_empty()).await);
    assert!(env.released.load(Ordering::SeqCst) >= 1);
    // panikten sonra otomatik yeniden bağlanma penceresi açılmamalı: yeniden onay istenir
    let before = env.approvals.load(Ordering::SeqCst);
    let c2 = Arc::new(Mutex::new(String::new()));
    let _s2 = viewer::connect(params(&env, &env.pw, c2)).await.unwrap();
    assert_eq!(env.approvals.load(Ordering::SeqCst), before + 1);
}

#[tokio::test]
async fn certificate_pinning_detects_change() {
    let env = start_host().await;
    let c = Arc::new(Mutex::new(String::new()));
    let s = viewer::connect(params(&env, &env.pw, c.clone())).await.unwrap();
    let fp = s.peer_fp;
    drop(s);
    let mut p = params(&env, &env.pw, c.clone());
    p.pinned_fp = Some(fp);
    assert!(viewer::connect(p.clone()).await.is_ok(), "aynı sertifika kabul edilmeli");
    p.pinned_fp = Some([9u8; 32]);
    assert!(matches!(viewer::connect(p.clone()).await, Err(ConnectError::CertChanged { .. })));
    p.accept_new_cert = true;
    assert!(viewer::connect(p).await.is_ok());
}

fn write_tree(root: &std::path::Path) {
    std::fs::create_dir_all(root.join("belgeler/alt")).unwrap();
    let big: Vec<u8> = (0..2_500_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(root.join("belgeler/büyük.bin"), big).unwrap();
    std::fs::write(root.join("belgeler/alt/not ğ.txt"), "içerik").unwrap();
    std::fs::write(root.join("tek.txt"), "tek").unwrap();
}

#[tokio::test]
async fn file_sharing_upload_download_and_sandbox() {
    let env = start_host().await;
    let c = Arc::new(Mutex::new(String::new()));
    let mut s = viewer::connect(params(&env, &env.pw, c)).await.unwrap();
    let mut cv = Canvas::new();
    let _ = pump(&mut s, &mut cv, Duration::from_millis(200)).await;
    let ctx = s.file_ctx();
    let shared = PathBuf::from(env.cfg.get().shared_folder);
    write_tree(&shared);
    std::fs::create_dir_all(shared.join("belgeler")).unwrap();

    // listeleme
    let root = viewer::list_remote(&ctx, "").await.unwrap();
    assert_eq!(root.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["belgeler", "tek.txt"]);
    assert!(root[0].is_dir && !root[1].is_dir);
    let sub = viewer::list_remote(&ctx, "belgeler").await.unwrap();
    assert_eq!(sub.len(), 2);

    // paylaşılan klasör dışına çıkış denemeleri
    assert!(viewer::list_remote(&ctx, "..").await.is_err());
    assert!(viewer::list_remote(&ctx, "../..").await.is_err());
    let out = env.dir.path().join("indirilen");
    let tr = rc_core::transfer::Transfer::new();
    assert!(viewer::download(&ctx, "../cfg/config.json", &out, &tr).await.is_err(), "ayar dosyası indirilememeli");
    assert!(!out.join("config.json").exists());

    // indirme (klasör) + bütünlük
    let tr = rc_core::transfer::Transfer::new();
    let sum = viewer::download(&ctx, "belgeler", &out, &tr).await.unwrap();
    assert_eq!(sum.files, 2);
    assert_eq!(std::fs::read(out.join("belgeler/büyük.bin")).unwrap(), std::fs::read(shared.join("belgeler/büyük.bin")).unwrap());
    assert_eq!(std::fs::read_to_string(out.join("belgeler/alt/not ğ.txt")).unwrap(), "içerik");
    assert_eq!(rc_core::transfer::TState::Done, tr.state());

    // tek dosya indirme
    let tr = rc_core::transfer::Transfer::new();
    viewer::download(&ctx, "tek.txt", &out, &tr).await.unwrap();
    assert_eq!(std::fs::read_to_string(out.join("tek.txt")).unwrap(), "tek");

    // yükleme -> ana bilgisayarın gelen klasörü
    let local = tempfile::tempdir().unwrap();
    write_tree(local.path());
    let tr = rc_core::transfer::Transfer::new();
    viewer::upload(&ctx, vec![local.path().join("belgeler"), local.path().join("tek.txt")], &tr).await.unwrap();
    let inbox = PathBuf::from(env.cfg.get().inbox_folder);
    assert_eq!(std::fs::read(inbox.join("belgeler/büyük.bin")).unwrap(), std::fs::read(local.path().join("belgeler/büyük.bin")).unwrap());
    assert!(inbox.join("belgeler/alt/not ğ.txt").exists() && inbox.join("tek.txt").exists());

    // yanlış belirteç reddedilir
    let mut bad = ctx.clone();
    bad.token = [1u8; 16];
    let tr = rc_core::transfer::Transfer::new();
    assert!(viewer::upload(&bad, vec![local.path().join("tek.txt")], &tr).await.is_err());

    // oturum bitince dosya kanalı da geçersiz
    s.disconnect();
    assert!(wait_until(3, || env.host.sessions().is_empty()).await);
    let tr = rc_core::transfer::Transfer::new();
    assert!(viewer::upload(&ctx, vec![local.path().join("tek.txt")], &tr).await.is_err());
    let log = std::fs::read_to_string(env.cfg.dir.join("connections.log")).unwrap();
    assert!(log.contains("DOSYA") && log.contains("yükleme") && log.contains("indirme"));
}

#[tokio::test]
async fn discovery_finds_peer_on_loopback() {
    use rc_core::discovery::Discovery;
    let (p1, p2) = (41_000 + (std::process::id() % 5000) as u16, 46_500 + (std::process::id() % 5000) as u16);
    let a = Discovery::start("111111111".into(), "Bilgisayar-A".into(), 21118, p1, vec![format!("127.0.0.1:{p2}").parse().unwrap()]).unwrap();
    let b = Discovery::start("222222222".into(), "Bilgisayar-B".into(), 21118, p2, vec![format!("127.0.0.1:{p1}").parse().unwrap()]).unwrap();
    assert!(wait_until(6, || !a.list().is_empty() && !b.list().is_empty()).await, "cihazlar birbirini bulmalı");
    let la = a.list();
    assert_eq!(la[0].id, "222222222");
    assert_eq!(la[0].name, "Bilgisayar-B");
    assert_eq!(la[0].addr.port(), 21118);
    assert_eq!(b.list()[0].name, "Bilgisayar-A");
}
