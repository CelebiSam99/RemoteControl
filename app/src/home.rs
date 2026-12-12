//! Ana ekran, ayarlar ve bağlanma akışı.
use crate::{win, App, Mailbox};
use eframe::egui::{self, Color32, RichText};
use rc_core::config::{format_id, TrustedDevice};
use rc_core::platform::system_clipboard_factory;
use rc_core::proto::DEFAULT_PORT;
use rc_core::viewer::{self, ConnectError, ViewerParams};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

pub struct SettingsState {
    pub name: String,
    pub dark: bool,
    pub require_approval: bool,
    pub perm_control: bool,
    pub perm_clipboard: bool,
    pub perm_files: bool,
    pub allow_ips: String,
    pub block_ips: String,
    pub shared: String,
    pub inbox: String,
    pub port: String,
    pub max_fps: u8,
    pub new_pw: String,
    pub new_pw2: String,
    pub autostart: bool,
    pub host_enabled: bool,
    pub trusted: Vec<TrustedDevice>,
    pub msg: Option<(bool, String)>,
}

pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(10)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn fmt_secs(s: u64) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

pub fn fmt_bytes(b: f64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = b;
    let mut i = 0;
    while v >= 1024.0 && i < 3 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{:.0} {}", v, U[i])
    } else {
        format!("{:.1} {}", v, U[i])
    }
}

