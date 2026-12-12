#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! RemoteControl: LAN uzaktan masaüstü uygulaması (arayüz).
mod home;
mod i18n;
mod keys;
mod remote;
mod win;

use eframe::egui;
use i18n::Lang;
use rc_core::config::{default_data_dir, ConfigStore};
use rc_core::discovery::Discovery;
use rc_core::host::*;
use rc_core::proto::{Permissions, DISCOVERY_PORT};
use rc_core::viewer::{ConnectError, ViewerSession};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub struct Pending {
    pub req: IncomingRequest,
    pub perms: Permissions,
    pub tx: Option<oneshot::Sender<Approval>>,
    pub created: Instant,
}

pub type Mailbox<T> = Arc<Mutex<Option<T>>>;

pub struct App {
    pub rt: Arc<tokio::runtime::Runtime>,
    pub cfg: Arc<ConfigStore>,
    pub lang: Lang,
    pub host: Option<Arc<HostServer>>,
    pub host_err: Option<String>,
    pub shutdown: CancellationToken,
    pub host_events: mpsc::UnboundedReceiver<HostEvent>,
    pub pending: Arc<Mutex<Vec<Pending>>>,
    pub discovery: Option<Discovery>,
    pub log: VecDeque<String>,
    pub local_ips: Vec<String>,
    pub ips_checked: Instant,
    pub initial_password: Option<String>,
    // bağlan formu
    pub connect_input: String,
    pub connect_pw: String,
    pub status: Option<(bool, String)>, // (hata_mı, metin)
    pub connecting: Option<(String, Mailbox<Result<ViewerSession, ConnectError>>)>,
    pub cert_prompt: Option<(rc_core::viewer::ViewerParams, [u8; 32])>,
    // ayarlar
    pub settings: Option<home::SettingsState>,
    pub show_log: bool,
    pub rename: Option<(usize, String)>,
    pub view: Option<remote::Viewer>,
    pub quit_confirm: bool,
    pub ctx: egui::Context,
    pub last_params: Option<rc_core::viewer::ViewerParams>,
}

