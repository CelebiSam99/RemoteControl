//! Windows uygulamaları: DXGI Desktop Duplication ile ekran yakalama, SendInput ile giriş.
//! Yalnızca Windows'ta derlenir (bkz. lib.rs).
use crate::platform::*;
use crate::proto::{InputEvent, MonitorInfo};
use anyhow::{anyhow, Result};
use dxgi_capture_rs::{CaptureError, DXGIManager};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_OUTPUT_DESC};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SetProcessDPIAware, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Süreç başında bir kez çağrılır: fare koordinatlarının fiziksel piksel olması için DPI farkındalığı.
pub fn init_process() {
    unsafe {
        SetProcessDPIAware();
    }
}

/// DXGI'nin ilk monitörlü bağdaştırıcısındaki masaüstüne bağlı çıkışlar
/// (dxgi-capture-rs ile aynı sıralama: bağdaştırıcı içindeki, masaüstüne bağlı çıkış sırası).
pub fn list_monitors() -> Result<Vec<MonitorInfo>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(|e| anyhow!("DXGI başlatılamadı: {e}"))?;
    let mut a = 0u32;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(a) } {
            Ok(x) => x,
            Err(_) => break,
        };
        a += 1;
        let mut out: Vec<MonitorInfo> = Vec::new();
        let mut o = 0u32;
        loop {
            let output = match unsafe { adapter.EnumOutputs(o) } {
                Ok(x) => x,
                Err(_) => break,
            };
            o += 1;
            let desc: DXGI_OUTPUT_DESC = unsafe { output.GetDesc() }.map_err(|e| anyhow!("monitör bilgisi alınamadı: {e}"))?;
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let r = desc.DesktopCoordinates;
            let len = desc.DeviceName.iter().position(|&c| c == 0).unwrap_or(desc.DeviceName.len());
            out.push(MonitorInfo {
                index: out.len() as u32,
                name: String::from_utf16_lossy(&desc.DeviceName[..len]),
                x: r.left,
                y: r.top,
                w: (r.right - r.left).max(0) as u32,
                h: (r.bottom - r.top).max(0) as u32,
                primary: r.left == 0 && r.top == 0,
            });
        }
        if !out.is_empty() {
            return Ok(out);
        }
    }
    Err(anyhow!("Etkin monitör bulunamadı"))
}

pub struct DxgiSource {
    mgr: DXGIManager,
    mons: Vec<MonitorInfo>,
}

impl DxgiSource {
    pub fn new() -> Result<Self> {
        let mons = list_monitors()?;
        let mgr = DXGIManager::new(40).map_err(|e| anyhow!("Ekran yakalama başlatılamadı: {e}"))?;
        Ok(DxgiSource { mgr, mons })
    }
}

impl ScreenSource for DxgiSource {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>> {
        Ok(self.mons.clone())
    }

    fn select(&mut self, index: u32) -> Result<()> {
        let m = self.mons.iter().find(|m| m.index == index).ok_or_else(|| anyhow!("monitör yok"))?;
        self.mgr.set_capture_source_index(index as usize);
        let (w, h) = self.mgr.geometry();
        if w == 0 || h == 0 {
            return Err(anyhow!("monitör {} yakalanamadı", m.name));
        }
        Ok(())
    }

    fn grab(&mut self) -> Result<Option<RawFrame>> {
        match self.mgr.capture_frame_fast() {
            Ok((bgra, (w, h))) => Ok(Some(RawFrame { width: w as u32, height: h as u32, bgra })),
            Err(CaptureError::Timeout) => Ok(None),
            // Çözünürlük değişimi, UAC/kilit ekranı gibi durumlar: yönetici bir sonraki çağrıda yeniden bağlanır.
            Err(CaptureError::AccessLost) | Err(CaptureError::RefreshFailure) | Err(CaptureError::AccessDenied) => {
                std::thread::sleep(Duration::from_millis(100));
                Ok(None)
            }
            Err(e) => Err(anyhow!("yakalama hatası: {e}")),
        }
    }
}

// ------------------------------------------------------------------ giriş

#[derive(Default)]
pub struct WinInput {
    keys: HashSet<u16>,
    buttons: HashSet<u8>,
}

fn send(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let n = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if n as usize != inputs.len() {
        // Yönetici penceresi (UIPI), kilit ekranı ya da güvenli masaüstü girişi engeller.
        return Err(anyhow!("giriş uygulanamadı (hedef pencere daha yetkili olabilir veya masaüstü kilitli)"));
    }
    Ok(())
}

