//! Uzak oturum ekranı: görüntü, giriş aktarımı, araç çubuğu, yeniden bağlanma, dosya aktarımı.
use crate::home::{card, fmt_bytes, fmt_secs};
use crate::keys;
use crate::{App, Mailbox};
use eframe::egui::{self, Color32, RichText};
use rc_core::proto::{DirEntry, InputEvent, QualityMode};
use rc_core::transfer::{TState, Transfer};
use rc_core::viewer::{self, ConnectError, ViewerEvent, ViewerParams, ViewerSession};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_RECONNECT: u32 = 6;
const RECONNECT_DELAYS: [u64; 6] = [1, 2, 3, 5, 8, 10];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Auto30,
    Auto60,
    High,
    Medium,
    Low,
}

impl Quality {
    fn label(self) -> &'static str {
        match self {
            Quality::Auto30 => "Otomatik (30 FPS)",
            Quality::Auto60 => "Otomatik (60 FPS)",
            Quality::High => "Yüksek kalite",
            Quality::Medium => "Orta kalite",
            Quality::Low => "Düşük kalite (hızlı)",
        }
    }
    fn mode(self) -> QualityMode {
        match self {
            Quality::Auto30 => QualityMode::Auto { max_fps: 30 },
            Quality::Auto60 => QualityMode::Auto { max_fps: 60 },
            Quality::High => QualityMode::Manual { quality: 90, fps: 30 },
            Quality::Medium => QualityMode::Manual { quality: 60, fps: 30 },
            Quality::Low => QualityMode::Manual { quality: 35, fps: 20 },
        }
    }
}

#[derive(Clone)]
enum Op {
    Upload(Vec<PathBuf>),
    Download { remote: String, dest: PathBuf },
}

struct TransferItem {
    label: String,
    tr: Arc<Transfer>,
    op: Op,
}

#[derive(Default)]
struct FileUi {
    open: bool,
    tab: usize,
    path: String,
    listing: Option<Result<Vec<DirEntry>, String>>,
    list_mb: Option<Mailbox<Result<Vec<DirEntry>, String>>>,
    selected: BTreeSet<String>,
    dest: Option<PathBuf>,
    items: Vec<TransferItem>,
}

struct Reco {
    attempt: u32,
    next_at: Instant,
    inflight: Option<Mailbox<Result<ViewerSession, ConnectError>>>,
    last_err: String,
}

pub struct Viewer {
    sess: Option<ViewerSession>,
    params: ViewerParams,
    addr: String,
    host_name: String,
    host_id: String,
    started: Instant,
    tex: Option<egui::TextureHandle>,
    tex_dims: [usize; 2],
    monitor: u32,
    control_on: bool,
    remote_ctl: bool,
    fit: bool,
    fullscreen: bool,
    show_info: bool,
    quality: Quality,
    clip_on: bool,
    mods: (bool, bool, bool),
    last_mouse: Option<(u16, u16)>,
    pressed: HashSet<u8>,
    delayed: Vec<(Instant, Vec<InputEvent>)>,
    // istatistik
    st_t: Instant,
    st_bytes: u64,
    st_frames: u64,
    speed: f64,
    fps: f64,
    reco: Option<Reco>,
    files: FileUi,
}

impl Viewer {
    pub fn new(sess: ViewerSession, params: ViewerParams, addr: String) -> Viewer {
        let monitor = sess.info.monitors.iter().find(|m| m.primary).map(|m| m.index).unwrap_or(0);
        Viewer {
            host_name: sess.info.host_name.clone(),
            host_id: sess.host_id.clone(),
            control_on: sess.info.perms.control,
            remote_ctl: sess.info.perms.control,
            clip_on: sess.info.perms.clipboard,
            sess: Some(sess),
            params,
            addr,
            started: Instant::now(),
            tex: None,
            tex_dims: [0, 0],
            monitor,
            fit: true,
            fullscreen: false,
            show_info: false,
            quality: Quality::Auto30,
            mods: (false, false, false),
            last_mouse: None,
            pressed: HashSet::new(),
            delayed: vec![],
            st_t: Instant::now(),
            st_bytes: 0,
            st_frames: 0,
            speed: 0.0,
            fps: 0.0,
            reco: None,
            files: FileUi { path: String::new(), ..Default::default() },
        }
    }

