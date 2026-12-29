//! Kontrol edilecek TCP portları: standart liste ve "activemq: 61616" biçimindeki özel portlar.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub port: u16,
    pub enabled: bool,
}

const STANDARD: [(&str, u16); 20] = [
    ("FTP", 21),
    ("SSH", 22),
    ("Telnet", 23),
    ("SMTP", 25),
    ("DNS", 53),
    ("HTTP", 80),
    ("RPC", 135),
    ("NetBIOS", 139),
    ("LDAP", 389),
    ("HTTPS", 443),
    ("SMB", 445),
    ("MSSQL", 1433),
    ("Oracle", 1521),
    ("MySQL", 3306),
    ("RDP", 3389),
    ("PostgreSQL", 5432),
    ("VNC", 5900),
    ("WinRM", 5985),
    ("HTTP-Alt", 8080),
    ("HTTPS-Alt", 8443),
];

pub fn standard() -> Vec<Port> {
    STANDARD.iter().map(|&(name, port)| Port { name: name.into(), port, enabled: true }).collect()
}

/// "activemq: 61616", "activemq 61616", "61616" ya da virgülle ayrılmış birkaçı.
/// Anlaşılamayan ilk parça hata olarak döner.
pub fn parse(text: &str) -> Result<Vec<Port>, String> {
    let mut out = Vec::new();
    for part in text.split([',', ';', '\n', '\t']).map(str::trim).filter(|p| !p.is_empty()) {
        out.push(parse_one(part).ok_or_else(|| part.to_string())?);
    }
    Ok(out)
}

fn parse_one(s: &str) -> Option<Port> {
    let (name, number) = match s.rfind([':', ' ', '=']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => ("", s),
    };
    let port: u16 = number.trim().parse().ok().filter(|p| *p > 0)?;
    let name = name.trim_end_matches([':', '=', ' ']).trim().replace(['|', '\r'], " ");
    let known = STANDARD.iter().find(|(_, p)| *p == port).map(|(n, _)| (*n).to_string());
    let name = if name.is_empty() { known.unwrap_or_default() } else { name };
    Some(Port { name, port, enabled: true })
}

/// Aynı numara varsa adını günceller ve açar, yoksa ekler; numaraya göre sıralı tutar.
pub fn merge(list: &mut Vec<Port>, new: Vec<Port>) {
    for p in new {
        match list.iter_mut().find(|q| q.port == p.port) {
            Some(q) => *q = p,
            None => list.push(p),
        }
    }
    list.sort_by_key(|p| p.port);
}

/// "HTTPS 443, activemq 61616"
pub fn describe<'a>(list: &[Port], open: impl IntoIterator<Item = &'a u16>) -> String {
    let label = |port: &u16| match list.iter().find(|p| p.port == *port) {
        Some(p) if !p.name.is_empty() => format!("{} {port}", p.name),
        _ => port.to_string(),
    };
    open.into_iter().map(label).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(t: &str) -> (String, u16) {
        let p = parse(t).unwrap().remove(0);
        (p.name, p.port)
    }

    #[test]
    fn named_ports() {
        for t in ["activemq: 61616", "activemq:61616", "activemq 61616", " activemq : 61616 ", "activemq=61616"] {
            assert_eq!(one(t), ("activemq".into(), 61616), "{t:?}");
        }
        assert_eq!(one("Active MQ: 61616"), ("Active MQ".into(), 61616));
        assert_eq!(one("61616"), ("".into(), 61616));
        assert_eq!(one("443"), ("HTTPS".into(), 443));
        assert_eq!(parse("a:1, b:2").unwrap().len(), 2);
    }

    #[test]
    fn bad_ports() {
        for t in ["activemq", "x: 70000", "x: 0", "a:1, b"] {
            assert!(parse(t).is_err(), "{t:?}");
        }
    }

    #[test]
    fn merge_and_describe() {
        let mut l = standard();
        merge(&mut l, parse("activemq: 61616, web: 80").unwrap());
        assert_eq!(l.len(), STANDARD.len() + 1);
        assert_eq!(describe(&l, &[80, 443, 61616, 7]), "web 80, HTTPS 443, activemq 61616, 7");
    }
}
