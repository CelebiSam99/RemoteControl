# RemoteControl — Yerel ağ uzaktan masaüstü

İnternet, bulut veya merkezi sunucu gerektirmeyen; aynı yerel ağdaki Windows 10/11 (64-bit) bilgisayarlar arasında
ekran görüntüleme, fare/klavye kontrolü, pano ve dosya aktarımı sağlayan, Rust ile yazılmış uygulama.

- Tek program: `RemoteControl.exe` hem **ana bilgisayar** (ekranı paylaşan) hem **görüntüleyici** (bağlanan) olarak çalışır.
- Arayüz Türkçe; dil altyapısı İngilizce eklemeye hazırdır (`app/src/i18n.rs`).
- Şifreleme: TLS 1.3 (rustls). Kimlik doğrulama: parola + sertifika parmak izine bağlı HMAC. Her bağlantı için ekranda onay.

## DÜRÜST DURUM RAPORU (önce bunu okuyun)

Bu kod **Linux sunucuda** geliştirildi; orada Windows EXE derlenemedi (Windows derleme hedefi indirilemedi) ve gerçek bir Windows
bilgisayar yoktu. Bu yüzden:

| Parça | Durum |
|---|---|
| Protokol, TLS 1.3, parola doğrulama, kilitleme, IP kuralları, onay/izin, panik, denetim kaydı | **Test edildi** (Linux, gerçek TCP+TLS, 21 otomatik test) |
| Görüntü kodlama/çözme (değişen karo + JPEG), otomatik kalite, durağan ekranda kare göndermeme | **Test edildi** (otomatik testler) |
| Fare/klavye/pano iletimi (protokol düzeyi), monitör geçişi, Türkçe karakter (Unicode) aktarımı | **Test edildi** (sahte giriş/ekranla; ana bilgisayarın aldığı olaylar doğrulandı) |
| Dosya/klasör aktarımı, paylaşımlı klasör, SHA-256 doğrulama, duraklat/iptal/devam, yol güvenliği | **Test edildi** |
| LAN keşfi (UDP yayın) | **Test edildi** yalnızca loopback üzerinde; gerçek ağda denenmedi |
| Arayüz (egui) | **Çalıştırıldı** (Linux, sanal ekran): bağlanma, uzak ekran çizimi, fare/klavye aktarımı, ayarlar, bilgi paneli, dosya penceresi, bağlantı kesme. Ekran görüntüleri `docs/ekran-goruntuleri/` |
| **Windows ekran yakalama (DXGI)** ve **Windows giriş uygulama (SendInput)** | **YAZILDI, DERLENMEDİ, ÇALIŞTIRILMADI.** `core/src/platform_win.rs`. Kullanılan API imzaları bağımlılık kaynaklarından doğrulandı ama gerçek Windows'ta ilk derlemede küçük düzeltmeler gerekebilir |
| EXE'ler (Portable, Setup) | **Üretilmedi.** GitHub Actions hattı (`.github/workflows/build.yml`) hazır; depoya yüklenince Windows'ta derler ve üretir |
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
