//! Görüntü kodlama: ekran 64x64 karolara bölünür, yalnızca değişen karolar
//! satır dilimleri halinde JPEG olarak kodlanır (gereksiz kareler gönderilmez).
use crate::proto::{FrameRect, FrameUpdate};
use anyhow::{anyhow, Result};
use jpeg_encoder::{ColorType, Encoder};

pub const TILE: usize = 64;

pub struct FrameEncoder {
    prev: Vec<u8>,
    width: usize,
    height: usize,
    seq: u64,
}

impl Default for FrameEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameEncoder {
    pub fn new() -> Self {
        Self { prev: Vec::new(), width: 0, height: 0, seq: 0 }
    }

    pub fn needs_key(&self) -> bool {
        self.prev.is_empty()
    }

    /// Bir sonraki kare tam kare olsun.
    pub fn force_keyframe(&mut self) {
        self.prev.clear();
    }

    /// Değişiklik yoksa None. `bgra`: width*height*4 bayt.
    pub fn encode(&mut self, monitor: u32, width: u32, height: u32, bgra: &[u8], quality: u8) -> Result<Option<FrameUpdate>> {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || bgra.len() < w * h * 4 || w > 65535 || h > 65535 {
            return Err(anyhow!("geçersiz kare boyutu"));
        }
        let key = self.prev.len() != bgra.len() || self.width != w || self.height != h;
        let tx = w.div_ceil(TILE);
        let ty = h.div_ceil(TILE);

        let mut dirty = vec![false; tx * ty];
        if key {
            dirty.iter_mut().for_each(|d| *d = true);
        } else {
            for j in 0..ty {
                for i in 0..tx {
                    let x0 = i * TILE;
                    let x1 = (x0 + TILE).min(w);
                    let y0 = j * TILE;
                    let y1 = (y0 + TILE).min(h);
                    let mut changed = false;
                    for y in y0..y1 {
                        let a = (y * w + x0) * 4;
                        let b = (y * w + x1) * 4;
                        if self.prev[a..b] != bgra[a..b] {
                            changed = true;
                            break;
                        }
                    }
                    dirty[j * tx + i] = changed;
                }
            }
        }
        if !dirty.iter().any(|d| *d) {
            return Ok(None);
        }

        let mut rects = Vec::new();
        for j in 0..ty {
            let mut i = 0;
            while i < tx {
                if !dirty[j * tx + i] {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < tx && dirty[j * tx + i] {
                    i += 1;
                }
                let x0 = start * TILE;
                let x1 = (i * TILE).min(w);
                let y0 = j * TILE;
                let y1 = (y0 + TILE).min(h);
                let (rw, rh) = (x1 - x0, y1 - y0);
                let mut buf = Vec::with_capacity(rw * rh * 4);
                for y in y0..y1 {
                    let a = (y * w + x0) * 4;
                    buf.extend_from_slice(&bgra[a..a + rw * 4]);
                }
                let mut out = Vec::with_capacity(rw * rh / 4);
                Encoder::new(&mut out, quality.clamp(1, 100))
                    .encode(&buf, rw as u16, rh as u16, ColorType::Bgra)
                    .map_err(|e| anyhow!("JPEG kodlama hatası: {e}"))?;
                rects.push(FrameRect { x: x0 as u32, y: y0 as u32, w: rw as u32, h: rh as u32, jpeg: out });
            }
        }

        self.prev.clear();
        self.prev.extend_from_slice(&bgra[..w * h * 4]);
        self.width = w;
        self.height = h;
        self.seq += 1;
        Ok(Some(FrameUpdate { seq: self.seq, monitor, width, height, rects }))
    }
}

pub struct DecodedRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// RGBA
    pub rgba: Vec<u8>,
}

pub fn decode_rect(r: &FrameRect, fw: u32, fh: u32) -> Result<DecodedRect> {
    if r.w == 0 || r.h == 0 || r.x.checked_add(r.w).is_none_or(|v| v > fw) || r.y.checked_add(r.h).is_none_or(|v| v > fh) {
        return Err(anyhow!("dikdörtgen çerçeve dışında"));
    }
    let mut dec = jpeg_decoder::Decoder::new(&r.jpeg[..]);
    let px = dec.decode().map_err(|e| anyhow!("JPEG çözme hatası: {e}"))?;
    let info = dec.info().ok_or_else(|| anyhow!("JPEG bilgisi yok"))?;
    if info.width as u32 != r.w || info.height as u32 != r.h {
        return Err(anyhow!("JPEG boyutu uyuşmuyor"));
    }
    let n = (r.w * r.h) as usize;
    let mut rgba = Vec::with_capacity(n * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            if px.len() < n * 3 {
                return Err(anyhow!("eksik JPEG verisi"));
            }
            for c in px.chunks_exact(3).take(n) {
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &l in px.iter().take(n) {
                rgba.extend_from_slice(&[l, l, l, 255]);
            }
        }
        _ => return Err(anyhow!("desteklenmeyen JPEG biçimi")),
    }
    Ok(DecodedRect { x: r.x, y: r.y, w: r.w, h: r.h, rgba })
}

