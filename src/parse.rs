//! Excel'den (veya herhangi bir metinden) yapıştırılan listeyi host kayıtlarına çevirir.

use std::net::Ipv4Addr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// `None` ise adres, hostname üzerinden DNS ile bulunur.
    pub ip: Option<Ipv4Addr>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    /// Anlaşılamayan satırlar (kullanıcıya gösterilir).
    pub skipped: Vec<String>,
}

pub fn parse(text: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut cols = Columns::default();
    let mut first = true;

    for row in split_rows(text) {
        if row.iter().all(|c| c.is_empty()) {
            continue;
        }
        if std::mem::take(&mut first)
            && let Some(header) = Columns::from_header(&row)
        {
            cols = header;
            continue;
        }
        if let Err(reason) = parse_row(&row, cols, &mut out.entries) {
            out.skipped.push(row.join(" ").trim().to_string() + reason);
        }
    }
    out
}

/// Bir seferde eklenebilecek en büyük subnet (/20 = 4094 adres).
const MIN_PREFIX: u8 = 20;

/// Elle yazılan tek satır. "10.0.0.1, 10.0.0.2" gibi yalnızca IP'lerden oluşan satır ayrı hostlardır.
/// "10.0.0.5/24" ve "10.0.0.0 255.255.255.0" bütün subnet demektir.
pub fn parse_typed(text: &str) -> Parsed {
    let words: Vec<&str> = text.split([' ', ',', ';', '\t']).filter(|w| !w.is_empty()).collect();
    if let [ip, mask] = words[..]
        && let (Some(ip), Some(prefix)) = (parse_ip(ip), mask_prefix(mask))
    {
        return parse(&network(ip, prefix));
    }
    let words: Vec<String> = words
        .iter()
        .map(|w| match parse_net(w) {
            Some((ip, prefix)) => network(ip, prefix),
            None => (*w).to_string(),
        })
        .collect();
    if words.iter().all(|w| parse_ip(w).is_some()) {
        return parse(&words.join("\n"));
    }
    parse(text)
}

fn parse_row(row: &[String], cols: Columns, out: &mut Vec<Entry>) -> Result<(), &'static str> {
    let at = |i: Option<usize>| i.and_then(|i| row.get(i)).filter(|c| !c.is_empty());

    // Önce başlıktaki IP sütunu, sonra tamamı IP olan ilk hücre, en son içinde IP geçen hücre.
    let ip_cell = at(cols.ip)
        .filter(|c| !ips_in(c).is_empty())
        .or_else(|| row.iter().find(|c| parse_ip(c).is_some()))
        .or_else(|| row.iter().find(|c| !ips_in(c).is_empty()));

    let is_name = |c: &&String| !c.is_empty() && ips_in(c).is_empty() && !looks_like_ip(c);
    let name = at(cols.host)
        .filter(is_name)
        .or_else(|| row.iter().filter(is_name).find(|c| !is_number(c)))
        .cloned();

    if let Some(cell) = ip_cell {
        // Sıra numarası olabilecek sayılar yalnızca başka ad yoksa ad sayılır.
        let name = name.or_else(|| row.iter().find(is_name).cloned()).unwrap_or_default();
        let mut ips = Vec::new();
        for word in words_in(cell) {
            match parse_net(word) {
                // "10.0.0.5/24" bir sunucunun adresidir, "10.0.0.0/24" ise subnetin kendisi.
                Some((ip, prefix)) if prefix < 31 && u32::from(ip) & !mask(prefix) == 0 => {
                    if prefix < MIN_PREFIX {
                        return Err(" (subnet en fazla /20 olabilir)");
                    }
                    let base = u32::from(ip);
                    ips.extend((base + 1..base + !mask(prefix)).map(Ipv4Addr::from));
                }
                _ => ips.extend(parse_ip(word)),
            }
        }
        out.extend(ips.into_iter().map(|ip| Entry { name: name.clone(), ip: Some(ip) }));
        return Ok(());
    }
    // Hatalı yazılmış bir IP varsa sessizce hostname'e dönme; satırı bildir.
    if row.iter().any(|c| looks_like_ip(c)) {
        return Err("");
    }
    match name {
        Some(name) if is_hostname(&name) => {
            out.push(Entry { name, ip: None });
            Ok(())
        }
        _ => Err(""),
    }
}

fn mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

/// Adresi ait olduğu subnetin yazımına çevirir: 10.0.0.5, 24 -> "10.0.0.0/24"
fn network(ip: Ipv4Addr, prefix: u8) -> String {
    if prefix > 30 {
        return ip.to_string();
    }
    format!("{}/{prefix}", Ipv4Addr::from(u32::from(ip) & mask(prefix)))
}

