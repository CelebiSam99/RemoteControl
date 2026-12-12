//! Pano senkronizasyonu (yalnızca metin). Pano erişimi kendi iş parçacığında yapılır.
use crate::platform::ClipboardFactory;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

pub const MAX_CLIP: usize = 1024 * 1024;

pub struct ClipSync {
    to_local: Sender<String>,
    stop: Arc<AtomicBool>,
}

impl ClipSync {
    /// `enabled` kapalıyken hiçbir şey okunmaz/yazılmaz. Yerel pano değişince `on_change` çağrılır.
    pub fn spawn(factory: ClipboardFactory, enabled: Arc<AtomicBool>, on_change: impl Fn(String) + Send + 'static) -> ClipSync {
        let (tx, rx) = channel::<String>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        std::thread::Builder::new()
            .name("pano".into())
            .spawn(move || {
                let mut cb = factory();
                let h = |s: &str| {
                    let mut d = DefaultHasher::new();
                    s.hash(&mut d);
                    d.finish()
                };
                // Başlangıçtaki pano içeriği gönderilmez.
                let mut last: Option<u64> = cb.get().map(|t| h(&t));
                while !stop2.load(Ordering::Relaxed) {
                    match rx.recv_timeout(Duration::from_millis(300)) {
                        Ok(text) => {
                            if enabled.load(Ordering::Relaxed) && text.len() <= MAX_CLIP {
                                last = Some(h(&text));
                                cb.set(&text);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if !enabled.load(Ordering::Relaxed) {
                                last = cb.get().map(|t| h(&t)); // kapalıyken biriken içerik açılınca gönderilmesin
                                continue;
                            }
                            if let Some(t) = cb.get() {
                                let hv = h(&t);
                                if Some(hv) != last {
                                    last = Some(hv);
                                    if !t.is_empty() && t.len() <= MAX_CLIP {
                                        on_change(t);
                                    }
                                }
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .expect("pano iş parçacığı");
        ClipSync { to_local: tx, stop }
    }

    pub fn set_local(&self, text: String) {
        let _ = self.to_local.send(text);
    }
}

impl Drop for ClipSync {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
