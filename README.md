# RemoteControl — Yerel ağ uzaktan masaüstü

İnternet, bulut veya merkezi sunucu gerektirmeyen; aynı yerel ağdaki Windows 10/11 (64-bit) ve (ayrı derleme ile) Windows 7 (32/64-bit) bilgisayarlar arasında
ekran görüntüleme, fare/klavye kontrolü, pano ve dosya aktarımı sağlayan, Rust ile yazılmış uygulama.

- Tek program: `RemoteControl.exe` hem **ana bilgisayar** (ekranı paylaşan) hem **görüntüleyici** (bağlanan) olarak çalışır.
- Arayüz Türkçe; dil altyapısı İngilizce eklemeye hazırdır (`app/src/i18n.rs`).
- Şifreleme: TLS 1.3 (rustls). Kimlik doğrulama: parola + sertifika parmak izine bağlı HMAC. Her bağlantı için ekranda onay.

## İNDİR

> Depo **özel (private)** olduğu için bağlantıları açmak üzere GitHub'a giriş yapmış olmanız gerekir.
> Dosyalar GitHub Actions ile otomatik derlenir ve imzasızdır; Windows SmartScreen uyarısı çıkarsa **Ek bilgi → Yine de çalıştır**.
> Hangisini seçeceğinizi bilmiyorsanız: bilgisayarınız **Windows 10/11 64 bit** ise "Taşınabilir" dosyayı, **Windows 7** ise bitliğine göre Win7 dosyasını indirin (Bilgisayar → Özellikler'de "Sistem türü").

### Windows 10 / 11 (64 bit) — [sürüm sayfası](https://github.com/CelebiSam99/RemoteControl/releases/tag/son-surum)
| Dosya | Açıklama | İndir |
|---|---|---|
| `RemoteControl-Portable.exe` | Kurulum gerektirmez; ayarlar exe yanındaki `RemoteControlData` klasöründe | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/son-surum/RemoteControl-Portable.exe) |
| `RemoteControl-Setup.exe` | Kurulum paketi (yönetici izni istemez, kullanıcı başına kurulur) | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/son-surum/RemoteControl-Setup.exe) |
| `RemoteControl.exe` | Aynı program; ayarlar `%APPDATA%\RemoteControl` içinde | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/son-surum/RemoteControl.exe) |
| `SHA256SUMS.txt` | Dosya doğrulama özetleri | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/son-surum/SHA256SUMS.txt) |