fn parse_net(word: &str) -> Option<(Ipv4Addr, u8)> {
    let (ip, prefix) = word.split_once('/')?;
    Some((parse_ip(ip)?, prefix.parse().ok().filter(|p| *p <= 32)?))
}

/// "255.255.255.0" -> 24
fn mask_prefix(s: &str) -> Option<u8> {
    let bits = u32::from(s.parse::<Ipv4Addr>().ok()?);
    (bits.leading_ones() + bits.trailing_zeros() == 32 && bits >= 0xFF00_0000).then(|| bits.leading_ones() as u8)
}

#[derive(Default, Clone, Copy)]
struct Columns {
    host: Option<usize>,
    ip: Option<usize>,
}

impl Columns {
    fn from_header(row: &[String]) -> Option<Self> {
        const HOST: &[&str] = &["hostname", "host name", "host adi", "sunucu adi", "cihaz adi", "bilgisayar adi", "computer name", "server name", "device name"];
        const HOST_WEAK: &[&str] = &["host", "sunucu", "server", "cihaz", "device", "bilgisayar", "computer", "ad", "adi", "isim", "name"];
        const IP: &[&str] = &["ip", "ip adresi", "ip adres", "ip address", "ipadresi", "ipaddress", "ipv4", "ip no"];

        if row.iter().any(|c| !ips_in(c).is_empty()) {
            return None;
        }
        let keys: Vec<String> = row.iter().map(|c| normalize(c)).collect();
        let find = |words: &[&str]| keys.iter().position(|k| words.contains(&k.as_str()));
        let (strong, weak, ip) = (find(HOST), find(HOST_WEAK), find(IP));
        // "server" gibi tek başına bir kelime gerçek bir hostname olabilir; başlık sayma.
        if strong.is_none() && ip.is_none() {
            return None;
        }
        Some(Self { host: strong.or(weak), ip })
    }
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            '\u{307}' => None,
            'ı' => Some('i'),
            'ğ' => Some('g'),
            'ç' => Some('c'),
            '_' | '-' => Some(' '),
            c => Some(c),
        })
        .collect()
}

/// Metni satır ve hücrelere böler. Excel, içinde satır sonu olan hücreleri tırnak içine alır.
fn split_rows(text: &str) -> Vec<Vec<String>> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    let mut rest = text.as_str();
    let mut line = String::new();
    let mut field_start = true;
    while let Some(c) = rest.chars().next() {
        if c == '"' && field_start && let Some((cell, len)) = quoted(rest) {
            line.push_str(&cell);
            rest = &rest[len..];
            field_start = false;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        field_start = matches!(c, '\t' | '\n' | ',' | ';');
        if c == '\n' {
            lines.push(std::mem::take(&mut line));
        } else {
            line.push(c);
        }
    }
    lines.push(line);
    lines.iter().map(|l| split_cells(l)).collect()
}

/// `"..."` hücresini çözer; hücrenin ardından ayraç gelmiyorsa tırnak sıradan karakterdir.
fn quoted(s: &str) -> Option<(String, usize)> {
    let mut cell = String::new();
    let mut it = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '"' if it.peek().is_some_and(|&(_, n)| n == '"') => {
                it.next();
                cell.push('"');
            }
            '"' => {
                let ends = it.peek().is_none_or(|&(_, n)| matches!(n, '\t' | '\n' | ',' | ';'));
                return ends.then_some((cell, i + 1));
            }
            '\n' | '\t' => cell.push(' '),
            c => cell.push(c),
        }
    }
    None
}

fn split_cells(line: &str) -> Vec<String> {
    let clean = |s: &str| {
        s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\u{feff}' | '\u{200b}')).to_string()
    };
    for sep in ['\t', ';', ','] {
        if line.contains(sep) {
            return line.split(sep).map(clean).collect();
        }
    }
    // Boşlukla ayrılmış: "10.0.0.1 Ana Sunucu" ya da "SRV01 10.0.0.1"
    let words: Vec<&str> = line.split_whitespace().collect();
    if let Some(i) = words.iter().position(|w| parse_ip(w).is_some()) {
        let name: Vec<&str> = words.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, w)| *w).collect();
        return vec![name.join(" "), words[i].to_string()];
    }
    vec![clean(line)]
}

fn ips_in(cell: &str) -> Vec<Ipv4Addr> {
    words_in(cell).filter_map(parse_ip).collect()
}

fn words_in(cell: &str) -> impl Iterator<Item = &str> {
    cell.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')')).filter(|w| !w.is_empty())
}