    fn can_send(&self) -> bool {
        self.sess.as_ref().map(|s| s.info.perms.control).unwrap_or(false) && self.remote_ctl && self.control_on
    }
}

fn combo(s: &ViewerSession, keys: &[u16]) {
    for k in keys {
        s.send_input(InputEvent::Key { vk: *k, down: true });
    }
    for k in keys.iter().rev() {
        s.send_input(InputEvent::Key { vk: *k, down: false });
    }
}

impl App {
    /// Oturum olaylarını işler, yeniden bağlanmayı yürütür.
    pub fn poll_view(&mut self, ctx: &egui::Context) {
        let Some(mut v) = self.view.take() else { return };
        let mut end: Option<(bool, String)> = None; // (hata_mı, mesaj)

        if let Some(sess) = v.sess.as_mut() {
            while let Ok(ev) = sess.events.try_recv() {
                match ev {
                    ViewerEvent::Frame(f) => {
                        let dims = [f.width as usize, f.height as usize];
                        if v.tex.is_none() || v.tex_dims != dims {
                            v.tex = Some(ctx.load_texture("remote", egui::ColorImage::filled(dims, Color32::BLACK), egui::TextureOptions::LINEAR));
                            v.tex_dims = dims;
                        }
                        v.monitor = f.monitor;
                        if let Some(t) = v.tex.as_mut() {
                            for r in &f.rects {
                                let img = egui::ColorImage::from_rgba_unmultiplied([r.w as usize, r.h as usize], &r.rgba);
                                t.set_partial([r.x as usize, r.y as usize], img, egui::TextureOptions::LINEAR);
                            }
                        }
                    }
                    ViewerEvent::ControlState(c) => v.remote_ctl = c,
                    ViewerEvent::Closed { reason, graceful } => {
                        let secs = v.started.elapsed().as_secs();
                        self.cfg.note_recent(&v.addr, &v.host_id, &v.host_name, secs);
                        if graceful {
                            end = Some((false, format!("{} {}: {}", self.lang.t("Bağlantı sona erdi"), v.host_name, reason)));
                        } else {
                            v.sess = None;
                            v.reco = Some(Reco { attempt: 0, next_at: Instant::now() + Duration::from_secs(1), inflight: None, last_err: reason });
                        }
                        break;
                    }
                }
            }
        }

        // gecikmeli girişler (yapıştırma için pano senkronunu bekle)
        let now = Instant::now();
        if let Some(s) = v.sess.as_ref() {
            let mut keep = vec![];
            for (t, evs) in v.delayed.drain(..) {
                if t <= now {
                    for e in evs {
                        s.send_input(e);
                    }
                } else {
                    keep.push((t, evs));
                }
            }
            v.delayed = keep;
        }

        // istatistik (yaklaşık 1 sn)
        if let Some(s) = v.sess.as_ref() {
            let dt = v.st_t.elapsed().as_secs_f64();
            if dt >= 1.0 {
                use std::sync::atomic::Ordering::Relaxed;
                let bytes = s.stats.rx_bytes.load(Relaxed) + s.stats.tx_bytes.load(Relaxed);
                let frames = s.stats.frames.load(Relaxed);
                v.speed = (bytes - v.st_bytes) as f64 / dt;
                v.fps = (frames - v.st_frames) as f64 / dt;
                v.st_bytes = bytes;
                v.st_frames = frames;
                v.st_t = Instant::now();
            }
        }

        // otomatik yeniden bağlanma
        if end.is_none() {
            if let Some(r) = v.reco.as_mut() {
                let done = r.inflight.as_ref().and_then(|m| m.lock().unwrap().take());
                match done {
                    Some(Ok(sess)) => {
                        sess.select_monitor(v.monitor);
                        sess.set_quality(v.quality.mode());
                        v.control_on = sess.info.perms.control;
                        v.remote_ctl = sess.info.perms.control;
                        v.sess = Some(sess);
                        v.reco = None;
                        v.started = Instant::now();
                        self.push_log(format!("{} {}", self.lang.t("Yeniden bağlanıldı:"), v.host_name));
                    }
                    Some(Err(ConnectError::Network(e))) => {
                        r.inflight = None;
                        r.attempt += 1;
                        r.last_err = e;
                        if r.attempt >= MAX_RECONNECT {
                            end = Some((true, format!("{}: {}", self.lang.t("Yeniden bağlanılamadı"), r.last_err)));
                        } else {
                            r.next_at = Instant::now() + Duration::from_secs(RECONNECT_DELAYS[r.attempt as usize]);
                        }
                    }
                    Some(Err(e)) => end = Some((true, format!("{}: {}", self.lang.t("Yeniden bağlanılamadı"), e))),
                    None => {
                        if r.inflight.is_none() && Instant::now() >= r.next_at {
                            let mb: Mailbox<Result<ViewerSession, ConnectError>> = Arc::new(Mutex::new(None));
                            let mb2 = mb.clone();
                            let p = v.params.clone();
                            let c = ctx.clone();
                            self.rt.spawn(async move {
                                let res = viewer::connect(p).await;
                                *mb2.lock().unwrap() = Some(res);
                                c.request_repaint();
                            });
                            r.inflight = Some(mb);
                        }
                    }
                }
            }
        }

        // dosya listesi yanıtı
        let list_res = v.files.list_mb.as_ref().and_then(|mb| mb.lock().unwrap().take());
        if let Some(r) = list_res {
            v.files.listing = Some(r);
            v.files.list_mb = None;
        }

        if let Some((is_err, msg)) = end {
            self.status = Some((is_err, msg));
            if v.fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            return; // v düşer, oturum kapanır
        }
        self.view = Some(v);
    }

