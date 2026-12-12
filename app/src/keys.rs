//! egui tuşlarını Windows sanal tuş kodlarına çevirir.
use eframe::egui::Key;

/// (vk, yazdırılabilir_mi). Yazdırılabilir tuşların karakteri `Text` olayıyla gider;
/// yalnızca Ctrl/Alt ile kısayol olarak kullanıldığında tuş kodu gönderilir.
pub fn vk(key: Key) -> Option<(u16, bool)> {
    use Key::*;
    Some(match key {
        A => (0x41, true),
        B => (0x42, true),
        C => (0x43, true),
        D => (0x44, true),
        E => (0x45, true),
        F => (0x46, true),
        G => (0x47, true),
        H => (0x48, true),
        I => (0x49, true),
        J => (0x4A, true),
        K => (0x4B, true),
        L => (0x4C, true),
        M => (0x4D, true),
        N => (0x4E, true),
        O => (0x4F, true),
        P => (0x50, true),
        Q => (0x51, true),
        R => (0x52, true),
        S => (0x53, true),
        T => (0x54, true),
        U => (0x55, true),
        V => (0x56, true),
        W => (0x57, true),
        X => (0x58, true),
        Y => (0x59, true),
        Z => (0x5A, true),
        Num0 => (0x30, true),
        Num1 => (0x31, true),
        Num2 => (0x32, true),
        Num3 => (0x33, true),
        Num4 => (0x34, true),
        Num5 => (0x35, true),
        Num6 => (0x36, true),
        Num7 => (0x37, true),
        Num8 => (0x38, true),
        Num9 => (0x39, true),
        Space => (0x20, true),
        Minus => (0xBD, true),
        Equals => (0xBB, true),
        Comma => (0xBC, true),
        Period => (0xBE, true),
        Semicolon => (0xBA, true),
        Slash => (0xBF, true),
        Backtick => (0xC0, true),
        OpenBracket => (0xDB, true),
        CloseBracket => (0xDD, true),
        Backslash => (0xDC, true),
        Quote => (0xDE, true),
        Enter => (0x0D, false),
        Escape => (0x1B, false),
        Tab => (0x09, false),
        Backspace => (0x08, false),
        Delete => (0x2E, false),
        Insert => (0x2D, false),
        Home => (0x24, false),
        End => (0x23, false),
        PageUp => (0x21, false),
        PageDown => (0x22, false),
        ArrowLeft => (0x25, false),
        ArrowUp => (0x26, false),
        ArrowRight => (0x27, false),
        ArrowDown => (0x28, false),
        F1 => (0x70, false),
        F2 => (0x71, false),
        F3 => (0x72, false),
        F4 => (0x73, false),
        F5 => (0x74, false),
        F6 => (0x75, false),
        F7 => (0x76, false),
        F8 => (0x77, false),
        F9 => (0x78, false),
        F10 => (0x79, false),
        F11 => (0x7A, false),
        F12 => (0x7B, false),
        _ => return None,
    })
}

pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_TAB: u16 = 0x09;
pub const VK_F4: u16 = 0x73;
pub const VK_SNAPSHOT: u16 = 0x2C;