/// `10.0.0.1`, `010.000.000.001`, `10.0.0.1/24` ve `10.0.0.1:443` biçimlerini kabul eder.
fn parse_ip(s: &str) -> Option<Ipv4Addr> {
    let s = s.split(['/', ':']).next()?;
    let mut octets = [0u8; 4];
    let mut parts = s.split('.');
    for o in &mut octets {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *o = p.parse().ok()?;
    }
    // 224 ve üzeri: multicast, broadcast, alt ağ maskeleri. 0.x: geçersiz hedef.
    (parts.next().is_none() && (1..224).contains(&octets[0])).then(|| octets.into())
}

/// Bir yazının içindeki cihaz adresleri: "sunucu (10.0.0.1)", "10.0.0.1 / 10.0.0.2". Ağ adresi
/// (10.0.0.0/24), ağ maskesi (255.255.255.0) ve "v1.2.3.4" sayılmaz; "10.0.0.5/24" sayılır.
pub fn device_ips(s: &str) -> Vec<Ipv4Addr> {
    let b = s.as_bytes();
    let letter = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_');
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let from = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        if from > 0 && (letter(from - 1) || b[from - 1] == b'.') || letter(i) {
            continue;
        }
        let Some(ip) = parse_ip(s[from..i].trim_end_matches('.')) else { continue };
        if b.get(i) == Some(&b'/') {
            let digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            if let Ok(prefix) = s[i + 1..i + 1 + digits].parse::<u8>() {
                i += 1 + digits;
                if prefix < 31 && u32::from(ip) & !mask(prefix) == 0 {
                    continue;
                }
            }
        }
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

pub fn is_name_heading(s: &str) -> bool {
    const NAMES: &[&str] = &["host", "hostname", "host name", "host adi", "ad", "adi", "isim", "cihaz", "cihaz adi", "name", "device", "device name", "server", "server name", "sunucu", "sunucu adi", "bilgisayar", "bilgisayar adi", "computer", "computer name"];
    NAMES.contains(&normalize(s).as_str())
}

/// Satırdan satıra ortak olan, cihazın kendisi olmayan adreslerin başlığı
pub fn is_shared_heading(s: &str) -> bool {
    const SHARED: &[&str] = &["gateway", "default gateway", "gw", "ag gecidi", "varsayilan ag gecidi", "dns", "dns 1", "dns 2", "dns1", "dns2", "subnet", "subnet mask", "netmask", "mask", "maske", "alt ag maskesi"];
    SHARED.contains(&normalize(s).as_str())
}

fn is_number(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

fn looks_like_ip(s: &str) -> bool {
    s.contains('.') && s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'/' | b':'))
}