    pub fn remote_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut v) = self.view.take() else { return };
        let l = self.lang;
        let ctx = ui.ctx().clone();
        let mut disconnect = false;
        let mut do_release = false;

        egui::Panel::top("rtb").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(v.host_name.clone()).strong());
                if let Some(s) = v.sess.as_ref() {
                    let perms = s.info.perms;
                    // kontrol durumu
                    let (txt, col) = if !perms.control {
                        (l.t("Yalnızca izleme"), Color32::from_rgb(220, 160, 40))
                    } else if !v.remote_ctl {
                        (l.t("Ana bilgisayar kontrolü kilitledi"), Color32::from_rgb(220, 160, 40))
                    } else if v.control_on {
                        (l.t("Kontrol AKTİF"), Color32::from_rgb(60, 190, 110))
                    } else {
                        (l.t("Kontrol pasif"), Color32::GRAY)
                    };
                    ui.label(RichText::new(txt).color(col).strong());
                    if perms.control && ui.button(if v.control_on { l.t("Kontrolü kapat") } else { l.t("Kontrolü aç") }).clicked() {
                        v.control_on = !v.control_on;
                        if !v.control_on {
                            do_release = true;
                        }
                    }
                    ui.separator();
                    egui::ComboBox::from_id_salt("q").selected_text(l.t(v.quality.label())).show_ui(ui, |ui| {
                        for q in [Quality::Auto30, Quality::Auto60, Quality::High, Quality::Medium, Quality::Low] {
                            if ui.selectable_value(&mut v.quality, q, l.t(q.label())).clicked() {
                                if let Some(s) = v.sess.as_ref() {
                                    s.set_quality(q.mode());
                                }
                            }
                        }
                    });
                    if ui.selectable_label(v.fit, l.t("Pencereye sığdır")).clicked() {
                        v.fit = true;
                    }
                    if ui.selectable_label(!v.fit, l.t("Orijinal boyut")).clicked() {
                        v.fit = false;
                    }
                    if ui.selectable_label(v.fullscreen, l.t("Tam ekran")).clicked() {
                        v.fullscreen = !v.fullscreen;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(v.fullscreen));
                    }
                    if s.info.monitors.len() > 1 {
                        let cur = s.info.monitors.iter().find(|m| m.index == v.monitor);
                        let label = cur.map(|m| format!("{} {} ({}×{})", l.t("Monitör"), m.index + 1, m.w, m.h)).unwrap_or_else(|| l.t("Monitör").into());
                        egui::ComboBox::from_id_salt("mon").selected_text(label).show_ui(ui, |ui| {
                            for m in &s.info.monitors {
                                if ui.selectable_label(m.index == v.monitor, format!("{} {} — {} ({}×{})", l.t("Monitör"), m.index + 1, m.name, m.w, m.h)).clicked() {
                                    s.select_monitor(m.index);
                                    v.monitor = m.index;
                                }
                            }
                        });
                    }
                    if perms.files && ui.selectable_label(v.files.open, l.t("Dosya aktarımı")).clicked() {
                        v.files.open = !v.files.open;
                    }
                    if perms.clipboard {
                        if ui.selectable_label(v.clip_on, l.t("Pano senkronu")).clicked() {
                            v.clip_on = !v.clip_on;
                            s.clip_enabled.store(v.clip_on, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    if perms.control {
                        ui.menu_button(l.t("Özel tuşlar"), |ui| {
                            if ui.button("Windows").clicked() {
                                combo(s, &[keys::VK_LWIN]);
                                ui.close();
                            }
                            if ui.button("Win + R").clicked() {
                                combo(s, &[keys::VK_LWIN, 0x52]);
                                ui.close();
                            }
                            if ui.button("Win + D").clicked() {
                                combo(s, &[keys::VK_LWIN, 0x44]);
                                ui.close();
                            }
                            if ui.button("Alt + Tab").clicked() {
                                combo(s, &[keys::VK_MENU, keys::VK_TAB]);
                                ui.close();
                            }
                            if ui.button("Ctrl + Shift + Esc").clicked() {
                                combo(s, &[keys::VK_CONTROL, keys::VK_SHIFT, keys::VK_ESCAPE]);
                                ui.close();
                            }
                            if ui.button("Alt + F4").clicked() {
                                combo(s, &[keys::VK_MENU, keys::VK_F4]);
                                ui.close();
                            }
                            if ui.button("PrintScreen").clicked() {
                                combo(s, &[keys::VK_SNAPSHOT]);
                                ui.close();
                            }
                            ui.label(RichText::new(l.t("Ctrl+Alt+Del Windows tarafından uzaktan gönderilemez")).small().weak());
                        });
                    }
                    if ui.selectable_label(v.show_info, l.t("Bilgi")).clicked() {
                        v.show_info = !v.show_info;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new(l.t("Bağlantıyı kes")).strong()).fill(Color32::from_rgb(190, 40, 40))).clicked() {
                        disconnect = true;
                    }
                });
            });
        });

        if do_release {
            release_mods(&mut v);
        }
        if let Some(r) = &v.reco {
            let wait = r.next_at.saturating_duration_since(Instant::now()).as_secs();
            egui::CentralPanel::default().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.spinner();
                    ui.heading(l.t("Bağlantı koptu — yeniden bağlanılıyor"));
                    ui.label(format!("{} {}/{}", l.t("Deneme"), (r.attempt + 1).min(MAX_RECONNECT), MAX_RECONNECT));
                    if r.inflight.is_some() {
                        ui.label(l.t("Bağlanılıyor…"));
                    } else {
                        ui.label(format!("{} {} sn", l.t("Sonraki deneme:"), wait));
                    }
                    ui.label(RichText::new(&r.last_err).weak());
                    ui.label(RichText::new(l.t("Karşı taraf kullanıcısı bağlantıyı kendi kestiyse yeniden onay istenir.")).small().weak());
                    if ui.button(l.t("Vazgeç")).clicked() {
                        disconnect = true;
                    }
                });
            });
        } else {
            self.draw_remote(ui, &mut v);
        }

        self.info_window(&ctx, &mut v);
        self.files_window(&ctx, &mut v);

        if disconnect {
            let secs = v.started.elapsed().as_secs();
            if let Some(s) = v.sess.as_ref() {
                s.disconnect();
                self.cfg.note_recent(&v.addr, &v.host_id, &v.host_name, secs);
            }
            if v.fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            self.status = None;
            return;
        }
        self.view = Some(v);
    }

    fn draw_remote(&mut self, ui: &mut egui::Ui, v: &mut Viewer) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(8, 8, 10))).show(ui, |ui| {
            let Some(tex) = v.tex.clone() else {
                ui.centered_and_justified(|ui| {
                    ui.spinner();
                });
                return;
            };
            let [w, h] = v.tex_dims;
            let (w, h) = (w as f32, h as f32);
            let avail = ui.available_size();
            let fit = v.fit;
            let mut draw = |ui: &mut egui::Ui, v: &mut Viewer, alloc: egui::Vec2, img_size: egui::Vec2| {
                let (resp, painter) = ui.allocate_painter(alloc, egui::Sense::click_and_drag());
                let img_rect = egui::Rect::from_center_size(resp.rect.center(), img_size);
                painter.image(tex.id(), img_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                self.handle_input(ui, v, &resp, img_rect);
            };
            if fit {
                let k = (avail.x / w).min(avail.y / h).max(0.01);
                draw(ui, v, avail, egui::vec2(w * k, h * k));
            } else {
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    draw(ui, v, egui::vec2(w, h).max(avail), egui::vec2(w, h));
                });
            }
        });
    }

    fn handle_input(&mut self, ui: &mut egui::Ui, v: &mut Viewer, resp: &egui::Response, img: egui::Rect) {
        if resp.clicked() || resp.drag_started() {
            resp.request_focus();
        }
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true })
        });
        let focused = resp.has_focus();
        if !v.can_send() {
            release_mods(v);
            return;
        }
        let Some(s) = v.sess.as_ref() else { return };

        // değiştirici tuşlar (AltGr = Ctrl+Alt: yalnızca metin yolu, değiştirici gönderilmez)
        let m = ui.input(|i| i.modifiers);
        let altgr = m.ctrl && m.alt;
        let want = if focused { (m.shift, m.ctrl && !altgr, m.alt && !altgr) } else { (false, false, false) };
        for (cur, new, vk) in [(v.mods.0, want.0, keys::VK_SHIFT), (v.mods.1, want.1, keys::VK_CONTROL), (v.mods.2, want.2, keys::VK_MENU)] {
            if cur != new {
                s.send_input(InputEvent::Key { vk, down: new });
            }
        }
        v.mods = want;

        // fare konumu
        if let Some(p) = resp.hover_pos() {
            if img.contains(p) {
                let nx = (((p.x - img.min.x) / img.width()).clamp(0.0, 1.0) * 65535.0) as u16;
                let ny = (((p.y - img.min.y) / img.height()).clamp(0.0, 1.0) * 65535.0) as u16;
                if v.last_mouse != Some((nx, ny)) {
                    v.last_mouse = Some((nx, ny));
                    s.send_input(InputEvent::MouseMove { x: nx, y: ny });
                }
            }
        }
        let hovered = resp.hovered();
        let events = ui.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::PointerButton { pos, button, pressed, .. } => {
                    let b = match button {
                        egui::PointerButton::Primary => 0u8,
                        egui::PointerButton::Secondary => 1,
                        egui::PointerButton::Middle => 2,
                        egui::PointerButton::Extra1 => 3,
                        egui::PointerButton::Extra2 => 4,
                    };
                    if pressed && img.contains(pos) && hovered {
                        v.pressed.insert(b);
                        s.send_input(InputEvent::MouseButton { button: b, down: true });
                    } else if !pressed && v.pressed.remove(&b) {
                        s.send_input(InputEvent::MouseButton { button: b, down: false });
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } if hovered => {
                    let k = match unit {
                        egui::MouseWheelUnit::Line => 120.0,
                        egui::MouseWheelUnit::Point => 120.0 / 40.0,
                        egui::MouseWheelUnit::Page => 360.0,
                    };
                    s.send_input(InputEvent::Wheel { dx: (delta.x * k) as i32, dy: (delta.y * k) as i32 });
                }
                egui::Event::Key { key, pressed, modifiers, .. } if focused => {
                    if let Some((vk, printable)) = keys::vk(key) {
                        let shortcut = (modifiers.ctrl || modifiers.alt) && !(modifiers.ctrl && modifiers.alt);
                        if !printable || shortcut {
                            s.send_input(InputEvent::Key { vk, down: pressed });
                        }
                    }
                }
                egui::Event::Text(t) if focused => {
                    if !t.is_empty() {
                        s.send_input(InputEvent::Text(t));
                    }
                }
                // egui Ctrl+C/X/V'yi olay olarak yutar; uzak tarafa kısayol olarak ilet
                egui::Event::Copy if focused => combo_keys(s, 0x43),
                egui::Event::Cut if focused => combo_keys(s, 0x58),
                egui::Event::Paste(text) if focused => {
                    if v.clip_on && !text.is_empty() {
                        // Önce yerel panoyu uzağa aktar, sonra Ctrl+V'yi kısa gecikmeyle gönder.
                        s.send_clipboard(text);
                        v.delayed.push((Instant::now() + Duration::from_millis(250), vec![InputEvent::Key { vk: 0x56, down: true }, InputEvent::Key { vk: 0x56, down: false }]));
                    } else {
                        combo_keys(s, 0x56);
                    }
                }
                _ => {}
            }
        }
    }

    fn info_window(&self, ctx: &egui::Context, v: &mut Viewer) {
        if !v.show_info {
            return;
        }
        let l = self.lang;
        let Some(s) = v.sess.as_ref() else { return };
        use std::sync::atomic::Ordering::Relaxed;
        let rtt = s.stats.rtt_ms.load(Relaxed);
        let quality = if rtt < 20 && v.fps >= 20.0 {
            ("İyi", Color32::from_rgb(60, 190, 110))
        } else if rtt < 80 {
            ("Orta", Color32::from_rgb(220, 160, 40))
        } else {
            ("Zayıf", Color32::from_rgb(230, 80, 80))
        };
        let mut open = true;
        egui::Window::new(l.t("Bağlantı bilgileri")).open(&mut open).resizable(false).anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -12.0]).show(ctx, |ui| {
            egui::Grid::new("info").num_columns(2).show(ui, |ui| {
                let rows: Vec<(&str, String)> = vec![
                    ("Anlık hız", format!("{}/s", fmt_bytes(v.speed))),
                    ("Gelen veri", fmt_bytes(s.stats.rx_bytes.load(Relaxed) as f64)),
                    ("Giden veri", fmt_bytes(s.stats.tx_bytes.load(Relaxed) as f64)),
                    ("FPS", format!("{:.0}", v.fps)),
                    ("Gecikme (ping)", format!("{rtt} ms")),
                    ("Çözünürlük", format!("{}×{}", s.stats.width.load(Relaxed), s.stats.height.load(Relaxed))),
                    ("Süre", fmt_secs(v.started.elapsed().as_secs())),
                    ("Adres", v.addr.clone()),
                ];
                for (k, val) in rows {
                    ui.label(l.t(k));
                    ui.label(val);
                    ui.end_row();
                }
                ui.label(l.t("Bağlantı kalitesi"));
                ui.colored_label(quality.1, l.t(quality.0));
                ui.end_row();
            });
        });
        if !open {
            v.show_info = false;
        }
    }

    // ------------------------------------------------------------------ dosya aktarımı

    fn files_window(&self, ctx: &egui::Context, v: &mut Viewer) {
        if !v.files.open {
            return;
        }
        let l = self.lang;
        let Some(s) = v.sess.as_ref() else { return };
        let fctx = s.file_ctx();
        let shared_ok = s.info.shared_folder;
        let rt = self.rt.clone();
        let repaint = ctx.clone();
        let mut open = true;
        let f = &mut v.files;

        let start = |f: &mut FileUi, op: Op| {
            let tr = Transfer::new();
            let label = match &op {
                Op::Upload(p) => format!("{}: {}", l.t("Gönder"), p.iter().filter_map(|x| x.file_name()).map(|n| n.to_string_lossy().to_string()).collect::<Vec<_>>().join(", ")),
                Op::Download { remote, .. } => format!("{}: {}", l.t("İndir"), if remote.is_empty() { "/" } else { remote }),
            };
            spawn_op(&rt, &repaint, fctx.clone(), op.clone(), tr.clone());
            f.items.push(TransferItem { label, tr, op });
        };

        egui::Window::new(l.t("Dosya aktarımı")).open(&mut open).default_width(560.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut f.tab, 0, l.t("Gönder"));
                ui.selectable_value(&mut f.tab, 1, l.t("Paylaşılan klasör (indir)"));
            });
            ui.separator();
            if f.tab == 0 {
                ui.label(l.t("Seçtiğiniz dosya/klasörler karşı bilgisayarın \"gelen dosyalar\" klasörüne gönderilir."));
                ui.horizontal(|ui| {
                    if ui.button(l.t("Dosya seç…")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_files() {
                            start(f, Op::Upload(p));
                        }
                    }
                    if ui.button(l.t("Klasör seç…")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            start(f, Op::Upload(vec![p]));
                        }
                    }
                });
            } else if !shared_ok {
                ui.label(RichText::new(l.t("Karşı bilgisayarda paylaşılan klasör ayarlanmamış.")).color(Color32::from_rgb(220, 160, 40)));
            } else {
                ui.horizontal(|ui| {
                    ui.label(format!("{}: /{}", l.t("Klasör"), f.path));
                    if ui.small_button(l.t("Yenile")).clicked() || (f.listing.is_none() && f.list_mb.is_none()) {
                        let mb: Mailbox<Result<Vec<DirEntry>, String>> = Arc::new(Mutex::new(None));
                        let (mb2, c, fc, p, rc) = (mb.clone(), repaint.clone(), fctx.clone(), f.path.clone(), repaint.clone());
                        let _ = rc;
                        rt.spawn(async move {
                            let r = viewer::list_remote(&fc, &p).await.map_err(|e| e.to_string());
                            *mb2.lock().unwrap() = Some(r);
                            c.request_repaint();
                        });
                        f.list_mb = Some(mb);
                    }
                    if !f.path.is_empty() && ui.small_button(l.t("Üst klasör")).clicked() {
                        f.path = f.path.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_default();
                        f.listing = None;
                        f.selected.clear();
                    }
                });
                match f.listing.clone() {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.colored_label(Color32::from_rgb(235, 90, 90), e);
                    }
                    Some(Ok(entries)) => {
                        egui::ScrollArea::vertical().max_height(200.0).id_salt("rlist").show(ui, |ui| {
                            for e in &entries {
                                let rel = if f.path.is_empty() { e.name.clone() } else { format!("{}/{}", f.path, e.name) };
                                ui.horizontal(|ui| {
                                    let mut sel = f.selected.contains(&rel);
                                    if ui.checkbox(&mut sel, "").changed() {
                                        if sel {
                                            f.selected.insert(rel.clone());
                                        } else {
                                            f.selected.remove(&rel);
                                        }
                                    }
                                    if e.is_dir {
                                        if ui.link(format!("[{}] {}", l.t("Klasör"), e.name)).clicked() {
                                            f.path = rel.clone();
                                            f.listing = None;
                                            f.selected.clear();
                                        }
                                    } else {
                                        ui.label(e.name.clone());
                                        ui.label(RichText::new(fmt_bytes(e.size as f64)).weak());
                                    }
                                });
                            }
                            if entries.is_empty() {
                                ui.label(RichText::new(l.t("Klasör boş")).weak());
                            }
                        });
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(format!("{}: {}", l.t("Hedef klasör"), f.dest.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| l.t("seçilmedi").into())));
                    if ui.button(l.t("Seç…")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            f.dest = Some(p);
                        }
                    }
                });
                let can = f.dest.is_some() && !f.selected.is_empty();
                if ui.add_enabled(can, egui::Button::new(format!("{} ({})", l.t("Seçilenleri indir"), f.selected.len()))).clicked() {
                    let dest = f.dest.clone().unwrap();
                    for rel in f.selected.clone() {
                        start(f, Op::Download { remote: rel, dest: dest.clone() });
                    }
                    f.selected.clear();
                }
            }
            ui.separator();
            ui.label(RichText::new(l.t("AKTARIMLAR")).small().weak());
            let mut redo = None;
            for (i, it) in f.items.iter().enumerate() {
                let (done, total, speed, eta) = it.tr.stats();
                let state = it.tr.state();
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&it.label).strong());
                        match &state {
                            TState::Done => ui.colored_label(Color32::from_rgb(60, 190, 110), l.t("Tamamlandı (SHA-256 doğrulandı)")),
                            TState::Cancelled => ui.colored_label(Color32::GRAY, l.t("İptal edildi")),
                            TState::Failed(e) => ui.colored_label(Color32::from_rgb(235, 90, 90), format!("{}: {e}", l.t("Hata"))),
                            TState::Paused => ui.colored_label(Color32::from_rgb(220, 160, 40), l.t("Duraklatıldı")),
                            TState::Running => ui.label(l.t("Aktarılıyor")),
                        };
                    });
                    let frac = if total > 0 { done as f32 / total as f32 } else if state == TState::Done { 1.0 } else { 0.0 };
                    ui.add(egui::ProgressBar::new(frac.clamp(0.0, 1.0)).show_percentage());
                    let eta_s = eta.map(fmt_secs).unwrap_or_else(|| "—".into());
                    ui.label(RichText::new(format!("{} / {}  •  {}/s  •  {} {}", fmt_bytes(done as f64), fmt_bytes(total as f64), fmt_bytes(speed), l.t("kalan"), eta_s)).small().weak());
                    ui.horizontal(|ui| match state {
                        TState::Running => {
                            if ui.button(l.t("Duraklat")).clicked() {
                                it.tr.pause();
                            }
                            if ui.button(l.t("İptal")).clicked() {
                                it.tr.cancel();
                            }
                        }
                        TState::Paused => {
                            if ui.button(l.t("Devam et")).clicked() {
                                it.tr.resume();
                            }
                            if ui.button(l.t("İptal")).clicked() {
                                it.tr.cancel();
                            }
                        }
                        TState::Cancelled | TState::Failed(_) => {
                            if ui.button(l.t("Kaldığı yerden devam ettir")).clicked() {
                                redo = Some(i);
                            }
                        }
                        TState::Done => {}
                    });
                });
            }
            if let Some(i) = redo {
                let op = f.items[i].op.clone();
                let tr = Transfer::new();
                spawn_op(&rt, &repaint, fctx.clone(), op.clone(), tr.clone());
                f.items[i].tr = tr;
            }
        });
        if !open {
            v.files.open = false;
        }
    }
}

