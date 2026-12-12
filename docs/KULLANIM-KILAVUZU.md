# Kullanım Kılavuzu

## 1. Kurulum
- **Taşınabilir:** `RemoteControl-Portable.exe` dosyasını istediğiniz klasöre koyup çalıştırın. Ayarlar aynı klasördeki `RemoteControlData` içinde tutulur.
- **Kurulumlu:** `RemoteControl-Setup.exe` (yönetici izni gerektirmez; kullanıcı başına kurulur). Otomatik başlatma seçeneği varsayılan olarak **kapalıdır**.
- İlk çalıştırmada Windows güvenlik duvarı sorarsa **Özel ağlar**'a izin verin (bkz. AG-VE-BAGLANTI.md).

## 2. Ana ekran
- **Bu bilgisayar:** ad, **Cihaz ID** (9 hane), yerel IP, bağlantı durumu. İlk çalıştırmada rastgele bir **erişim parolası** üretilir ve yalnızca bir kez gösterilir; Ayarlar'dan değiştirin.
- **Uzak bilgisayara bağlan:** IP adresi (`192.168.1.20` veya `192.168.1.20:21118`) **ya da** aynı ağda görünen cihazın 9 haneli ID'si + erişim parolası → **Bağlan**.
- **Yerel ağdaki cihazlar:** aynı ağdaki RemoteControl çalıştıran bilgisayarlar otomatik listelenir; **Seç** ile bağlan alanı dolar.
- **Gelen bağlantı talepleri:** biri bağlanmak istediğinde ekranda onay penceresi açılır (45 sn içinde yanıtlanmazsa reddedilir). İzinleri (kontrol / pano / dosya) tek tek verebilirsiniz.
- **Son bağlantılar ve favoriler:** adı değiştirme, favori, bağlantı süresi kaydı.
- **Kayıtlar:** başarılı/başarısız tüm bağlantı denemeleri (`connections.log`).

## 3. Bağlantı sırasında (görüntüleyici)
Üst araç çubuğu: **Kontrolü aç/kapat**, **görüntü kalitesi** (Otomatik 30/60 FPS, Yüksek, Orta, Düşük), **Pencereye sığdır / Orijinal boyut**, **Tam ekran**, **Monitör seçimi**, **Dosya aktarımı**, **Pano senkronu**, **Özel tuşlar**, **Bilgi** (hız, gelen/giden veri, FPS, ping, çözünürlük, kalite), **Bağlantıyı kes**.
Kontrol durumu açıkça yazar: "Kontrol AKTİF", "Kontrol pasif", "Yalnızca izleme" veya "Ana bilgisayar kontrolü kilitledi".
Yazı yazarken karakterler Unicode olarak iletilir; Türkçe Q ve F klavyede ğ, ü, ş, ı, ö, ç, İ doğru çıkar. Kısayollar (Ctrl+C/V/A…) tuş kodu olarak iletilir.
Bağlantı koparsa 6 denemeye kadar otomatik yeniden bağlanılır (durum ekranda görünür).

## 4. Ana bilgisayar tarafı (ekranı paylaşan)
- Etkin bağlantı varken ana pencerede kırmızı şerit, ayrıca ekranın üstünde **küçük kırmızı gösterge** görünür (pencere simge durumunda olsa bile).
- **Kontrolü kilitle:** görüntü akmaya devam eder, fare/klavye uygulanmaz. **Bağlantıyı kes**, **PANİK** (tüm bağlantıları anında keser).

## 5. Dosya aktarımı ve paylaşılan klasör
- İzin gerekir (onay penceresindeki "Dosya aktarımı").
- **Gönder:** dosya/klasör seçin → karşı bilgisayarın *Gelen dosyalar* klasörüne gider.
- **Paylaşılan klasör (indir):** karşı bilgisayarın Ayarlar'da seçtiği klasör göz atılır; seçtiklerinizi seçeceğiniz **hedef klasöre** indirirsiniz. Karşı taraf bu klasör dışına çıkılamaz.
- İlerleme çubuğu, hız, kalan süre, **duraklat/devam**, **iptal**, kesilen aktarımı **kaldığı yerden devam ettirme**, SHA-256 bütünlük doğrulaması.
- Aynı adlı dosya varsa üzerine yazılmaz ("ad (1).uzantı").

## 6. Ayarlar
Bilgisayar adı, tema, otomatik başlatma (açık onayla), gelen bağlantılar, **onay iste**, varsayılan izinler, **parola**, **IP izin/engel listeleri**, **paylaşılan klasör**, **gelen dosyalar klasörü**, port, azami FPS, **önceden yetkilendirilmiş cihazlar**.

## 7. Yönetici izni
Normal kullanımda **gerekmez**. Yönetici izni gerektiren durumlar: güvenlik duvarı kuralını elle eklemek (`netsh`), UAC/kilit ekranını yakalamak (desteklenmiyor).
