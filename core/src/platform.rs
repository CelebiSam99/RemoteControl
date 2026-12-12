//! Platform soyutlamaları. Windows uygulamaları `platform_win.rs` içindedir;
//! çekirdek mantık bu arayüzler üzerinden çalışır ve Linux'ta sahte uygulamalarla test edilir.
use crate::proto::{InputEvent, MonitorInfo};
use anyhow::Result;
use std::sync::Arc;

pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    /// BGRA, satır dolgusuz (width*4 bayt/satır)
    pub bgra: Vec<u8>,
}

/// Ekran kaynağı. Yakalama iş parçacığında oluşturulur ve orada kalır (Send gerekmez).
pub trait ScreenSource {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>>;
    fn select(&mut self, index: u32) -> Result<()>;
    /// Yeni kare yoksa Ok(None) (ekran değişmedi / zaman aşımı).
    fn grab(&mut self) -> Result<Option<RawFrame>>;
}

pub trait InputInjector: Send {
    fn inject(&mut self, monitor: &MonitorInfo, ev: &InputEvent) -> Result<()>;
    /// Oturum bitince basılı kalan tuş/düğmeleri bırak.
    fn release_all(&mut self);
}

/// Pano. Kendi iş parçacığında oluşturulur.
pub trait ClipboardIf {
    fn get(&mut self) -> Option<String>;
    fn set(&mut self, text: &str);
}

pub type ScreenFactory = Arc<dyn Fn() -> Result<Box<dyn ScreenSource>> + Send + Sync>;
pub type InputFactory = Arc<dyn Fn() -> Result<Box<dyn InputInjector>> + Send + Sync>;
pub type ClipboardFactory = Arc<dyn Fn() -> Box<dyn ClipboardIf> + Send + Sync>;

#[derive(Clone)]
pub struct Platform {
    pub screen: ScreenFactory,
    pub input: InputFactory,
    pub clipboard: ClipboardFactory,
}

/// Gerçek panoyu (arboard) kullanır.
pub struct SystemClipboard(Option<arboard::Clipboard>);

impl SystemClipboard {
    pub fn new() -> Self {
        SystemClipboard(arboard::Clipboard::new().ok())
    }
}

impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardIf for SystemClipboard {
    fn get(&mut self) -> Option<String> {
        self.0.as_mut()?.get_text().ok()
    }
    fn set(&mut self, text: &str) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.set_text(text.to_string());
        }
    }
}

pub fn system_clipboard_factory() -> ClipboardFactory {
    Arc::new(|| Box::new(SystemClipboard::new()))
}

/// Bu işletim sisteminde ekran yakalama yoksa (Windows dışı) açık hata verir; sahte görüntü üretmez.
pub fn unsupported_screen() -> ScreenFactory {
    Arc::new(|| Err(anyhow::anyhow!("Bu platformda ekran yakalama desteklenmiyor (yalnızca Windows 10/11).")))
}

pub fn unsupported_input() -> InputFactory {
    Arc::new(|| Err(anyhow::anyhow!("Bu platformda giriş denetimi desteklenmiyor (yalnızca Windows 10/11).")))
}

/// Bu işletim sistemi için gerçek platform uygulamaları.
#[cfg(windows)]
pub fn native() -> Platform {
    crate::platform_win::platform()
}

#[cfg(not(windows))]
pub fn native() -> Platform {
    Platform { screen: unsupported_screen(), input: unsupported_input(), clipboard: system_clipboard_factory() }
}