/// Otomatik kalite/FPS denetleyicisi: ağ gecikmesine (kare onay süresi) göre ayarlar.
pub struct RateControl {
    pub quality: u8,
    pub fps: u8,
    pub auto: bool,
    max_fps: u8,
    good_streak: u32,
}

impl RateControl {
    pub fn new(mode: crate::proto::QualityMode) -> Self {
        let mut r = RateControl { quality: 70, fps: 30, auto: true, max_fps: 30, good_streak: 0 };
        r.set_mode(mode);
        r
    }

    pub fn set_mode(&mut self, mode: crate::proto::QualityMode) {
        match mode {
            crate::proto::QualityMode::Auto { max_fps } => {
                self.auto = true;
                self.max_fps = max_fps.clamp(5, 60);
                self.fps = self.max_fps;
                self.quality = 70;
            }
            crate::proto::QualityMode::Manual { quality, fps } => {
                self.auto = false;
                self.quality = quality.clamp(10, 95);
                self.fps = fps.clamp(1, 60);
                self.max_fps = self.fps;
            }
        }
        self.good_streak = 0;
    }

    /// `latency_ms`: karenin gönderilmesinden onayına kadar geçen süre.
    pub fn on_ack(&mut self, latency_ms: u64) {
        if !self.auto {
            return;
        }
        if latency_ms > 180 {
            self.good_streak = 0;
            if self.quality > 30 {
                self.quality = self.quality.saturating_sub(12).max(30);
            } else {
                self.fps = (self.fps.saturating_sub(5)).max(8);
            }
        } else if latency_ms < 60 {
            self.good_streak += 1;
            if self.good_streak >= 20 {
                self.good_streak = 0;
                if self.fps < self.max_fps {
                    self.fps = (self.fps + 5).min(self.max_fps);
                } else if self.quality < 80 {
                    self.quality = (self.quality + 5).min(80);
                }
            }
        } else {
            self.good_streak = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::QualityMode;

    fn solid(w: usize, h: usize, b: u8, g: u8, r: u8) -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            v.extend_from_slice(&[b, g, r, 255]);
        }
        v
    }

    #[test]
    fn keyframe_then_delta_then_none() {
        let (w, h) = (200usize, 150usize);
        let mut enc = FrameEncoder::new();
        let mut f = solid(w, h, 10, 20, 200);
        let k = enc.encode(0, w as u32, h as u32, &f, 80).unwrap().unwrap();
        let covered: u32 = k.rects.iter().map(|r| r.w * r.h).sum();
        assert_eq!(covered as usize, w * h, "ilk kare tüm ekranı kapsamalı");
        assert!(enc.encode(0, w as u32, h as u32, &f, 80).unwrap().is_none(), "değişmeyen kare gönderilmemeli");
        // tek piksel değiştir
        let i = (100 * w + 150) * 4;
        f[i] = 255;
        let d = enc.encode(0, w as u32, h as u32, &f, 80).unwrap().unwrap();
        assert_eq!(d.rects.len(), 1);
        assert!(d.rects[0].w <= TILE as u32 && d.rects[0].h <= TILE as u32);
        enc.force_keyframe();
        let k2 = enc.encode(0, w as u32, h as u32, &f, 80).unwrap().unwrap();
        assert!(k2.rects.iter().map(|r| r.w * r.h).sum::<u32>() as usize == w * h);
    }

    #[test]
    fn roundtrip_colors_close() {
        let (w, h) = (130usize, 70usize);
        let f = solid(w, h, 30, 160, 220); // B,G,R
        let mut enc = FrameEncoder::new();
        let u = enc.encode(0, w as u32, h as u32, &f, 90).unwrap().unwrap();
        for r in &u.rects {
            let d = decode_rect(r, w as u32, h as u32).unwrap();
            let p = &d.rgba[..4];
            let diff = |a: u8, b: u8| (a as i32 - b as i32).abs();
            assert!(diff(p[0], 220) < 12 && diff(p[1], 160) < 12 && diff(p[2], 30) < 12, "renk sapması: {p:?}");
        }
    }

    #[test]
    fn rejects_out_of_bounds_rect() {
        let r = FrameRect { x: 190, y: 0, w: 64, h: 64, jpeg: vec![] };
        assert!(decode_rect(&r, 200, 100).is_err());
    }

    #[test]
    fn rate_control_adapts() {
        let mut rc = RateControl::new(QualityMode::Auto { max_fps: 30 });
        let q0 = rc.quality;
        for _ in 0..5 {
            rc.on_ack(400);
        }
        assert!(rc.quality < q0);
        let low = rc.quality;
        for _ in 0..200 {
            rc.on_ack(10);
        }
        assert!(rc.quality >= low);
        let mut m = RateControl::new(QualityMode::Manual { quality: 50, fps: 15 });
        m.on_ack(1000);
        assert_eq!((m.quality, m.fps), (50, 15));
    }
}