### Windows 7 SP1 (32 ve 64 bit) — [sürüm sayfası](https://github.com/CelebiSam99/RemoteControl/releases/tag/win7-surum)
Windows 10 sürümünden **ayrı** bir derlemedir; aynı protokolü kullanır, yani Windows 10 ile Windows 7 bilgisayarlar birbirine bağlanabilir.
| Dosya | Açıklama | İndir |
|---|---|---|
| `RemoteControl-Win7-x64-Portable.exe` | 64 bit Windows 7 | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/win7-surum/RemoteControl-Win7-x64-Portable.exe) |
| `RemoteControl-Win7-x86-Portable.exe` | 32 bit Windows 7 | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/win7-surum/RemoteControl-Win7-x86-Portable.exe) |
| `SHA256SUMS-Win7.txt` | Dosya doğrulama özetleri | [indir](https://github.com/CelebiSam99/RemoteControl/releases/download/win7-surum/SHA256SUMS-Win7.txt) |

Windows 7 notları: ekran yakalama GDI ile yapılır (Windows 10'daki DXGI'den yavaş); OpenGL 2.0 destekli ekran kartı sürücüsü gerekir.
**Windows 7 sürümü gerçek bir Windows 7'de henüz denenmedi** (yalnızca derlendi ve içe aktarılan sistem işlevleri denetlendi).
Kaynak kodu `win7` dalındadır.

## Ekran görüntüleri

Görüntüler Linux'ta sanal ekranda, **geliştirme amaçlı sahte bir ana bilgisayara** bağlanılarak alınmıştır; uzak ekrandaki renkli zemin gerçek bir masaüstü değil, sahte kaynağın test görüntüsüdür. Arayüz Windows'ta aynı koddan çizilir.

| | |
|---|---|
| ![Ana ekran](docs/ekran-goruntuleri/ana-ekran-ilk-acilis.png) **Ana ekran:** cihaz ID, yerel IP, ilk kurulum parolası, bağlantı formu (burada yanlış parola uyarısı) | ![Uzak oturum](docs/ekran-goruntuleri/uzak-oturum.png) **Uzak oturum:** araç çubuğu, kontrol durumu, kalite, monitör seçimi (test görüntüsü) |
| ![Ayarlar](docs/ekran-goruntuleri/ayarlar.png) **Ayarlar:** onay, izinler, port, parola, IP kuralları | ![Dosya aktarımı](docs/ekran-goruntuleri/uzak-oturum-dosya-penceresi.png) **Dosya aktarımı** penceresi |
| ![Bağlantı sonrası](docs/ekran-goruntuleri/ana-ekran.png) **Son bağlantılar** listesi | |

## DÜRÜST DURUM RAPORU (önce bunu okuyun)

Kod **Linux sunucuda** geliştirildi (orada Windows EXE derlenemedi); EXE'ler GitHub Actions'ta Windows üzerinde derlenir.
Geliştirme ortamında gerçek bir Windows bilgisayar yoktu. Durum:

| Parça | Durum |
|---|---|
| Protokol, TLS 1.3, parola doğrulama, kilitleme, IP kuralları, onay/izin, panik, denetim kaydı | **Test edildi** (Linux, gerçek TCP+TLS, 21 otomatik test) |
| Görüntü kodlama/çözme (değişen karo + JPEG), otomatik kalite, durağan ekranda kare göndermeme | **Test edildi** (otomatik testler) |
| Fare/klavye/pano iletimi (protokol düzeyi), monitör geçişi, Türkçe karakter (Unicode) aktarımı | **Test edildi** (sahte giriş/ekranla; ana bilgisayarın aldığı olaylar doğrulandı) |
| Dosya/klasör aktarımı, paylaşımlı klasör, SHA-256 doğrulama, duraklat/iptal/devam, yol güvenliği | **Test edildi** |
| LAN keşfi (UDP yayın) | **Test edildi** yalnızca loopback üzerinde; gerçek ağda denenmedi |
| Arayüz (egui) | **Çalıştırıldı** (Linux, sanal ekran): bağlanma, uzak ekran çizimi, fare/klavye aktarımı, ayarlar, bilgi paneli, dosya penceresi, bağlantı kesme. Ekran görüntüleri `docs/ekran-goruntuleri/` |
| **Windows ekran yakalama (DXGI)** ve **giriş uygulama (SendInput)** — Windows 10 | Windows'ta derlendi ve CI'daki Windows testleri geçti. Kullanıcı Windows 10'da çalıştığını bildirdi; `docs/TEST-SENARYOLARI.md` içindeki ayrıntılı senaryolar (çoklu monitör, dosya aktarımı vb.) henüz tamamlanmadı |
| Windows 7 sürümü (32/64 bit, GDI ile yakalama) | Derlendi; **gerçek Windows 7'de denenmedi** |
| EXE'ler (Portable, Setup, Win7) | GitHub Actions ile üretilir; indirme bağlantıları yukarıda |
| "İki farklı Windows bilgisayarında test" ve "internet tamamen kapalıyken test" | **Yapılmadı** (imkân yok). `docs/TEST-SENARYOLARI.md` adım adım yazıldı |
| Kod imzalama | Sertifika yok; CI'da sertifika gizli değişkeni verilirse imzalar |

### Bilinen sınırlar
- Görüntü sıkıştırma **JPEG (değişen karolar)**; H.264/H.265 donanım kodlaması bu sürümde **yok** (LAN'da yeterli, ama 4K'da yüksek CPU/bant kullanır).
- Fare imleci uzak görüntüye dahil değil (DXGI imleci vermez); imleç şekli (ibre vb.) yansımaz.
- Aynı anda tek monitör izlenir; monitörler arasında geçiş vardır, "hepsini aynı anda ayrı pencerelerde" yoktur.
- UAC penceresi, kilit ekranı ve yönetici olarak çalışan pencereler normal yetkiyle yakalanamaz/kontrol edilemez (Windows kısıtı). Ctrl+Alt+Del gönderilemez.
- Hibrit GPU'lu (iki ekran kartlı) dizüstülerde yalnızca ilk kartın monitörleri listelenir.
- Windows tuşu fiziksel olarak iletilemez; "Özel tuşlar" menüsünden Win, Win+R, Alt+Tab vb. gönderilir.
- Ağ anahtarı (parola) türevi ve özel anahtar `config.json` içinde saklanır (bkz. `docs/GUVENLIK.md`).

## Belgeler
- `docs/KULLANIM-KILAVUZU.md` — Türkçe kullanım kılavuzu
- `docs/AG-VE-BAGLANTI.md` — portlar, güvenlik duvarı, keşif, ağ ayarları
- `docs/GUVENLIK.md` — güvenlik tasarımı ve sınırları
- `docs/DERLEME.md` — derleme, EXE/Portable/Setup, imzalama
- `docs/TEST-SENARYOLARI.md` — iki bilgisayar ve internetsiz test senaryoları

## Yapı
```
core/   rc-core: protokol, TLS, güvenlik, keşif, kodlayıcı, ana bilgisayar/görüntüleyici, aktarım, Windows katmanı
app/    rc-app : arayüz (egui) -> RemoteControl.exe
installer/  Inno Setup betiği      .github/workflows/  CI (derleme + test + paketleme)
```
