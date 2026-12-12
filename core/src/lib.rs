//! RemoteControl çekirdeği: LAN uzaktan masaüstü (internet/sunucu gerektirmez).
pub mod config;
pub mod discovery;
pub mod net;
pub mod proto;
pub mod security;
pub mod tls;
pub mod codec;
pub mod platform;
pub mod transfer;
pub mod clip;
pub mod host;
pub mod viewer;
#[cfg(windows)]
pub mod platform_win;