fn spawn_op(rt: &Arc<tokio::runtime::Runtime>, ctx: &egui::Context, fctx: viewer::FileCtx, op: Op, tr: Arc<Transfer>) {
    let c = ctx.clone();
    rt.spawn(async move {
        let r = match op {
            Op::Upload(p) => viewer::upload(&fctx, p, &tr).await,
            Op::Download { remote, dest } => viewer::download(&fctx, &remote, &dest, &tr).await.map(|_| ()),
        };
        // Bağlantı kurulamadan başarısız olduysa (durum hâlâ Running) hatayı görünür kıl.
        if let Err(e) = r {
            let mut st = tr.state.lock().unwrap();
            if matches!(*st, TState::Running | TState::Paused) {
                *st = TState::Failed(e.to_string());
            }
        }
        c.request_repaint();
    });
}

fn combo_keys(s: &ViewerSession, vk: u16) {
    s.send_input(InputEvent::Key { vk, down: true });
    s.send_input(InputEvent::Key { vk, down: false });
}

fn release_mods(v: &mut Viewer) {
    if let Some(s) = v.sess.as_ref() {
        for (on, vk) in [(v.mods.0, keys::VK_SHIFT), (v.mods.1, keys::VK_CONTROL), (v.mods.2, keys::VK_MENU)] {
            if on {
                s.send_input(InputEvent::Key { vk, down: false });
            }
        }
        for b in v.pressed.drain() {
            s.send_input(InputEvent::MouseButton { button: b, down: false });
        }
    }
    v.mods = (false, false, false);
}
