# Derleme Talimatları

## Gereksinimler (Windows 10/11 x64)
1. Rust (stable, MSVC hedefi): https://rustup.rs
2. Visual Studio Build Tools ("C++ ile masaüstü geliştirme") — yalnızca derleme için.
3. (İsteğe bağlı) Inno Setup 6 — kurulum paketi için.

## Derleme
```
cargo test -p rc-core                 # çekirdek testleri
cargo build --release -p rc-app       # target\release\RemoteControl.exe
```
`.cargo/config.toml` C çalışma zamanını statik bağlar: ek DLL/VC++ paketi gerekmez. Manifest: yönetici izni istemez (`asInvoker`), PerMonitorV2 DPI.

## Çıktılar
```
copy target\release\RemoteControl.exe dist\RemoteControl.exe
copy target\release\RemoteControl.exe dist\RemoteControl-Portable.exe
"C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\RemoteControl.iss    # dist\RemoteControl-Setup.exe
```
Taşınabilir sürüm aynı programdır; **dosya adında "Portable" geçince** (veya yanında `portable.flag` varsa) ayarları `RemoteControlData` klasöründe tutar.

## GitHub Actions
`.github/workflows/build.yml`: Linux'ta testler; Windows'ta testler + release derleme + Portable + Setup + SHA-256 listesi; artifact olarak yüklenir. Kod imzalamak için depoya `CODESIGN_PFX` (base64 .pfx) ve `CODESIGN_PASSWORD` gizli değişkenlerini ekleyin.

## Linux'ta çekirdek geliştirme
`cargo test -p rc-core` Linux'ta da çalışır (Windows'a özgü kod `cfg(windows)` ile ayrılmıştır). Arayüz `cargo run -p rc-app` ile Linux'ta açılır ama ekran yakalama/giriş yalnızca Windows'ta vardır. `core/examples/dev_mock_host.rs` yalnızca geliştirme içindir (sahte ekranlı ana bilgisayar); ürüne dahil değildir.

## Windows'ta ilk derlemede dikkat
`core/src/platform_win.rs` (DXGI/SendInput) Linux'ta derlenemedi; ilk Windows derlemesinde hata çıkarsa yalnızca bu dosyada düzeltme gerekir.