fn mouse(flags: u32, dx: i32, dy: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn is_extended(vk: u16) -> bool {
    matches!(
        vk,
        VK_RMENU | VK_RCONTROL | VK_INSERT | VK_DELETE | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_UP
            | VK_RIGHT | VK_DOWN | VK_NUMLOCK | VK_DIVIDE | VK_LWIN | VK_RWIN | VK_APPS | VK_SNAPSHOT
    )
}

fn key_event(vk: u16, down: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = 0u32;
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    key_input(vk, scan, flags)
}

fn button_flags(button: u8, down: bool) -> Option<(u32, u32)> {
    // (bayrak, mouseData)
    Some(match (button, down) {
        (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (0, false) => (MOUSEEVENTF_LEFTUP, 0),
        (1, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (1, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (2, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (2, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (3, true) => (MOUSEEVENTF_XDOWN, 1),
        (3, false) => (MOUSEEVENTF_XUP, 1),
        (4, true) => (MOUSEEVENTF_XDOWN, 2),
        (4, false) => (MOUSEEVENTF_XUP, 2),
        _ => return None,
    })
}

impl InputInjector for WinInput {
    fn inject(&mut self, m: &MonitorInfo, ev: &InputEvent) -> Result<()> {
        match ev {
            InputEvent::MouseMove { x, y } => {
                let (vx, vy, vw, vh) = unsafe {
                    (
                        GetSystemMetrics(SM_XVIRTUALSCREEN),
                        GetSystemMetrics(SM_YVIRTUALSCREEN),
                        GetSystemMetrics(SM_CXVIRTUALSCREEN),
                        GetSystemMetrics(SM_CYVIRTUALSCREEN),
                    )
                };
                if vw <= 1 || vh <= 1 {
                    return Err(anyhow!("sanal masaüstü boyutu alınamadı"));
                }
                // Seçili monitör üzerindeki normalize konum -> sanal masaüstü piksel -> 0..65535
                let px = m.x as f64 + (*x as f64 / 65535.0) * (m.w.saturating_sub(1)) as f64;
                let py = m.y as f64 + (*y as f64 / 65535.0) * (m.h.saturating_sub(1)) as f64;
                let ax = ((px - vx as f64) * 65535.0 / (vw - 1) as f64).round() as i32;
                let ay = ((py - vy as f64) * 65535.0 / (vh - 1) as f64).round() as i32;
                send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, ax, ay, 0)])
            }
            InputEvent::MouseButton { button, down } => {
                let Some((f, d)) = button_flags(*button, *down) else { return Ok(()) };
                if *down {
                    self.buttons.insert(*button);
                } else {
                    self.buttons.remove(button);
                }
                send(&[mouse(f, 0, 0, d)])
            }
            InputEvent::Wheel { dx, dy } => {
                let mut v = Vec::new();
                if *dy != 0 {
                    v.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, *dy as u32));
                }
                if *dx != 0 {
                    v.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, *dx as u32));
                }
                send(&v)
            }
            InputEvent::Key { vk, down } => {
                if *down {
                    self.keys.insert(*vk);
                } else {
                    self.keys.remove(vk);
                }
                send(&[key_event(*vk, *down)])
            }
            InputEvent::Text(t) => {
                // Unicode girişi: klavye düzeninden (Türkçe Q/F dahil) bağımsız doğru karakter.
                let mut v = Vec::new();
                for u in t.encode_utf16().take(512) {
                    v.push(key_input(0, u, KEYEVENTF_UNICODE));
                    v.push(key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
                send(&v)
            }
        }
    }

    fn release_all(&mut self) {
        let mut v = Vec::new();
        for vk in self.keys.drain() {
            v.push(key_event(vk, false));
        }
        for b in self.buttons.drain() {
            if let Some((f, d)) = button_flags(b, false) {
                v.push(mouse(f, 0, 0, d));
            }
        }
        let _ = send(&v);
    }
}

impl Drop for WinInput {
    fn drop(&mut self) {
        self.release_all();
    }
}

// ------------------------------------------------------------------ GDI yedeği (Windows 7)
//
// Windows 7'de DXGI Desktop Duplication yoktur. DXGI başlatılamazsa ekran GDI (BitBlt) ile yakalanır.
// Bu yol daha yavaştır (CPU kullanır) ama Windows 7'de çalışır. Fare imleci yakalanmaz.
mod gdi {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::*;

    unsafe extern "system" fn enum_cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<MonitorInfo>);
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hm, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
            let r = mi.monitorInfo.rcMonitor;
            let len = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
            v.push(MonitorInfo {
                index: 0,
                name: String::from_utf16_lossy(&mi.szDevice[..len]),
                x: r.left,
                y: r.top,
                w: (r.right - r.left).max(0) as u32,
                h: (r.bottom - r.top).max(0) as u32,
                primary: mi.monitorInfo.dwFlags & 1 != 0 /* MONITORINFOF_PRIMARY */,
            });
        }
        1
    }

    pub fn list_monitors() -> Result<Vec<MonitorInfo>> {
        let mut v: Vec<MonitorInfo> = Vec::new();
        let ok = unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(enum_cb), &mut v as *mut Vec<MonitorInfo> as LPARAM) };
        if ok == 0 || v.is_empty() {
            return Err(anyhow!("Etkin monitör bulunamadı"));
        }
        // Ana monitör ilk sırada olsun; sıra numaraları yeniden verilir.
        v.sort_by_key(|m| (!m.primary, m.x, m.y));
        for (i, m) in v.iter_mut().enumerate() {
            m.index = i as u32;
        }
        Ok(v)
    }

    pub struct GdiSource {
        mons: Vec<MonitorInfo>,
        cur: usize,
        screen_dc: HDC,
        mem_dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        bits: *mut c_void,
        w: i32,
        h: i32,
    }

    impl GdiSource {
        pub fn new() -> Result<Self> {
            let mons = list_monitors()?;
            let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
            if screen_dc.is_null() {
                return Err(anyhow!("Ekran bağlamı (DC) alınamadı"));
            }
            let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
            if mem_dc.is_null() {
                unsafe { ReleaseDC(std::ptr::null_mut(), screen_dc) };
                return Err(anyhow!("Bellek bağlamı oluşturulamadı"));
            }
            let mut s = GdiSource { mons, cur: 0, screen_dc, mem_dc, bmp: std::ptr::null_mut(), old: std::ptr::null_mut(), bits: std::ptr::null_mut(), w: 0, h: 0 };
            s.rebuild()?;
            Ok(s)
        }

        fn free_bitmap(&mut self) {
            unsafe {
                if !self.old.is_null() {
                    SelectObject(self.mem_dc, self.old);
                    self.old = std::ptr::null_mut();
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp as HGDIOBJ);
                    self.bmp = std::ptr::null_mut();
                }
            }
            self.bits = std::ptr::null_mut();
        }

        /// Seçili monitörün (güncel) boyutuna göre DIB oluşturur.
        fn rebuild(&mut self) -> Result<()> {
            self.free_bitmap();
            let m = self.mons.get(self.cur).ok_or_else(|| anyhow!("monitör yok"))?;
            let (w, h) = (m.w as i32, m.h as i32);
            if w <= 0 || h <= 0 {
                return Err(anyhow!("monitör boyutu geçersiz"));
            }
            let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h; // yukarıdan aşağı
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = unsafe { CreateDIBSection(self.screen_dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0) };
            if bmp.is_null() || bits.is_null() {
                return Err(anyhow!("Yakalama belleği oluşturulamadı"));
            }
            self.old = unsafe { SelectObject(self.mem_dc, bmp as HGDIOBJ) };
            self.bmp = bmp;
            self.bits = bits;
            self.w = w;
            self.h = h;
            Ok(())
        }
    }

    impl Drop for GdiSource {
        fn drop(&mut self) {
            self.free_bitmap();
            unsafe {
                DeleteDC(self.mem_dc);
                ReleaseDC(std::ptr::null_mut(), self.screen_dc);
            }
        }
    }

    impl ScreenSource for GdiSource {
        fn monitors(&mut self) -> Result<Vec<MonitorInfo>> {
            Ok(self.mons.clone())
        }

        fn select(&mut self, index: u32) -> Result<()> {
            let i = self.mons.iter().position(|m| m.index == index).ok_or_else(|| anyhow!("monitör yok"))?;
            self.cur = i;
            self.rebuild()
        }

        fn grab(&mut self) -> Result<Option<RawFrame>> {
            // Çözünürlük/konum değiştiyse güncelle.
            if let Ok(now) = list_monitors() {
                if let Some(n) = now.iter().find(|m| m.name == self.mons[self.cur].name).cloned() {
                    if n.w != self.mons[self.cur].w || n.h != self.mons[self.cur].h || n.x != self.mons[self.cur].x || n.y != self.mons[self.cur].y {
                        let name = n.name.clone();
                        self.mons = now;
                        self.cur = self.mons.iter().position(|m| m.name == name).unwrap_or(0);
                        self.rebuild()?;
                    }
                }
            }
            let m = &self.mons[self.cur];
            let ok = unsafe { BitBlt(self.mem_dc, 0, 0, self.w, self.h, self.screen_dc, m.x, m.y, SRCCOPY | CAPTUREBLT) };
            if ok == 0 {
                // Kilit ekranı / UAC gibi durumlarda başarısız olabilir; sonraki denemede yeniden dene.
                std::thread::sleep(Duration::from_millis(100));
                return Ok(None);
            }
            let n = (self.w as usize) * (self.h as usize) * 4;
            let mut bgra = vec![0u8; n];
            unsafe { std::ptr::copy_nonoverlapping(self.bits as *const u8, bgra.as_mut_ptr(), n) };
            for px in bgra.chunks_exact_mut(4) {
                px[3] = 255;
            }
            Ok(Some(RawFrame { width: self.w as u32, height: self.h as u32, bgra }))
        }
    }
}

pub fn platform() -> Platform {
    Platform {
        screen: Arc::new(|| match DxgiSource::new() {
            Ok(d) => Ok(Box::new(d) as Box<dyn ScreenSource>),
            // Windows 7 (DXGI Desktop Duplication yok) ve DXGI'nin başlamadığı diğer durumlar için GDI yedeği.
            Err(e) => match gdi::GdiSource::new() {
                Ok(g) => Ok(Box::new(g) as Box<dyn ScreenSource>),
                Err(e2) => Err(anyhow!("Ekran yakalama başlatılamadı (DXGI: {e}; GDI: {e2})")),
            },
        }),
        input: Arc::new(|| Ok(Box::new(WinInput::default()) as Box<dyn InputInjector>)),
        clipboard: system_clipboard_factory(),
    }
}
