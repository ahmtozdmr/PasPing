# PingView

Excel'den yapıştırılan hostname/IP listesine sürekli ping atan, kurulumsuz tek dosyalık Windows aracı (Windows 10/11, 64 bit). Yönetici yetkisi istemez.

*A tiny portable Windows ping monitor written in Rust. Paste a hostname/IP list from Excel and it starts pinging. The interface is in Turkish.*

![PingView ekran görüntüsü](docs/pingview.png)

## İndirme

[Releases](https://github.com/ahmtozdmr/PingView/releases/latest) sayfasından zip dosyasını indirip `PingView.exe` dosyasını çalıştırın. Program imzasız olduğu için Windows SmartScreen ilk açılışta uyarabilir.

## Kullanım

Excel'de hücreleri kopyalayın, PingView'da Ctrl+V yapın. Ping hemen başlar.

- Elle eklemek için üstteki kutuya `SRV01 10.0.0.1`, yalnızca IP ya da yalnızca hostname yazıp Enter'a basın.
- Sütun sırası önemli değildir. Başlık satırı atlanır, başka sütunlar varsa başlıktan doğru sütun bulunur.
- Sekme, virgül, noktalı virgül ve boşlukla ayrılmış listeler okunur. Tek sütun IP ya da tek sütun hostname de olur.
- IP varsa IP'ye ping atılır. Yalnızca hostname varsa adres DNS'ten bulunur.
- Yeni yapıştırma listeye eklenir, tekrar edenler atlanır. Okunamayan satırlar alttaki çubukta bildirilir.
- Ctrl+C seçili satırları (seçim yoksa tümünü) başlıklarla kopyalar; Excel'e yapıştırılabilir.
- Del seçili satırları siler. Sütun başlığına tıklamak sıralar.

Liste kapanışta saklanmaz. IPv6 ve TCP port testi yoktur.

## Derleme

Windows'ta: `cargo build --release`
Linux'ta: `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo build --release --target x86_64-pc-windows-gnu` (mingw-w64 gerekir)

## Lisans

[MIT](LICENSE). NirSoft'un [PingInfoView](https://www.nirsoft.net/utils/multiple_ping_tool.html) programından esinlenmiştir; NirSoft ile bağlantısı yoktur.
