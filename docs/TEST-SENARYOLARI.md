# İki Bilgisayar Arası Test Senaryoları

Hazırlık: A (ana bilgisayar) ve B (görüntüleyici) bilgisayarlarında `RemoteControl.exe` çalışsın. Aynı ağda olsunlar. Güvenlik duvarında Özel ağ izni verilmiş olsun. Her adımın sonucunu işaretleyin.

## Bölüm 1 — İnternetsiz (kapalı LAN) testi
1. A ve B'yi yalnızca bir anahtar/router ile birbirine bağlayın; **internet kablosunu/WAN'ı çıkarın**, Wi-Fi'de internet olmayan bir ağ kullanın. `ping 8.8.8.8` başarısız olmalı.
2. İki cihazda da uygulamayı açın. **Beklenen:** açılır, hata vermez; ana ekranda yerel IP ve ID görünür.
3. B'de 5-10 sn bekleyin. **Beklenen:** "Yerel ağdaki cihazlar" listesinde A görünür.
4. Aşağıdaki tüm senaryolar internet bağlantısı yokken yürütülür. (İsterseniz Wireshark ile uygulamanın yerel ağ dışına paket göndermediğini doğrulayın.)

## Bölüm 2 — Bağlantı ve güvenlik
| # | Adım | Beklenen |
|---|---|---|
| 2.1 | B'de A'nın IP'si + **doğru parola** → Bağlan | A'da onay penceresi; Kabul → B'de A'nın masaüstü görünür |
| 2.2 | A'da **Reddet** | B'de "reddedildi" hatası, görüntü yok |
| 2.3 | Yanlış parola | "Parola yanlış"; A'da kayıt: BAŞARISIZ; onay penceresi **açılmaz** |
| 2.4 | 5 kez yanlış parola, sonra doğru parola | 5 dk bağlanılamaz (kilit); `connections.log`'da ENGELLENDİ |
| 2.5 | Listeden seçerek / yalnız cihaz ID'siyle bağlan | Bağlanır |
| 2.6 | A'da Ayarlar → engel listesine B'nin IP'si | B bağlanamaz (kayıt: ENGELLENDİ/IP kuralı) |
| 2.7 | Bağlıyken A'da **Bağlantıyı kes** | B'de "ana bilgisayar sonlandırdı"; yeniden bağlanma denenmez |
| 2.8 | Bağlıyken A'da **PANİK** | Anında kopar |
| 2.9 | Bağlıyken ekranda görünür bildirim | A'da kırmızı şerit + üstte kırmızı gösterge |
| 2.10 | Bağlıyken B'nin ağ kablosunu çek, 20 sn sonra tak | B'de "yeniden bağlanılıyor", sonra görüntü geri gelir (onay istenmez) |
| 2.11 | A'da onayda **yalnızca izleme** (kontrol izni kapalı) | B'de "Yalnızca izleme"; fare/klavye A'yı etkilemez |

## Bölüm 3 — Görüntü
| # | Adım | Beklenen |
|---|---|---|
| 3.1 | A'da video/pencere sürükle | Akıcı görüntü; Bilgi: ~30 FPS, ping < 10 ms |
| 3.2 | Kalite: Otomatik 60 / Yüksek / Düşük | Değişiklik anında yansır |
| 3.3 | Pencereye sığdır / Orijinal boyut / Tam ekran | Çalışır, oran korunur |
| 3.4 | A'da çözünürlüğü değiştir | Görüntü yeni çözünürlüğe uyar |
| 3.5 | Çoklu monitör: araç çubuğundan monitör seç | Seçilen ekran görünür, fare doğru konuma gider |
| 3.6 | A'da hiçbir şey değişmezken Bilgi'ye bak | Veri akışı ≈ 0 (kare gönderilmez) |

## Bölüm 4 — Fare ve klavye
| # | Adım | Beklenen |
|---|---|---|
| 4.1 | Sol/sağ/orta tık, çift tık, sürükle, tekerlek | A'da aynen uygulanır, imleç hedefi tutturur (her monitörde) |
| 4.2 | Not Defteri'nde "ğüşıöçİĞÜŞÖÇ" yaz (B Türkçe Q, sonra Türkçe F) | A'da aynen çıkar |
| 4.3 | Ctrl+C / Ctrl+V / Ctrl+A / Alt+Tab (menüden) / Win (menüden) / F-tuşları | Çalışır |
| 4.4 | "Kontrolü kapat" | Durum "pasif"; girişler gitmez |
| 4.5 | A'da "Kontrolü kilitle" | B'de "Ana bilgisayar kontrolü kilitledi"; girişler uygulanmaz, görüntü sürer |
| 4.6 | Shift/Ctrl basılıyken bağlantıyı kes | A'da takılı tuş kalmaz |
| 4.7 | Yönetici olarak açılmış bir pencereyi kontrol et | Normal yetkiyle **çalışmaz** (beklenen sınır) |

## Bölüm 5 — Pano ve dosya
| # | Adım | Beklenen |
|---|---|---|
| 5.1 | A'da metin kopyala → B'de yapıştır; tersi | İki yönde iletilir; "Pano senkronu" kapalıyken iletilmez |
| 5.2 | B → "Dosya seç" 1 GB'lık dosya gönder | A'nın *gelen dosyalar* klasörüne iner; ilerleme, hız, kalan süre görünür; "Tamamlandı (SHA-256 doğrulandı)" |
| 5.3 | Klasör gönder (iç içe, Türkçe adlı) | Yapı aynen oluşur |
| 5.4 | Aktarım sırasında Duraklat / Devam / İptal | Çalışır; iptal sonrası "Kaldığı yerden devam ettir" kalan kısmı indirir |
| 5.5 | Aktarım sırasında ağ kablosunu çek-tak, "devam ettir" | Dosya bozulmadan tamamlanır |
| 5.6 | A'da paylaşılan klasör seç; B → "Paylaşılan klasör" sekmesi → göz at, hedef klasör seç, indir | Dosya/klasör iner, özet doğrulanır |
| 5.7 | Dosya izni verilmemiş oturum | Dosya düğmesi görünmez / istekler reddedilir |
| 5.8 | `connections.log` | DOSYA kayıtları görünür |

## Bölüm 6 — Dayanıklılık
- 1 saat sürekli bağlantı: Görev Yöneticisi'nde RemoteControl belleği sabit kalmalı (sızıntı yok), CPU düşük olmalı.
- A'nın uygulamasını Görev Yöneticisi'nden sonlandırıp yeniden açın: ayarlar korunur; B yeniden bağlanma denemeleri sonunda bilgi verir.
- `config.json`'u bozup açın: uygulama `config.bozuk.json` yedeği alıp yeni yapılandırma oluşturur.
