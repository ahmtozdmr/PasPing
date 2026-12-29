# PingView

Excel'den yapıştırılan ya da elle girilen hostname, IP ve subnetlere sürekli ping atan, açık portları gösteren, kurulumsuz tek dosyalık Windows aracı (Windows 10/11, 64 bit). Yönetici yetkisi istemez.

![PingView ekran görüntüsü](docs/pingview.png)

## İndirme

[Releases](https://github.com/ahmtozdmr/PingView/releases/latest) sayfasından zip dosyasını indirip `PingView.exe` dosyasını çalıştırın. Program imzasız olduğu için Windows SmartScreen ilk açılışta uyarabilir.

## Kullanım

Excel'de hücreleri kopyalayın, PingView'da Ctrl+V yapın. Ping hemen başlar.

- Elle eklemek için üstteki kutuya `SRV01 10.0.0.1`, yalnızca IP ya da yalnızca hostname yazıp Enter'a basın.
- `10.0.0.0/24` yazınca subnetteki bütün adresler eklenir (en fazla /20). `10.0.0.0 255.255.255.0` da olur.
- Sütun sırası önemli değildir. Başlık satırı atlanır, başka sütunlar varsa başlıktan doğru sütun bulunur.
- Sekme, virgül, noktalı virgül ve boşlukla ayrılmış listeler okunur. Tek sütun IP ya da tek sütun hostname de olur.
- IP varsa IP'ye ping atılır. Yalnızca hostname varsa adres DNS'ten bulunur.
- Yeni yapıştırma listeye eklenir, tekrar edenler atlanır. Okunamayan satırlar alttaki çubukta bildirilir.
- Del seçili satırları siler. Sütun başlığına tıklamak sıralar.

### Renkler ve filtre

Yeşil erişilen, kırmızı erişilemeyen, turuncu olası sorunlu hosttur. Olası sorunlu: son 20 pingde kaybı olan ya da açık bir portu kapanan host. "Göster" kutusundan yalnızca istediğiniz grup listelenir.

### Portlar

Ping'e yanıt veren hostlarda sık kullanılan 20 TCP portu dakikada bir kontrol edilir. "Portlar..." penceresinden portlar seçilir ve `activemq: 61616` biçiminde özel port eklenir. Ping'e kapalı bir hostu denemek için sağ tıklayıp "Portları şimdi kontrol et" deyin. Yalnızca yetkili olduğunuz ağlarda kullanın.

### Excel'e aktarma

- Ctrl+C seçili satırları (seçim yoksa tümünü) Excel'e uygun biçimde kopyalar.
- "Dışa aktar..." (Ctrl+S) görünen listeyi `.xlsx` ya da `.csv` olarak kaydeder.
- "Sütunlar" düğmesiyle ya da başlığa sağ tıklayarak sütun eklenip çıkarılır. Aktarma da aynı sütunları kullanır.

Ayarlar programın yanındaki `PingView.ini` dosyasında tutulur. Liste kapanışta saklanmaz. IPv6 desteklenmez.

## Derleme

Windows'ta: `cargo build --release`
Linux'ta: `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo build --release --target x86_64-pc-windows-gnu` (mingw-w64 gerekir)

## İlgili proje

[iyiPing](https://github.com/ahmtozdmr/iyiPing): Aynı aracın iyi diliyle yazılmış sürümü.

## Lisans

[MIT](LICENSE). NirSoft'un [PingInfoView](https://www.nirsoft.net/utils/multiple_ping_tool.html) programından esinlenmiştir; NirSoft ile bağlantısı yoktur.
