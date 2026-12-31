# PasPing

[English](README.en.md)

Excel'den yapıştırılan ya da elle girilen hostname, IP ve subnetlere sürekli ping atan, açık portları gösteren, kurulumsuz tek dosyalık Windows aracı (Windows 10/11, 64 bit). Yönetici yetkisi istemez. Rust ile yazılmıştır; 0.4'e kadar adı PingView'dı.

![PasPing ekran görüntüsü](docs/pasping.png)

## İndirme

[Releases](https://github.com/ahmtozdmr/PasPing/releases/latest) sayfasından zip dosyasını indirip `PasPing.exe` dosyasını çalıştırın. Program imzasız olduğu için Windows SmartScreen ilk açılışta uyarabilir.

## Kullanım

Excel'de hücreleri kopyalayın, PasPing'de Ctrl+V yapın. Ping hemen başlar.

- Elle eklemek için üstteki kutuya `SRV01 10.0.0.1`, yalnızca IP ya da yalnızca hostname yazıp Enter'a basın.
- `10.0.0.0/24` yazınca subnetteki bütün adresler eklenir (en fazla /20). `10.0.0.0 255.255.255.0` da olur.
- Sütun sırası önemli değildir. Başlık satırı atlanır, başka sütunlar varsa başlıktan doğru sütun bulunur.
- Sekme, virgül, noktalı virgül ve boşlukla ayrılmış listeler okunur. Tek sütun IP ya da tek sütun hostname de olur.
- Notlardan ya da web sayfasından kopyalanan yazılar da olur: `10.0.0.1 – Giriş Kamerası`, `NVR (10.0.0.1)`, `IP: 10.0.0.1`. IP satırın neresindeyse oradan alınır, kalan yazı ad olur.
- IP varsa IP'ye ping atılır. Yalnızca hostname varsa adres DNS'ten bulunur.
- Yeni yapıştırma listeye eklenir, tekrar edenler atlanır. Okunamayan satırlar alttaki çubukta bildirilir.
- Del seçili satırları siler. Sütun başlığına tıklamak sıralar.

### Excel dosyasını boyatma

1. "İçe aktar..." (Ctrl+O) ile bir `.xlsx` ya da `.xlsm` dosyası seçin veya dosyayı pencereye sürükleyip bırakın. Bütün sayfalardaki IP'ler bulunur; tablonun düzeni önemli değildir.
2. Birden çok IP sütunu varsa hangilerinin pingleneceği sorulur. Gateway, DNS gibi tekrar eden sütunlar işaretsiz gelir.
3. Sonuçlar gelince "Dışa aktar..." deyin. Dosyanın bir kopyası kaydedilir ve yalnızca IP hücreleri boyanır: yeşil erişilen, kırmızı erişilemeyen, turuncu olası sorunlu. Özgün dosyaya dokunulmaz.

Listeniz zaten renkliyse ikinci seçenek, IP olan satırlardaki eski renkleri siler. Şifreli dosyalar ve eski `.xls` biçimi okunmaz.

### Renkler ve filtre

Yeşil erişilen, kırmızı erişilemeyen, turuncu olası sorunlu hosttur. Olası sorunlu: son 20 pingde kaybı olan ya da açık bir portu kapanan host. "Göster" kutusundan yalnızca istediğiniz grup listelenir.

### Portlar

Ping'e yanıt veren hostlarda sık kullanılan 20 TCP portu dakikada bir kontrol edilir. "Portlar..." penceresinden portlar seçilir ve `activemq: 61616` biçiminde özel port eklenir. Ping'e kapalı bir hostu denemek için sağ tıklayıp "Portları şimdi kontrol et" deyin. Yalnızca yetkili olduğunuz ağlarda kullanın.

### Excel'e aktarma

- Ctrl+C seçili satırları (seçim yoksa tümünü) Excel'e uygun biçimde kopyalar.
- "Dışa aktar..." (Ctrl+S) ekrandaki listeyi `.xlsx` ya da `.csv` olarak kaydeder.
- "Sütunlar" düğmesiyle ya da başlığa sağ tıklayarak sütun eklenip çıkarılır. Aktarma da aynı sütunları kullanır.

Alttaki çubuk ilk turun ne kadarının bittiğini gösterir. "Sıfırla" sayaçları silip baştan başlatır.

Ayarlar programın yanındaki `PasPing.ini` dosyasında tutulur. Liste kapanışta saklanmaz. IPv6 desteklenmez.

### Yeni sürüm kontrolü

Program açılırken GitHub'daki son sürüme bakar. Yenisi varsa başlıkta ve sağ üstteki bağlantıda gösterir; kendiliğinden bir şey indirmez. İnternet yoksa sessizce geçer. Listenizle ilgili hiçbir bilgi gönderilmez. Kapatmak için `PasPing.ini` dosyasında `check_updates=0` yazın.

## Derleme

Windows'ta: `cargo build --release`
Linux'ta: `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo build --release --target x86_64-pc-windows-gnu` (mingw-w64 gerekir)

Release sayfasındaki zip GitHub Actions'ta bu depodan derlenir. Doğrulamak için: `gh attestation verify PasPing-<sürüm>-windows-x86_64.zip --repo ahmtozdmr/PasPing`

## İlgili proje

[iyiPing](https://github.com/ahmtozdmr/iyiPing): Aynı aracın iyi diliyle yazılmış sürümü.

## Lisans

[MIT](LICENSE). NirSoft'un [PingInfoView](https://www.nirsoft.net/utils/multiple_ping_tool.html) programından esinlenmiştir; NirSoft ile bağlantısı yoktur.
