# PasPing

[Türkçe](README.md)

A single-file Windows tool that keeps pinging the hostnames, IP addresses and subnets you paste from Excel, and shows their open ports. Windows 10/11, 64-bit. No installation, no administrator rights. Written in Rust; it was called PingView until 0.4.

![PasPing screenshot](docs/pasping.png)

The interface is in Turkish. The button names below are given as they appear in the program.

## Download

Get the zip from [Releases](https://github.com/ahmtozdmr/PasPing/releases/latest) and run `PasPing.exe`. The program is not signed, so Windows SmartScreen may warn you the first time.

## Use

Copy cells in Excel and press Ctrl+V in PasPing. Pinging starts at once.

- Type `SRV01 10.0.0.1`, only an IP address or only a hostname in the box at the top to add one host.
- `10.0.0.0/24` or `10.0.0.0 255.255.255.0` adds every address of the subnet, up to a /20.
- The order of the columns does not matter, header rows are skipped, and text copied from notes or web pages works too.
- Hosts that are already in the list are skipped. Lines that cannot be read are reported in the bottom bar.
- Del removes the selected rows. Clicking a column header sorts.

### Colours

Green answers, red does not. Orange may have a problem: it lost a reply in the last 20 pings, or a port that was open has closed. The "Göster" box filters by group.

### Colouring an Excel file

1. Choose "İçe aktar..." (Ctrl+O), or drop an `.xlsx` or `.xlsm` file on the window. The IP addresses on all sheets are found.
2. If there are several IP columns, PasPing asks which ones to ping.
3. When the results are in, "Dışa aktar..." saves a copy with the IP cells coloured. The original file is not touched.

Password-protected files and the old `.xls` format cannot be read.

### Ports

20 common TCP ports are checked once a minute on hosts that answer. "Portlar..." chooses the ports and adds your own, such as `activemq: 61616`. Use this only on networks you are allowed to check.

### Export

Ctrl+C copies the selected rows, or all of them, for Excel. "Dışa aktar..." (Ctrl+S) saves the list as `.xlsx` or `.csv`. "Sütunlar" adds and removes columns.

Settings are kept in `PasPing.ini` next to the program. The list itself is not saved on exit. IPv6 is not supported.

### Update check

At start PasPing looks at the latest release on GitHub and tells you if there is a newer one. It downloads nothing by itself and sends nothing about your list. `check_updates=0` in `PasPing.ini` turns this off.

## Build

On Windows: `cargo build --release`

On Linux, with mingw-w64: `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo build --release --target x86_64-pc-windows-gnu`

The zip in each release is built from this repository by GitHub Actions. To verify it: `gh attestation verify PasPing-<version>-windows-x86_64.zip --repo ahmtozdmr/PasPing`

## License

[MIT](LICENSE). Inspired by NirSoft's [PingInfoView](https://www.nirsoft.net/utils/multiple_ping_tool.html); not affiliated with NirSoft.