fn fmt_time(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(ts, 0).single().map(|d| d.format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default()
}

impl App {
    pub fn home_ui(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        egui::Panel::top("hdr").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("RemoteControl").strong());
                ui.label(RichText::new(l.t("Yerel ağ uzaktan masaüstü — internet gerekmez")).weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(l.t("Ayarlar")).clicked() {
                        self.open_settings();
                    }
                    if ui.selectable_label(self.show_log, l.t("Kayıtlar")).clicked() {
                        self.show_log = !self.show_log;
                    }
                });
            });
        });

        // etkin oturum şeridi + panik
        if let Some(host) = self.host.clone() {
            let sessions = host.sessions();
            if !sessions.is_empty() {
                egui::Panel::top("active").show(ui, |ui| {
                    egui::Frame::new().fill(Color32::from_rgb(120, 28, 28)).corner_radius(8).inner_margin(10).show(ui, |ui| {
                        for s in &sessions {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "• {}: {} ({})  {}  {}: {}  {}: {}",
                                        l.t("Bağlı"),
                                        s.name,
                                        s.peer.ip(),
                                        fmt_secs(s.secs),
                                        l.t("giden"),
                                        fmt_bytes(s.tx_bytes as f64),
                                        l.t("gelen"),
                                        fmt_bytes(s.rx_bytes as f64)
                                    ))
                                    .color(Color32::WHITE)
                                    .strong(),
                                );
                                let ctl = s.control_enabled;
                                if s.perms.control {
                                    let txt = if ctl { l.t("Kontrol: AÇIK — kilitle") } else { l.t("Kontrol: KİLİTLİ — aç") };
                                    if ui.button(txt).clicked() {
                                        host.set_control(s.id, !ctl);
                                    }
                                } else {
                                    ui.label(RichText::new(l.t("Yalnızca izleme")).color(Color32::WHITE));
                                }
                                if ui.button(l.t("Bağlantıyı kes")).clicked() {
                                    host.kill(s.id);
                                }
                            });
                        }
                        if ui.add(egui::Button::new(RichText::new(l.t("PANİK: tüm bağlantıları anında kes")).strong()).fill(Color32::from_rgb(200, 30, 30))).clicked() {
                            host.kill_all();
                        }
                    });
                });
            }
        }

        egui::Panel::left("me").default_size(340.0).resizable(false).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.this_computer_card(ui);
                self.incoming_card(ui);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.connect_card(ui);
                self.discovery_card(ui);
                self.recent_card(ui);
                if self.show_log {
                    self.log_card(ui);
                }
            });
        });
    }

    fn this_computer_card(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let cfg = self.cfg.get();
        card(ui, |ui| {
            ui.label(RichText::new(l.t("BU BİLGİSAYAR")).small().weak());
            ui.heading(&cfg.device_name);
            ui.add_space(4.0);
            egui::Grid::new("me_grid").num_columns(2).show(ui, |ui| {
                ui.label(l.t("Cihaz ID"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format_id(&cfg.device_id)).monospace().size(20.0).strong());
                    if ui.small_button(l.t("Kopyala")).clicked() {
                        ui.ctx().copy_text(cfg.device_id.clone());
                    }
                });
                ui.end_row();
                ui.label(l.t("Yerel IP"));
                ui.vertical(|ui| {
                    if self.local_ips.is_empty() {
                        ui.label(RichText::new(l.t("Ağ bağlantısı yok")).color(Color32::from_rgb(220, 160, 40)));
                    }
                    for ip in &self.local_ips {
                        ui.horizontal(|ui| {
                            ui.monospace(ip);
                            if ui.small_button(l.t("Kopyala")).clicked() {
                                ui.ctx().copy_text(ip.clone());
                            }
                        });
                    }
                });
                ui.end_row();
                ui.label(l.t("Durum"));
                match (&self.host_err, &self.host) {
                    (Some(e), _) => ui.colored_label(Color32::from_rgb(230, 80, 80), e),
                    (None, Some(_)) => ui.colored_label(Color32::from_rgb(60, 190, 110), format!("{} :{}", l.t("Bağlantı bekliyor"), cfg.listen_port)),
                    _ => ui.colored_label(Color32::GRAY, l.t("Gelen bağlantılar kapalı")),
                };
                ui.end_row();
            });
            ui.separator();
            ui.label(l.t("Bu bilgisayara bağlanmak için karşı taraf yukarıdaki IP'yi (veya ID'yi) ve parolayı kullanır."));
            if let Some(pw) = self.initial_password.clone() {
                ui.add_space(4.0);
                egui::Frame::new().fill(Color32::from_rgb(60, 50, 10)).corner_radius(6).inner_margin(8).show(ui, |ui| {
                    ui.label(l.t("İlk kurulum parolanız (yalnızca burada gösterilir):"));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&pw).monospace().size(18.0).strong());
                        if ui.small_button(l.t("Kopyala")).clicked() {
                            ui.ctx().copy_text(pw.clone());
                        }
                    });
                    if ui.small_button(l.t("Anladım, gizle")).clicked() {
                        self.initial_password = None;
                        *self.cfg.initial_password.lock().unwrap() = None;
                    }
                });
            } else {
                ui.label(RichText::new(l.t("Parola Ayarlar'dan değiştirilebilir.")).weak());
            }
            ui.label(RichText::new(l.t("TLS 1.3 şifreli • veriler yerel ağdan çıkmaz")).small().weak());
        });
    }

    fn incoming_card(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        card(ui, |ui| {
            ui.label(RichText::new(l.t("GELEN BAĞLANTI TALEPLERİ")).small().weak());
            let pend = self.pending.lock().unwrap();
            if pend.is_empty() {
                ui.label(RichText::new(l.t("Bekleyen istek yok")).weak());
            }
            for p in pend.iter() {
                ui.label(format!("{} — {}", p.req.client_name, p.req.peer.ip()));
            }
            drop(pend);
            ui.separator();
            ui.label(RichText::new(l.t("Son olaylar")).small().weak());
            for line in self.log.iter().rev().take(6) {
                ui.label(RichText::new(line).small());
            }
        });
    }

    fn connect_card(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        card(ui, |ui| {
            ui.label(RichText::new(l.t("UZAK BİLGİSAYARA BAĞLAN")).small().weak());
            let busy = self.connecting.is_some();
            let mut go = false;
            ui.horizontal(|ui| {
                let r = ui.add_sized([280.0, 30.0], egui::TextEdit::singleline(&mut self.connect_input).hint_text(l.t("IP adresi (192.168.1.20) veya cihaz ID'si")));
                let r2 = ui.add_sized([180.0, 30.0], egui::TextEdit::singleline(&mut self.connect_pw).password(true).hint_text(l.t("Erişim parolası")));
                let enter = (r.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.add_enabled(!busy, egui::Button::new(RichText::new(l.t("Bağlan")).strong()).fill(Color32::from_rgb(59, 130, 246))).clicked() || (enter && !busy) {
                    go = true;
                }
            });
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(l.t("Bağlanılıyor… karşı tarafın onayı bekleniyor olabilir"));
                });
            }
            if let Some((is_err, m)) = &self.status {
                let c = if *is_err { Color32::from_rgb(235, 90, 90) } else { Color32::from_rgb(90, 200, 130) };
                ui.colored_label(c, m);
            }
            if go {
                self.start_connect_from_form();
            }
        });
        ui.add_space(8.0);
    }

    fn discovery_card(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let peers = self.discovery.as_ref().map(|d| d.list()).unwrap_or_default();
        card(ui, |ui| {
            ui.label(RichText::new(l.t("YEREL AĞDAKİ CİHAZLAR")).small().weak());
            if peers.is_empty() {
                ui.label(RichText::new(l.t("Henüz cihaz bulunamadı. Diğer bilgisayarda RemoteControl açık ve aynı ağda olmalı; bulunamazsa IP girin.")).weak());
            }
            for p in peers {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).strong());
                    ui.label(RichText::new(format!("ID {}  •  {}", format_id(&p.id), p.addr.ip())).weak());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(l.t("Seç")).clicked() {
                            self.connect_input = if p.addr.port() == DEFAULT_PORT { p.addr.ip().to_string() } else { p.addr.to_string() };
                        }
                    });
                });
            }
        });
        ui.add_space(8.0);
    }

    fn recent_card(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let recent = self.cfg.get().recent;
        card(ui, |ui| {
            ui.label(RichText::new(l.t("SON BAĞLANTILAR VE FAVORİLER")).small().weak());
            if recent.is_empty() {
                ui.label(RichText::new(l.t("Henüz bağlantı yok")).weak());
            }
            let mut toggle = None;
            let mut remove = None;
            let mut rename_commit = None;
            for (i, r) in recent.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.selectable_label(r.favorite, l.t("Favori")).clicked() {
                        toggle = Some(i);
                    }
                    let shown = if r.alias.is_empty() { r.name.clone() } else { r.alias.clone() };
                    if let Some((_, buf)) = self.rename.as_mut().filter(|(ri, _)| *ri == i) {
                        let resp = ui.add(egui::TextEdit::singleline(buf).desired_width(160.0));
                        if ui.small_button(l.t("Tamam")).clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            rename_commit = Some((i, buf.clone()));
                        }
                    } else {
                        ui.label(RichText::new(shown).strong());
                        if ui.small_button(l.t("Adı değiştir")).clicked() {
                            self.rename = Some((i, r.alias.clone()));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(l.t("Sil")).on_hover_text(l.t("Listeden sil")).clicked() {
                            remove = Some(i);
                        }
                        if ui.button(l.t("Bağlan")).clicked() {
                            self.connect_input = if r.addr.ends_with(&format!(":{DEFAULT_PORT}")) {
                                r.addr.rsplit_once(':').map(|x| x.0.to_string()).unwrap_or_default()
                            } else {
                                r.addr.clone()
                            };
                        }
                    });
                });
                ui.label(RichText::new(format!("{}  •  {}  •  {} {}  •  {} {}", r.addr, fmt_time(r.last_connected), l.t("son süre"), fmt_secs(r.last_duration_secs), l.t("toplam"), fmt_secs(r.total_secs))).small().weak());
                ui.separator();
            }
            if let Some((i, name)) = rename_commit {
                self.cfg.update(|c| {
                    if let Some(r) = c.recent.get_mut(i) {
                        r.alias = name.trim().to_string();
                    }
                });
                self.rename = None;
            }
            if let Some(i) = toggle {
                self.cfg.update(|c| {
                    if let Some(r) = c.recent.get_mut(i) {
                        r.favorite = !r.favorite;
                    }
                    c.recent.sort_by(|a, b| b.favorite.cmp(&a.favorite).then(b.last_connected.cmp(&a.last_connected)));
                });
            }
            if let Some(i) = remove {
                self.cfg.update(|c| {
                    if i < c.recent.len() {
                        c.recent.remove(i);
                    }
                });
            }
        });
        ui.add_space(8.0);
    }

    fn log_card(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        card(ui, |ui| {
            ui.label(RichText::new(l.t("BAĞLANTI KAYDI (son 200 satır)")).small().weak());
            let text = std::fs::read_to_string(self.cfg.dir.join("connections.log")).unwrap_or_default();
            let lines: Vec<&str> = text.lines().rev().take(200).collect();
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for ln in lines {
                    ui.label(RichText::new(ln).monospace().small());
                }
            });
            ui.label(RichText::new(format!("{}: {}", l.t("Dosya"), self.cfg.dir.join("connections.log").display())).small().weak());
        });
    }

    // ------------------------------------------------------------------ bağlanma

    pub fn resolve_target(&self, input: &str) -> Result<SocketAddr, String> {
        let s = input.trim();
        if s.is_empty() {
            return Err(self.tr("IP adresi veya cihaz ID'si girin").into());
        }
        let digits: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        if digits.len() == 9 && digits.chars().all(|c| c.is_ascii_digit()) {
            let found = self.discovery.as_ref().and_then(|d| d.list().into_iter().find(|p| p.id == digits));
            return found.map(|p| p.addr).ok_or_else(|| self.tr("Bu ID yerel ağda bulunamadı. Karşı bilgisayarın IP adresini girin.").to_string());
        }
        if let Ok(a) = s.parse::<SocketAddr>() {
            return Ok(a);
        }
        if let Ok(ip) = s.parse::<std::net::IpAddr>() {
            return Ok(SocketAddr::new(ip, DEFAULT_PORT));
        }
        Err(self.tr("Geçersiz adres. Örnek: 192.168.1.20 veya 192.168.1.20:21118").into())
    }

    pub fn make_params(&self, addr: SocketAddr, pw: String, accept_new: bool) -> ViewerParams {
        let c = self.cfg.get();
        let pinned = c.pinned.iter().find(|(ip, _)| *ip == addr.ip().to_string()).and_then(|(_, h)| hex::decode(h).ok()).and_then(|v| <[u8; 32]>::try_from(v).ok());
        ViewerParams {
            addr,
            password: pw,
            my_name: c.device_name,
            my_id: c.device_id,
            clipboard: system_clipboard_factory(),
            clipboard_enabled: true,
            pinned_fp: pinned,
            accept_new_cert: accept_new,
        }
    }

    fn start_connect_from_form(&mut self) {
        self.status = None;
        match self.resolve_target(&self.connect_input) {
            Ok(addr) => {
                if self.connect_pw.is_empty() {
                    self.status = Some((true, self.tr("Erişim parolasını girin").into()));
                    return;
                }
                let p = self.make_params(addr, self.connect_pw.clone(), false);
                self.start_connect(p);
            }
            Err(e) => self.status = Some((true, e)),
        }
    }

    pub fn start_connect(&mut self, p: ViewerParams) {
        let mb: Mailbox<Result<viewer::ViewerSession, ConnectError>> = Arc::new(Mutex::new(None));
        let mb2 = mb.clone();
        let ctx = self.ctx_for_tasks();
        self.connecting = Some((p.addr.to_string(), mb));
        let p2 = p.clone();
        self.rt.spawn(async move {
            let r = viewer::connect(p2).await;
            *mb2.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
        self.last_params = Some(p);
    }

    pub fn poll_connect(&mut self, _ctx: &egui::Context) {
        let Some((addr, mb)) = &self.connecting else { return };
        let res = mb.lock().unwrap().take();
        let Some(res) = res else { return };
        let addr = addr.clone();
        self.connecting = None;
        match res {
            Ok(sess) => {
                let ip = sess.addr.ip().to_string();
                let fp = hex::encode(sess.peer_fp);
                self.cfg.update(|c| {
                    c.pinned.retain(|(i, _)| *i != ip);
                    c.pinned.push((ip, fp));
                });
                let params = self.last_params.clone().expect("parametreler");
                self.connect_pw.clear();
                self.status = None;
                self.view = Some(crate::remote::Viewer::new(sess, params, addr));
            }
            Err(ConnectError::CertChanged { got, .. }) => {
                if let Some(p) = self.last_params.clone() {
                    self.cert_prompt = Some((p, got));
                }
            }
            Err(e) => self.status = Some((true, e.to_string())),
        }
    }

    pub fn cert_prompt_ui(&mut self, ctx: &egui::Context) {
        let Some((p, got)) = self.cert_prompt.clone() else { return };
        let l = self.lang;
        egui::Window::new(l.t("Güvenlik uyarısı: sertifika değişti")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(l.t("Bu IP adresindeki cihazın güvenlik sertifikası daha önce kaydedilenden farklı."));
            ui.label(l.t("Cihaz yeniden kurulduysa ya da farklı bir bilgisayar aynı IP'yi aldıysa bu normaldir. Emin değilseniz bağlanmayın."));
            ui.monospace(format!("{}: {}", l.t("Yeni parmak izi"), hex::encode(got)));
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(l.t("Yeni sertifikayı kabul et ve bağlan")).fill(Color32::from_rgb(180, 110, 20))).clicked() {
                    let mut p2 = p.clone();
                    p2.accept_new_cert = true;
                    self.cert_prompt = None;
                    self.start_connect(p2);
                }
                if ui.button(l.t("Vazgeç")).clicked() {
                    self.cert_prompt = None;
                }
            });
        });
    }

    // ------------------------------------------------------------------ ayarlar

    pub fn open_settings(&mut self) {
        let c = self.cfg.get();
        self.settings = Some(SettingsState {
            name: c.device_name.clone(),
            dark: c.dark_theme,
            require_approval: c.require_approval,
            perm_control: c.perm_control,
            perm_clipboard: c.perm_clipboard,
            perm_files: c.perm_files,
            allow_ips: c.allow_ips.join("\n"),
            block_ips: c.block_ips.join("\n"),
            shared: c.shared_folder.clone(),
            inbox: c.inbox_folder.clone(),
            port: c.listen_port.to_string(),
            max_fps: c.max_fps,
            new_pw: String::new(),
            new_pw2: String::new(),
            autostart: c.auto_start,
            host_enabled: c.host_enabled,
            trusted: c.trusted_devices.clone(),
            msg: None,
        });
    }

    pub fn settings_ui(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.settings.take() else { return };
        let l = self.lang;
        let mut open = true;
        let mut save = false;
        let mut close = false;
        egui::Window::new(l.t("Ayarlar")).open(&mut open).default_width(540.0).default_height(620.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(600.0).show(ui, |ui| {
                ui.heading(l.t("Genel"));
                ui.horizontal(|ui| {
                    ui.label(l.t("Bilgisayar adı"));
                    ui.text_edit_singleline(&mut s.name);
                });
                ui.horizontal(|ui| {
                    ui.label(l.t("Dil"));
                    egui::ComboBox::from_id_salt("lang").selected_text("Türkçe").show_ui(ui, |ui| {
                        let _ = ui.selectable_label(true, "Türkçe");
                        ui.add_enabled(false, egui::Button::new("English (yakında / coming soon)"));
                    });
                });
                ui.checkbox(&mut s.dark, l.t("Koyu tema"));
                ui.checkbox(&mut s.autostart, l.t("Windows açılışında otomatik başlat (kullanıcı onayıyla)"));
                ui.separator();
                ui.heading(l.t("Gelen bağlantılar"));
                ui.checkbox(&mut s.host_enabled, l.t("Bu bilgisayara bağlanılmasına izin ver (yeniden başlatınca geçerli)"));
                ui.checkbox(&mut s.require_approval, l.t("Her bağlantı için ekranda onay iste (önerilir)"));
                ui.label(l.t("Varsayılan izinler:"));
                ui.checkbox(&mut s.perm_control, l.t("Fare/klavye kontrolü"));
                ui.checkbox(&mut s.perm_clipboard, l.t("Pano paylaşımı"));
                ui.checkbox(&mut s.perm_files, l.t("Dosya aktarımı"));
                ui.horizontal(|ui| {
                    ui.label(l.t("Dinleme portu (TCP)"));
                    ui.add(egui::TextEdit::singleline(&mut s.port).desired_width(70.0));
                    ui.label(l.t("En yüksek FPS"));
                    ui.add(egui::Slider::new(&mut s.max_fps, 10..=60));
                });
                ui.separator();
                ui.heading(l.t("Erişim parolası"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.new_pw).password(true).hint_text(l.t("Yeni parola (en az 6 karakter)")));
                    ui.add(egui::TextEdit::singleline(&mut s.new_pw2).password(true).hint_text(l.t("Tekrar")));
                });
                ui.separator();
                ui.heading(l.t("IP erişim izinleri"));
                ui.label(RichText::new(l.t("Satır başına bir kural: 192.168.1.20 • 192.168.1.0/24 • 192.168.1. İzin listesi boşsa tüm yerel ağa izin verilir; engel listesi her zaman önceliklidir.")).small().weak());
                ui.columns(2, |c| {
                    c[0].label(l.t("İzin verilenler"));
                    c[0].add(egui::TextEdit::multiline(&mut s.allow_ips).desired_rows(3));
                    c[1].label(l.t("Engellenenler"));
                    c[1].add(egui::TextEdit::multiline(&mut s.block_ips).desired_rows(3));
                });
                ui.separator();
                ui.heading(l.t("Dosya paylaşımı"));
                folder_row(ui, l.t("Paylaşılan klasör (karşı taraf bu klasörden indirebilir)"), &mut s.shared, l.t("Seç"));
                folder_row(ui, l.t("Gelen dosyalar klasörü (karşı tarafın gönderdikleri)"), &mut s.inbox, l.t("Seç"));
                ui.separator();
                ui.heading(l.t("Önceden yetkilendirilmiş cihazlar"));
                if s.trusted.is_empty() {
                    ui.label(RichText::new(l.t("Yok. Onay penceresindeki \"Kabul et ve bu cihaza güven\" ile eklenir.")).weak());
                }
                let mut rm = None;
                for (i, d) in s.trusted.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} ({})", d.name, format_id(&d.id)));
                        if ui.small_button(l.t("Kaldır")).clicked() {
                            rm = Some(i);
                        }
                    });
                }
                if let Some(i) = rm {
                    s.trusted.remove(i);
                }
                if let Some((err, m)) = &s.msg {
                    ui.colored_label(if *err { Color32::from_rgb(235, 90, 90) } else { Color32::from_rgb(90, 200, 130) }, m);
                }
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(l.t("Kaydet")).fill(Color32::from_rgb(59, 130, 246))).clicked() {
                        save = true;
                    }
                    if ui.button(l.t("Kapat")).clicked() {
                        close = true;
                    }
                });
            });
        });
        if save {
            match self.apply_settings(&s) {
                Ok(()) => {
                    s.msg = Some((false, l.t("Kaydedildi").into()));
                    s.new_pw.clear();
                    s.new_pw2.clear();
                }
                Err(e) => s.msg = Some((true, e)),
            }
        }
        if open && !close {
            self.settings = Some(s);
        }
    }

    fn apply_settings(&mut self, s: &SettingsState) -> Result<(), String> {
        let port: u16 = s.port.trim().parse().map_err(|_| "Geçersiz port".to_string())?;
        if port < 1024 {
            return Err("Port 1024 veya daha büyük olmalı".into());
        }
        if !s.new_pw.is_empty() || !s.new_pw2.is_empty() {
            if s.new_pw != s.new_pw2 {
                return Err("Parolalar uyuşmuyor".into());
            }
            if s.new_pw.chars().count() < 6 {
                return Err("Parola en az 6 karakter olmalı".into());
            }
        }
        let lines = |t: &str| t.lines().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
        let name = s.name.trim().to_string();
        if name.is_empty() {
            return Err("Bilgisayar adı boş olamaz".into());
        }
        // Kendi kendini kilitlememek için: engel listesinde kendi IP'lerimiz olamaz (yerel test hariç değil, uyar).
        self.cfg.update(|c| {
            c.device_name = name;
            c.dark_theme = s.dark;
            c.require_approval = s.require_approval;
            c.perm_control = s.perm_control;
            c.perm_clipboard = s.perm_clipboard;
            c.perm_files = s.perm_files;
            c.allow_ips = lines(&s.allow_ips);
            c.block_ips = lines(&s.block_ips);
            c.shared_folder = s.shared.trim().to_string();
            c.inbox_folder = s.inbox.trim().to_string();
            c.listen_port = port;
            c.max_fps = s.max_fps;
            c.host_enabled = s.host_enabled;
            c.trusted_devices = s.trusted.clone();
            if !s.new_pw.is_empty() {
                c.set_password(&s.new_pw);
            }
        });
        if !s.new_pw.is_empty() {
            self.initial_password = None;
            *self.cfg.initial_password.lock().unwrap() = None;
        }
        if s.autostart != self.cfg.get().auto_start {
            win::set_autostart(s.autostart)?;
            self.cfg.update(|c| c.auto_start = s.autostart);
        }
        Ok(())
    }
}

fn folder_row(ui: &mut egui::Ui, label: &str, value: &mut String, btn: &str) {
    ui.label(label);
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(value).desired_width(340.0));
        if ui.button(btn).clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                *value = p.to_string_lossy().to_string();
            }
        }
    });
}
