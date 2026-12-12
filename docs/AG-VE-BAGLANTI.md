# Ağ ve Bağlantı Ayarları

| Amaç | Protokol / Port | Yön |
|---|---|---|
| Oturum (ekran, giriş, pano, dosya) | **TCP 21118** (TLS 1.3) | görüntüleyici → ana bilgisayar |
| Cihaz keşfi | **UDP 21119** (yayın/broadcast, 2 sn'de bir) | ağdaki herkese |

Port Ayarlar'dan değiştirilebilir (TCP). Keşif portu sabittir.

## Çalışma modları
1. **Doğrudan IP:** `IP[:port]` + parola. Merkezi sunucu yok; iki bilgisayar doğrudan konuşur.
2. **Yerel ağ keşfi:** her uygulama kendi adı, ID'si ve portunu UDP yayınla duyurur; listeden seçilir. Cihaz ID'si de bağlan alanına yazılabilir (cihaz ağda görünüyorsa IP'ye çevrilir).
Hiçbir paket yerel ağ dışına gönderilmez; internete, DNS'e veya üçüncü taraf hizmetlere istek yoktur.

## Windows güvenlik duvarı
İlk çalıştırmada çıkan istemde **Özel ağlar**'ı işaretleyin. Elle (yönetici PowerShell):
```
netsh advfirewall firewall add rule name="RemoteControl TCP" dir=in action=allow protocol=TCP localport=21118 profile=private program="C:\Yol\RemoteControl.exe"
netsh advfirewall firewall add rule name="RemoteControl UDP" dir=in action=allow protocol=UDP localport=21119 profile=private program="C:\Yol\RemoteControl.exe"
```
Ağ "Genel" olarak sınıflandırılmışsa Windows gelen bağlantıyı engeller; ağı "Özel" yapın.

## Keşif çalışmıyorsa
- Aynı alt ağda olmayan cihazlar (farklı VLAN) yayın paketlerini görmez → IP ile bağlanın.
- Bazı anahtarlar/Wi-Fi erişim noktaları "istemci yalıtımı" nedeniyle yayını engeller → IP ile bağlanın.
- IP ile bağlantı sırasında "zaman aşımı": cihaz kapalı, IP yanlış ya da güvenlik duvarı engelliyor olabilir.

## Ağ değişikliği ve kopma
Oturum 2 sn'de bir ping atar; 15 sn yanıt gelmezse bağlantı kopmuş sayılır. Görüntüleyici 6 deneme (1,2,3,5,8,10 sn aralıkla) yeniden bağlanır. Ana bilgisayar kopan istemciyi 120 sn boyunca tanır ve yeniden bağlanmada tekrar onay sormaz (parola yine doğrulanır). Ana bilgisayar kullanıcısı bağlantıyı kendisi kesmişse (panik/kes) bu pencere açılmaz.

## Hız ve kalite
Değişen 64×64 karolar JPEG olarak gönderilir, değişmeyen ekran hiç gönderilmez. Kare onayı (ack) gecikmesine göre kalite (30–80) ve FPS otomatik ayarlanır; en fazla 2 kare yoldadır (gecikme birikmez). Hedef: 30 FPS, "Otomatik (60 FPS)" ile 60 FPS (donanım/ağ elveriyorsa).
