//! YALNIZCA GELİŞTİRME/TEST: sahte ekranlı ana bilgisayar. Ürüne dahil değildir.
//! Kullanım: dev_mock_host <port> <parola> <giris_gunlugu.txt>
use anyhow::Result;
use rc_core::config::ConfigStore;
use rc_core::host::*;
use rc_core::platform::*;
use rc_core::proto::*;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

struct Screen {
    n: u64,
}
impl ScreenSource for Screen {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>> {
        Ok(vec![
            MonitorInfo { index: 0, name: "Monitör 1".into(), x: 0, y: 0, w: 960, h: 540, primary: true },
            MonitorInfo { index: 1, name: "Monitör 2".into(), x: 960, y: 0, w: 640, h: 480, primary: false },
        ])
    }
    fn select(&mut self, _: u32) -> Result<()> {
        Ok(())
    }
    fn grab(&mut self) -> Result<Option<RawFrame>> {
        let (w, h) = (960usize, 540usize);
        self.n += 1;
        let mut b = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                b[i] = (x * 255 / w) as u8;
                b[i + 1] = (y * 255 / h) as u8;
                b[i + 2] = 120;
            }
        }
        let px = ((self.n * 6) % 800) as usize;
        for y in 200..260 {
            for x in px..px + 60 {
                let i = (y * w + x) * 4;
                b[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        Ok(Some(RawFrame { width: w as u32, height: h as u32, bgra: b }))
    }
}
struct Input(std::fs::File);
impl InputInjector for Input {
    fn inject(&mut self, m: &MonitorInfo, ev: &InputEvent) -> Result<()> {
        writeln!(self.0, "{} {:?}", m.index, ev)?;
        Ok(())
    }
    fn release_all(&mut self) {}
}
struct Clip;
impl ClipboardIf for Clip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

#[tokio::main]
async fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (port, pw, log) = (a[1].clone(), a[2].clone(), a[3].clone());
    let dir = std::env::temp_dir().join(format!("rc-mock-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let cfg = ConfigStore::open(&dir)?;
    cfg.update(|c| {
        c.set_password(&pw);
        c.require_approval = false;
        c.device_name = "SAHTE-ANA-BILGISAYAR".into();
    });
    let logf = log.clone();
    let platform = Platform {
        screen: Arc::new(|| Ok(Box::new(Screen { n: 0 }) as Box<dyn ScreenSource>)),
        input: Arc::new(move || Ok(Box::new(Input(std::fs::OpenOptions::new().create(true).append(true).open(&logf)?)) as Box<dyn InputInjector>)),
        clipboard: Arc::new(|| Box::new(Clip)),
    };
    let approver: Approver = Arc::new(|_| Box::pin(async { Approval::Allow(Permissions { control: true, clipboard: true, files: true }) }));
    let (etx, mut erx) = tokio::sync::mpsc::unbounded_channel();
    let host = HostServer::new(cfg, platform, approver, etx)?;
    let l = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
    tokio::spawn(async move {
        while let Some(e) = erx.recv().await {
            eprintln!("{e:?}");
        }
    });
    eprintln!("hazır");
    let _ = tokio::time::timeout(Duration::from_secs(300), host.serve(l, CancellationToken::new())).await;
    Ok(())
}