fn is_hostname(s: &str) -> bool {
    s.len() <= 253
        && s.bytes().any(|b| b.is_ascii_alphanumeric())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(String, String)> {
        let p = parse(text);
        assert_eq!(p.skipped, Vec::<String>::new());
        p.entries.into_iter().map(|e| (e.name, e.ip.map(|i| i.to_string()).unwrap_or_default())).collect()
    }
    fn want(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn excel_two_columns() {
        assert_eq!(pairs("SRV01\t10.0.0.1\r\nSRV02\t10.0.0.2\r\n"), want(&[("SRV01", "10.0.0.1"), ("SRV02", "10.0.0.2")]));
    }

    #[test]
    fn reversed_columns_and_other_separators() {
        for t in ["10.0.0.1\tSRV01", "SRV01,10.0.0.1", "SRV01;10.0.0.1", "SRV01, 10.0.0.1", "SRV01 10.0.0.1", "10.0.0.1 SRV01", "\u{a0}SRV01\u{a0}\t 10.0.0.1 "] {
            assert_eq!(pairs(t), want(&[("SRV01", "10.0.0.1")]), "{t:?}");
        }
    }

    #[test]
    fn single_column() {
        assert_eq!(pairs("10.0.0.1\nsrv02.example.com\n\n"), want(&[("", "10.0.0.1"), ("srv02.example.com", "")]));
    }

    #[test]
    fn header_is_skipped_and_picks_columns() {
        assert_eq!(pairs("Hostname\tIP\nSRV01\t10.0.0.1"), want(&[("SRV01", "10.0.0.1")]));
        assert_eq!(pairs("SUNUCU ADI\tİP ADRESİ\nSRV01\t10.0.0.1"), want(&[("SRV01", "10.0.0.1")]));
        assert_eq!(
            pairs("Gateway\tLokasyon\tHostname\tIP Address\n10.0.0.254\tMerkez\tSRV01\t10.0.0.1"),
            want(&[("SRV01", "10.0.0.1")])
        );
        assert_eq!(pairs("server\nclient"), want(&[("server", ""), ("client", "")]));
    }

    #[test]
    fn row_numbers_and_masks_are_ignored() {
        assert_eq!(pairs("1\tSRV01\t255.255.255.0\t10.0.0.1"), want(&[("SRV01", "10.0.0.1")]));
    }

    #[test]
    fn numeric_hostname_is_kept() {
        assert_eq!(pairs("00123\t10.0.0.1"), want(&[("00123", "10.0.0.1")]));
    }

    #[test]
    fn ip_notations() {
        assert_eq!(
            pairs("a\t10.0.0.1/24\nb\t10.0.0.2:443\nc\t010.000.000.003"),
            want(&[("a", "10.0.0.1"), ("b", "10.0.0.2"), ("c", "10.0.0.3")])
        );
    }

    #[test]
    fn multi_line_cell_gives_one_entry_per_ip() {
        assert_eq!(pairs("SRV01\t\"10.0.0.1\n10.0.0.2\"\nSRV02\t10.0.0.3"), want(&[("SRV01", "10.0.0.1"), ("SRV01", "10.0.0.2"), ("SRV02", "10.0.0.3")]));
    }

    #[test]
    fn stray_quote_does_not_swallow_lines() {
        assert_eq!(pairs("\"SRV01\t10.0.0.1\nSRV02\t10.0.0.2"), want(&[("\"SRV01", "10.0.0.1"), ("SRV02", "10.0.0.2")]));
    }

    #[test]
    fn missing_ip_falls_back_to_hostname() {
        assert_eq!(pairs("SRV01\t"), want(&[("SRV01", "")]));
    }

    #[test]
    fn typed_line() {
        let typed = |t| parse_typed(t).entries.into_iter().map(|e| (e.name, e.ip.map(|i| i.to_string()).unwrap_or_default())).collect::<Vec<_>>();
        assert_eq!(typed("10.0.0.1"), want(&[("", "10.0.0.1")]));
        assert_eq!(typed(" SRV01 10.0.0.1 "), want(&[("SRV01", "10.0.0.1")]));
        assert_eq!(typed("srv01.example.com"), want(&[("srv01.example.com", "")]));
        assert_eq!(typed("10.0.0.1, 10.0.0.2 10.0.0.3"), want(&[("", "10.0.0.1"), ("", "10.0.0.2"), ("", "10.0.0.3")]));
        assert_eq!(parse_typed("10.0.0.300").skipped, ["10.0.0.300"]);
    }

    #[test]
    fn subnets_expand() {
        let ips = |p: Parsed| p.entries.iter().map(|e| e.ip.unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ips(parse_typed("10.0.0.0/30")), ["10.0.0.1", "10.0.0.2"]);
        for t in ["10.0.0.0/24", "10.0.0.57/24", "10.0.0.0 255.255.255.0", "10.0.0.57 255.255.255.0"] {
            let v = ips(parse_typed(t));
            assert_eq!((v.len(), v[0].as_str(), v[253].as_str()), (254, "10.0.0.1", "10.0.0.254"), "{t}");
        }
        assert_eq!(ips(parse_typed("10.0.0.0/30, 10.0.1.0/30")).len(), 4);
        assert_eq!(ips(parse_typed("10.0.0.0/20")).len(), 4094);
        assert_eq!(ips(parse_typed("10.0.0.5/32")), ["10.0.0.5"]);
        // Excel'de: ağ adresi açılır, sunucu adresi açılmaz
        let p = parse("VLAN10\t10.0.10.0/29\nSRV01\t10.0.0.5/24");
        assert_eq!((p.entries.len(), p.entries[0].name.as_str(), p.entries[6].name.as_str()), (7, "VLAN10", "SRV01"));
    }

    #[test]
    fn huge_subnet_is_refused() {
        let p = parse_typed("10.0.0.0/8");
        assert_eq!(p.entries, []);
        assert_eq!(p.skipped, ["10.0.0.0/8 (subnet en fazla /20 olabilir)"]);
    }

    #[test]
    fn addresses_inside_text() {
        let found = |s| device_ips(s).iter().map(ToString::to_string).collect::<Vec<_>>().join("|");
        assert_eq!(found("sunucu (10.0.0.1), yedek 10.0.0.2."), "10.0.0.1|10.0.0.2");
        assert_eq!(found("10.0.0.5/24"), "10.0.0.5");
        assert_eq!(found("10.0.0.0/24 255.255.255.0 v1.2.3.4 1.2.3.4.5 10.0.0.300 0.0.0.0"), "");
        assert_eq!(found("http://10.0.0.7:8080/a çğ10.0.0.8 10.0.0.9/"), "10.0.0.7|10.0.0.8|10.0.0.9");
        assert!(is_shared_heading("Ağ Geçidi") && is_name_heading("SUNUCU ADI"));
    }

    #[test]
    fn bad_rows_are_reported() {
        let p = parse("SRV01\t10.0.0.300\nbu bir not\nSRV02\t10.0.0.2");
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.skipped, ["SRV01 10.0.0.300", "bu bir not"]);
    }
}
