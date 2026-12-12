//! Ağ protokolü: tüm mesaj türleri. Tel formatı: u32 uzunluk + bincode.
use serde::{Deserialize, Serialize};

pub const PROTO_VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 21118; // TCP (TLS 1.3)
pub const DISCOVERY_PORT: u16 = 21119; // UDP (yerel ağ keşfi)
pub const MAX_MSG: usize = 32 * 1024 * 1024;

/// Bir bağlantının amacı. Ana kanal ekran/giriş; dosya kanalı ayrı bağlantıdır
/// (dosya aktarımı görüntüyü yavaşlatmasın diye).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    Main,
    File { token: [u8; 16] },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ClientHello {
    pub version: u32,
    pub channel: Channel,
    pub client_name: String,
    pub client_id: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum HostHello {
    /// Parola doğrulaması için meydan okuma.
    Challenge { nonce: [u8; 32], salt: Vec<u8>, iters: u32, host_name: String, host_id: String },
    /// Dosya kanalı: doğrudan kabul.
    FileOk,
    /// Reddedildi (engelli IP, çok fazla deneme, sürüm uyuşmazlığı...).
    Refused(String),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AuthResponse {
    pub hmac: [u8; 32],
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Permissions {
    pub control: bool,
    pub clipboard: bool,
    pub files: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AuthResult {
    pub ok: bool,
    pub reason: String,
    pub token: [u8; 16],
    pub perms: Permissions,
    pub host_name: String,
    pub monitors: Vec<MonitorInfo>,
    pub shared_folder: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub primary: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FrameRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub jpeg: Vec<u8>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FrameUpdate {
    pub seq: u64,
    pub monitor: u32,
    pub width: u32,
    pub height: u32,
    pub rects: Vec<FrameRect>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityMode {
    Auto { max_fps: u8 },
    Manual { quality: u8, fps: u8 },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum InputEvent {
    /// Seçili monitör üzerinde normalize konum (0..=65535).
    MouseMove { x: u16, y: u16 },
    /// 0 sol, 1 sağ, 2 orta, 3 X1, 4 X2
    MouseButton { button: u8, down: bool },
    /// 120 = bir çentik
    Wheel { dx: i32, dy: i32 },
    /// Windows sanal tuş kodu (fiziksel/özel tuşlar ve kısayollar için)
    Key { vk: u16, down: bool },
    /// Karakter girişi (Türkçe Q/F ve diğer düzenlerden bağımsız, Unicode)
    Text(String),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Msg {
    Frame(FrameUpdate),
    FrameAck(u64),
    RequestKeyframe,
    SelectMonitor(u32),
    SetQuality(QualityMode),
    Input(InputEvent),
    /// Ana bilgisayar uzak kontrolü açtı/kapattı
    ControlState(bool),
    Clipboard(String),
    Ping(u64),
    Pong(u64),
    Bye(String),
}

// ---------------- Dosya kanalı ----------------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum EntryReply {
    Accept { resume_from: u64 },
    Skip,
    Reject(String),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum FileMsg {
    // --- istek (görüntüleyici -> ana bilgisayar), bağlantı başına bir istek ---
    /// Görüntüleyiciden ana bilgisayara dosya/klasör gönder (hedef: ana bilgisayarın "gelen" klasörü)
    StartUpload,
    /// Ana bilgisayarın paylaşılan klasöründen indir
    StartDownload { path: String },
    /// Paylaşılan klasörü listele
    ListDir { path: String },
    DirListing { path: String, entries: Vec<DirEntry>, error: Option<String> },
    // --- akış (gönderen -> alıcı) ---
    Plan { total: u64 },
    Entry { rel: String, size: u64, is_dir: bool },
    EntryReply(EntryReply),
    Data(Vec<u8>),
    EntryEnd { sha256: [u8; 32] },
    EntryResult { ok: bool, msg: String },
    Done,
    Cancel,
    Error(String),
}
