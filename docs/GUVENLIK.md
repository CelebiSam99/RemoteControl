# Güvenlik Dokümantasyonu

## Ne yapılır
- **Şifreli kanal:** TLS 1.3 (rustls/ring). Her cihaz ilk çalıştırmada kendi kendine imzalı sertifika üretir.
- **Parola doğrulaması (challenge–response):** Ana bilgisayar rastgele `nonce` gönderir; istemci `HMAC-SHA256(PBKDF2(parola, tuz, 120 000), nonce ‖ sunucu sertifika parmak izi)` döndürür. Parola ağdan geçmez. MAC sertifika parmak izine bağlı olduğundan araya giren (MITM) farklı sertifika sunarsa doğrulama başarısız olur.
- **Sertifika sabitleme (TOFU):** Görüntüleyici, bir IP'nin sertifika parmak izini kaydeder; değişirse bağlantı durur ve kullanıcıya uyarı gösterilir.
- **Açık onay:** Her bağlantı için ekranda onay penceresi (izinler tek tek seçilir). İstisnalar: kullanıcının *"bu cihaza güven"* dediği cihazlar (parola yine gerekir), ayarlardan "onay iste" kapatılmışsa ve kopmadan sonra 120 sn'lik yeniden bağlanma penceresi.
- **Ayrı izinler:** kontrol, pano, dosya aktarımı ayrı ayrı verilir; verilmeyen izin için istek ana bilgisayarda yok sayılır/reddedilir.
- **Görünür bildirim:** etkin bağlantıda ana pencerede kırmızı şerit ve ekran üstünde her zaman üstte kalan gösterge.
- **Anında kesme:** "Bağlantıyı kes" ve **PANİK** (hepsini keser). Kontrol kilidi: görüntü sürer, giriş uygulanmaz.
- **Kaba kuvvet engeli:** aynı IP'den 5 yanlış parola → 5 dk kilit (TLS'den önce reddedilir). Onay istenmeden önce parola doğrulanmış olmalıdır.
- **IP kuralları:** izin listesi (boşsa herkes) ve engel listesi (öncelikli); tam IP, CIDR (`192.168.1.0/24`) veya önek (`192.168.1.`).
- **Denetim kaydı:** `connections.log` — zaman, tür (BAŞARILI/BAŞARISIZ/REDDEDİLDİ/ENGELLENDİ/OTURUM SONU/DOSYA), IP, cihaz, ayrıntı.
- **Dosya güvenliği:** alıcı gelen yolu doğrular (`..`, mutlak yol, sürücü harfi, ADS `:`, ayrılmış adlar reddedilir); paylaşılan klasör sembolik bağlantı kaçışına karşı `canonicalize` ile sınırlanır; yüklemeler yalnızca "gelen dosyalar" klasörüne yazılır; SHA-256 doğrulaması; yarım dosyalar `.rcpart` adıyla, tamamlanınca yeniden adlandırılır. Dosya kanalı için belirteç yalnızca doğrulanmış oturumdan, aynı IP'den ve izin varsa geçerlidir; belirteç göndermeden önce sertifikanın ana kanalla aynı olduğu doğrulanır.
- **Gizli mod yok:** uygulama sessiz/gizli çalışma, uyarı atlatma ya da kullanıcıdan habersiz kontrol özelliği içermez.

## Sınırlar / bilerek yapılmayanlar
- `config.json` içinde parolanın PBKDF2 türevi (parola eşdeğeri) ve TLS özel anahtarı saklanır. Dosya kullanıcı profilindedir; aynı Windows hesabına erişen biri bunları okuyabilir. (İleride DPAPI ile sarmalanabilir.)
- Sertifika zinciri doğrulanmaz (kendi kendine imzalı); güven parola + parmak izi sabitlemeye dayanır. İlk bağlantıda (TOFU) parmak izi doğrulanmaz — ancak parola bilmeyen biri bağlanamaz.
- Parola tahmin edilebilir kısaysa çevrimdışı kaba kuvvet mümkündür (ağı dinleyen biri HMAC'i yakalayıp deneyebilir). **En az 12 karakter, rastgele parola** önerilir (otomatik üretilen 8 karakter kolaylık içindir).
- Pano yalnızca metindir (en çok 1 MB); dosya panosu yok.
- Kod imzalama sertifikası yoktur; imzasız EXE'ler SmartScreen/antivirüs uyarısı verebilir. Programı sessiz kurmaz, kalıcılık için yalnızca kullanıcı seçerse HKCU Run anahtarını kullanır. İmza için `docs/DERLEME.md`.