fn local_ips() -> Vec<String> {
    let mut v = vec![];
    if let Ok(ifs) = if_addrs::get_if_addrs() {
        for i in ifs {
            if let if_addrs::IfAddr::V4(a) = &i.addr {
                if !a.ip.is_loopback() && !a.ip.is_link_local() {
                    v.push(a.ip.to_string());
                }
            }
        }
    }
    v
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Result<App, Box<dyn std::error::Error + Send + Sync>> {
        let dir = default_data_dir();
        let cfg = ConfigStore::open(&dir)?;
        let rt = Arc::new(tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?);
        let (etx, erx) = mpsc::unbounded_channel();
        let pending: Arc<Mutex<Vec<Pending>>> = Arc::new(Mutex::new(vec![]));
        let ctx = cc.egui_ctx.clone();

        #[cfg(windows)]
        rc_core::platform_win::init_process();

        let approver: Approver = {
            let pending = pending.clone();
            let ctx = ctx.clone();
            Arc::new(move |req: IncomingRequest| {
                let (tx, rx) = oneshot::channel();
                pending.lock().unwrap().push(Pending { perms: req.defaults, req, tx: Some(tx), created: Instant::now() });
                ctx.request_repaint();
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
                Box::pin(async move { rx.await.unwrap_or(Approval::Deny) })
            })
        };

        let shutdown = CancellationToken::new();
        let c = cfg.get();
        let mut host = None;
        let mut host_err = None;
        if c.host_enabled {
            match HostServer::new(cfg.clone(), rc_core::platform::native(), approver, etx) {
                Ok(h) => {
                    let addr = format!("0.0.0.0:{}", c.listen_port);
                    match rt.block_on(tokio::net::TcpListener::bind(&addr)) {
                        Ok(l) => {
                            let (h2, s2) = (h.clone(), shutdown.clone());
                            rt.spawn(async move { h2.serve(l, s2).await });
                            host = Some(h);
                        }
                        Err(e) => {
                            host_err = Some(format!("{} bağlantı noktası kullanılamıyor: {e} (başka bir RemoteControl açık olabilir)", c.listen_port))
                        }
                    }
                }
                Err(e) => host_err = Some(e.to_string()),
            }
        }
        let discovery = {
            let _g = rt.enter();
            Discovery::start(c.device_id.clone(), c.device_name.clone(), c.listen_port, DISCOVERY_PORT, vec![]).ok()
        };
        let initial_password = cfg.initial_password.lock().unwrap().clone();
        let mut app = App {
            rt,
            lang: Lang::from_code(&c.language),
            cfg,
            host,
            host_err,
            shutdown,
            host_events: erx,
            pending,
            discovery,
            log: VecDeque::new(),
            local_ips: local_ips(),
            ips_checked: Instant::now(),
            initial_password,
            connect_input: String::new(),
            connect_pw: String::new(),
            status: None,
            connecting: None,
            cert_prompt: None,
            settings: None,
            show_log: false,
            rename: None,
            view: None,
            quit_confirm: false,
            ctx: cc.egui_ctx.clone(),
            last_params: None,
        };
        if app.discovery.is_none() {
            app.log.push_back("Cihaz keşfi başlatılamadı (UDP portu kullanımda olabilir); IP ile bağlanabilirsiniz.".into());
        }
        apply_theme(&cc.egui_ctx, c.dark_theme);
        Ok(app)
    }

    pub fn ctx_for_tasks(&self) -> egui::Context {
        self.ctx.clone()
    }

    pub fn tr(&self, s: &'static str) -> &'static str {
        self.lang.t(s)
    }

    pub fn push_log(&mut self, l: String) {
        self.log.push_back(l);
        while self.log.len() > 300 {
            self.log.pop_front();
        }
    }

    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.host_events.try_recv() {
            match ev {
                HostEvent::SessionStarted(v) => {
                    self.push_log(format!("Bağlantı: {} ({})", v.name, v.peer));
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                }
                HostEvent::SessionEnded { name, peer, secs, reason, .. } => {
                    self.push_log(format!("Oturum bitti: {name} ({peer}), {secs} sn — {reason}"))
                }
                HostEvent::AuthFailed { peer, reason } => self.push_log(format!("Başarısız deneme: {peer} — {reason}")),
                HostEvent::FileActivity { peer, text } => self.push_log(format!("Dosya [{peer}]: {text}")),
                HostEvent::Log(l) => self.push_log(l),
            }
        }
        // onay penceresi kapanmış (zaman aşımı) kayıtları temizle
        self.pending.lock().unwrap().retain(|p| p.tx.as_ref().map(|t| !t.is_closed()).unwrap_or(false));
        if self.ips_checked.elapsed() > Duration::from_secs(5) {
            self.local_ips = local_ips();
            self.ips_checked = Instant::now();
        }
        self.poll_connect(ctx);
        self.poll_view(ctx);
    }

    #[allow(deprecated)]
    fn approvals_ui(&mut self, ctx: &egui::Context) {
        let mut decisions: Vec<(usize, Option<Permissions>)> = vec![];
        {
            let mut pend = self.pending.lock().unwrap();
            for (i, p) in pend.iter_mut().enumerate() {
                let left = 45u64.saturating_sub(p.created.elapsed().as_secs());
                egui::Window::new(self.lang.t("Gelen bağlantı isteği"))
                    .id(egui::Id::new(("approve", i)))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.heading(format!("{} ", p.req.client_name));
                        ui.label(format!("IP: {}   Cihaz ID: {}", p.req.peer.ip(), rc_core::config::format_id(&p.req.client_id)));
                        ui.add_space(6.0);
                        ui.label(self.lang.t("Bu kişiye verilecek izinler:"));
                        ui.checkbox(&mut p.perms.control, self.lang.t("Fare ve klavyeyi kontrol etme"));
                        ui.checkbox(&mut p.perms.clipboard, self.lang.t("Pano paylaşımı"));
                        ui.checkbox(&mut p.perms.files, self.lang.t("Dosya aktarımı / paylaşılan klasör"));
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(format!("{} {left} sn", self.lang.t("Otomatik reddedilmesine:"))).weak());
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(self.lang.t("Kabul et")).fill(egui::Color32::from_rgb(34, 139, 87))).clicked() {
                                decisions.push((i, Some(p.perms)));
                            }
                            if ui.button(self.lang.t("Reddet")).clicked() {
                                decisions.push((i, None));
                            }
                            if ui.button(self.lang.t("Kabul et ve bu cihaza güven")).on_hover_text(self.lang.t("Bu cihaz sonraki bağlantılarda onay sormadan bağlanır (parola yine gerekir)")).clicked() {
                                decisions.push((i, Some(p.perms)));
                                self.cfg.update(|c| {
                                    if !c.trusted_devices.iter().any(|d| d.id == p.req.client_id) {
                                        c.trusted_devices.push(rc_core::config::TrustedDevice { id: p.req.client_id.clone(), name: p.req.client_name.clone() });
                                    }
                                });
                            }
                        });
                    });
            }
            decisions.sort_by(|a, b| b.0.cmp(&a.0));
            decisions.dedup_by_key(|d| d.0);
            for (i, d) in decisions {
                if let Some(tx) = pend.get_mut(i).and_then(|p| p.tx.take()) {
                    let _ = tx.send(match d {
                        Some(p) => Approval::Allow(p),
                        None => Approval::Deny,
                    });
                }
                pend.remove(i);
            }
        }
    }

    /// Etkin bağlantı varken ana pencere simge durumunda olsa bile görünen küçük gösterge.
    fn indicator(&mut self, ctx: &egui::Context) {
        let Some(host) = self.host.clone() else { return };
        let sessions = host.sessions();
        if sessions.is_empty() {
            return;
        }
        let text = format!("• {} — {}", self.lang.t("Uzaktan bağlantı etkin"), sessions.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(", "));
        let mon = ctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1280.0, 800.0));
        let w = 420.0;
        let kill = self.lang.t("Kes");
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("rc-indicator"),
            egui::ViewportBuilder::default()
                .with_title("RemoteControl")
                .with_inner_size([w, 40.0])
                .with_position([(mon.x - w) / 2.0, 0.0])
                .with_decorations(false)
                .with_always_on_top()
                .with_resizable(false),
            |ui, _class| {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::from_rgb(170, 30, 30)).inner_margin(8)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&text).color(egui::Color32::WHITE).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(kill).clicked() {
                                host.kill_all();
                            }
                        });
                    });
                });
            },
        );
    }
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let accent = egui::Color32::from_rgb(59, 130, 246);
    v.selection.bg_fill = accent;
    v.hyperlink_color = accent;
    if dark {
        v.panel_fill = egui::Color32::from_rgb(18, 20, 26);
        v.window_fill = egui::Color32::from_rgb(26, 29, 37);
        v.extreme_bg_color = egui::Color32::from_rgb(12, 14, 18);
    }
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
    });
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if START_MINIMIZED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.pump(ctx);
        // Ağ görevleri ve istatistikler için düzenli yenileme
        ctx.request_repaint_after(Duration::from_millis(if self.view.is_some() { 16 } else { 250 }));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.view.is_some() {
            self.remote_ui(ui);
        } else {
            self.home_ui(ui);
        }
        self.approvals_ui(&ctx);
        self.cert_prompt_ui(&ctx);
        self.settings_ui(&ctx);
        self.indicator(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            let active = self.host.as_ref().map(|h| !h.sessions().is_empty()).unwrap_or(false) || self.view.is_some();
            if active && !self.quit_confirm {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.quit_confirm = true;
            }
        }
        if self.quit_confirm {
            egui::Window::new(self.tr("Çıkış")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(&ctx, |ui| {
                ui.label(self.tr("Etkin bağlantılar var. Çıkarsanız tüm bağlantılar kesilir."));
                ui.horizontal(|ui| {
                    if ui.button(self.tr("Çık")).clicked() {
                        self.quit_confirm = false;
                        if let Some(h) = &self.host {
                            h.kill_all();
                        }
                        self.view = None;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button(self.tr("Vazgeç")).clicked() {
                        self.quit_confirm = false;
                    }
                });
            });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(h) = &self.host {
            h.kill_all();
        }
        self.shutdown.cancel();
    }
}

static START_MINIMIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn install_crash_log() {
    let dir = default_data_dir();
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
            use std::io::Write;
            let _ = writeln!(f, "{} | {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), info);
        }
        default(info);
    }));
}

fn main() -> eframe::Result {
    install_crash_log();
    let minimized = std::env::args().any(|a| a == "--minimized");
    START_MINIMIZED.store(minimized, std::sync::atomic::Ordering::Relaxed);
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RemoteControl")
            .with_inner_size([1040.0, 700.0])
            .with_min_inner_size([820.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("RemoteControl", opts, Box::new(|cc| Ok(Box::new(App::new(cc)?))))
}
