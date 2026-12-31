//! Ayarlar programın yanındaki PasPing.ini dosyasında tutulur (portable).

use std::path::PathBuf;

use crate::ports::{self, Port};

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub interval: u32,
    pub timeout: u32,
    pub check_ports: bool,
    /// Açılışta yeni sürüme bakılsın mı?
    pub check_updates: bool,
    /// Görünen sütunların anahtarı ve genişliği, ekrandaki sırayla. Boşsa varsayılan.
    pub columns: Vec<(String, i32)>,
    pub ports: Vec<Port>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { interval: 5, timeout: 1000, check_ports: true, check_updates: true, columns: Vec::new(), ports: ports::standard() }
    }
}

fn path(name: &str) -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name(name))
}

impl Settings {
    pub fn load() -> Self {
        // Programın adı 0.4'e kadar PingView'dı; o ayarlar da okunur.
        let read = |name| std::fs::read_to_string(path(name)?).ok();
        read("PasPing.ini").or_else(|| read("PingView.ini")).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> bool {
        path("PasPing.ini").is_some_and(|p| std::fs::write(p, self.format()).is_ok())
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        let mut ports = Vec::new();
        let mut has_ports = false;
        for line in text.lines() {
            let Some((key, value)) = line.trim_start_matches('\u{feff}').split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "interval" => s.interval = value.parse().unwrap_or(s.interval).clamp(1, 3600),
                "timeout" => s.timeout = value.parse().unwrap_or(s.timeout).clamp(50, 10_000),
                "check_ports" => s.check_ports = value != "0",
                "check_updates" => s.check_updates = value != "0",
                "column" => {
                    if let Some((name, width)) = value.split_once('|')
                        && let Ok(width) = width.parse::<i32>()
                    {
                        s.columns.push((name.into(), width.clamp(20, 2000)));
                    }
                }
                "ports" => has_ports = true,
                "port" => {
                    let mut f = value.splitn(3, '|');
                    if let (Some(on), Some(port), Some(name)) = (f.next(), f.next().and_then(|p| p.parse().ok()), f.next()) {
                        ports::merge(&mut ports, vec![Port { name: name.into(), port, enabled: on == "1" }]);
                    }
                }
                _ => {}
            }
        }
        if has_ports {
            s.ports = ports;
        }
        s
    }

    fn format(&self) -> String {
        let mut out = format!("interval={}\r\ntimeout={}\r\ncheck_ports={}\r\ncheck_updates={}\r\n", self.interval, self.timeout, u8::from(self.check_ports), u8::from(self.check_updates));
        for (name, width) in &self.columns {
            out += &format!("column={name}|{width}\r\n");
        }
        out += &format!("ports={}\r\n", self.ports.len());
        for p in &self.ports {
            out += &format!("port={}|{}|{}\r\n", u8::from(p.enabled), p.port, p.name);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings { interval: 9, timeout: 300, check_ports: false, check_updates: false, columns: vec![("ip".into(), 100), ("name".into(), 80)], ..Default::default() };
        ports::merge(&mut s.ports, ports::parse("activemq: 61616").unwrap());
        s.ports[0].enabled = false;
        assert_eq!(Settings::parse(&s.format()), s);
        s.ports.clear();
        assert_eq!(Settings::parse(&s.format()), s);
    }

    #[test]
    fn damaged_file_falls_back() {
        assert_eq!(Settings::parse("interval=abc\nport=x\n???\ncolumn=ip"), Settings::default());
    }
}
