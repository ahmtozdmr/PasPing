//! İçe aktarılan bir Excel dosyası (.xlsx, .xlsm): hücrelerindeki IP adresleri bulunur, sonuçlar
//! aynı dosyanın kopyasında o hücrelerin zemin rengi olur. Dosyanın geri kalanı olduğu gibi kalır;
//! yalnız boyanan hücrelerin biçim numarası ve styles.xml'e eklenen yeni biçimler değişir.

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;

use crate::parse::{Entry, device_ips, is_name_heading, is_shared_heading};
use crate::zip::Reader;

/// Kötüden iyiye değil, iyiden kötüye sıralı: birden çok IP'li hücre en kötüsünün rengini alır.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fill {
    Green,
    Amber,
    Red,
}

const FILLS: [(Fill, &str); 3] = [(Fill::Green, "FF92D050"), (Fill::Amber, "FFFFC000"), (Fill::Red, "FFFF7C80")];

/// IP'si olan bir hücre
struct Mark {
    /// Hücrenin açılış etiketinin yeri
    from: usize,
    ips: Vec<Ipv4Addr>,
    /// `Workbook::columns` içindeki yeri
    column: usize,
    /// Satırın `Page::names` içindeki yeri
    row: usize,
}

struct Page {
    part: String,
    marks: Vec<Mark>,
    /// IP'li satırların `<row>` yerleri ve cihaz adları
    rows: Vec<usize>,
    names: Vec<String>,
}

/// IP bulunan bir sütun
pub struct IpColumn {
    /// "E", başlığı varsa "C: Birincil IP", birden çok sayfa varsa "Şubeler / C"
    pub label: String,
    pub first: Ipv4Addr,
    pub cells: usize,
    /// Pinglenip boyanacak mı?
    pub on: bool,
    heading: String,
    seen: HashSet<Ipv4Addr>,
}

impl IpColumn {
    pub fn different(&self) -> usize {
        self.seen.len()
    }

    /// Gateway ve DNS gibi: adresleri satırdan satıra tekrar eder ya da başlığı öyle der.
    fn is_shared(&self) -> bool {
        is_shared_heading(&self.heading) || self.cells >= 3 && self.different() * 2 <= self.cells
    }
}

pub struct Workbook {
    pub columns: Vec<IpColumn>,
    zip: Reader,
    pages: Vec<Page>,
    shared: Vec<String>,
    styles: String,
}

pub struct Painted {
    pub data: Vec<u8>,
    pub green: usize,
    pub amber: usize,
    pub red: usize,
    /// Sonucu olmayan hücreler
    pub blank: usize,
}

const NOT_EXCEL: &str = "Bu bir Excel (.xlsx) dosyası değil ya da bozuk.";

impl Workbook {
    /// Okunamıyorsa nedenini döner.
    pub fn open(data: Vec<u8>) -> Result<Self, &'static str> {
        if data.starts_with(b"\xD0\xCF\x11\xE0") {
            return Err("Bu dosya eski Excel biçiminde ya da parolalı. Excel'de parolasız .xlsx olarak kaydedin.");
        }
        let zip = Reader::open(data).ok_or(NOT_EXCEL)?;
        let mut book = Self { columns: Vec::new(), zip, pages: Vec::new(), shared: Vec::new(), styles: String::new() };
        book.read()?;
        Ok(book)
    }

    fn read(&mut self) -> Result<(), &'static str> {
        let types = self.zip.text("[Content_Types].xml").ok_or(NOT_EXCEL)?;
        let mut sheets = Vec::new();
        for t in tags(&types).filter(|t| t.opens("Override")) {
            let kind = attribute(t.text, "ContentType").unwrap_or_default();
            let name = attribute(t.text, "PartName").unwrap_or_default().trim_start_matches('/');
            if kind.ends_with(".worksheet+xml") {
                sheets.push(name.to_string());
            } else if kind.ends_with(".sharedStrings+xml") {
                self.shared = read_shared(&self.zip.text(name).ok_or("Dosyadaki yazılar okunamadı; dosya bozuk olabilir.")?);
            } else if kind.ends_with(".styles+xml") {
                self.styles = name.to_string();
            }
        }
        if sheets.is_empty() {
            return Err("Dosyada çalışma sayfası bulunamadı.");
        }
        let titles = self.sheet_titles();
        for name in &sheets {
            let xml = self.zip.text(name).ok_or("Bir çalışma sayfası okunamadı; dosya bozuk olabilir.")?;
            let title = if sheets.len() > 1 { format!("{} / ", titles.get(name).unwrap_or(name)) } else { String::new() };
            let page = self.read_sheet(name, &xml, &title);
            if !page.marks.is_empty() {
                self.pages.push(page);
            }
        }
        // Bütün sütunlar tekrar ediyorsa ayırt edilecek bir şey yoktur.
        if !self.columns.iter().all(IpColumn::is_shared) {
            self.columns.iter_mut().for_each(|c| c.on = !c.is_shared());
        }
        Ok(())
    }

    /// Sayfa dosyası -> sekmedeki adı
    fn sheet_titles(&self) -> HashMap<String, String> {
        let book = self.zip.text("xl/workbook.xml").unwrap_or_default();
        let ids: HashMap<&str, String> = tags(&book)
            .filter(|t| t.opens("sheet"))
            .filter_map(|t| Some((attribute(t.text, "r:id")?, plain(attribute(t.text, "name")?))))
            .collect();
        let links = self.zip.text("xl/_rels/workbook.xml.rels").unwrap_or_default();
        tags(&links)
            .filter(|t| t.opens("Relationship"))
            .filter_map(|t| {
                let title = ids.get(attribute(t.text, "Id")?)?;
                let target = attribute(t.text, "Target")?;
                let part = target.strip_prefix('/').map_or_else(|| format!("xl/{target}"), str::to_string);
                Some((part, title.clone()))
            })
            .collect()
    }

    fn read_sheet(&mut self, part: &str, xml: &str, title: &str) -> Page {
        let mut page = Page { part: part.into(), marks: Vec::new(), rows: Vec::new(), names: Vec::new() };
        // IP'li satırların yazıları: (sütun, yazı)
        let mut texts: Vec<Vec<(String, String)>> = Vec::new();
        let mut words: Vec<(String, String)> = Vec::new();
        // Ad başlığının sütunu ("Hostname", "Cihaz"...)
        let mut heading = None;
        // Sütunun son yazısı: ilk IP'ye gelince başlığıdır.
        let mut above: HashMap<String, String> = HashMap::new();
        let mut known: HashMap<String, usize> = HashMap::new();
        let (mut row, mut any, mut at) = (0, false, 0);

        while let Some(t) = next_tag(xml, at) {
            at = t.upto;
            if t.opens("row") {
                (row, any) = (t.from, false);
                words.clear();
            } else if t.closes("row") {
                if any {
                    page.rows.push(row);
                    texts.push(std::mem::take(&mut words));
                } else {
                    if heading.is_none() {
                        heading = words.iter().find(|w| is_name_heading(&w.1)).map(|w| w.0.clone());
                    }
                    above.extend(words.drain(..));
                }
            } else if t.opens("c") && !t.empty {
                let (text, end) = self.cell_text(xml, t.text, at);
                at = end;
                if text.is_empty() {
                    continue;
                }
                let place = attribute(t.text, "r").unwrap_or_default().trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
                let ips = device_ips(&text);
                let Some(&first) = ips.first() else {
                    words.push((place, text));
                    continue;
                };
                any = true;
                let column = *known.entry(place.clone()).or_insert_with(|| {
                    let heading = above.get(&place).cloned().unwrap_or_default();
                    let label = format!("{title}{place}{}{heading}", if heading.is_empty() { "" } else { ": " });
                    self.columns.push(IpColumn { label, first, cells: 0, on: true, heading, seen: HashSet::new() });
                    self.columns.len() - 1
                });
                self.columns[column].cells += 1;
                self.columns[column].seen.extend(&ips);
                page.marks.push(Mark { from: t.from, ips, column, row: page.rows.len() });
            }
        }
        // Kapanmamış son satırın adı ve yeri yoktur.
        page.marks.retain(|m| m.row < page.rows.len());
        let names = heading.or_else(|| name_column(&texts));
        page.names = texts
            .iter()
            .map(|r| r.iter().find(|w| Some(&w.0) == names.as_ref()).map(|w| w.1.clone()).unwrap_or_default())
            .collect();
        page
    }

    /// Hücrenin yazısı ve `</c>` etiketinin yeri. Sayı ve tarih hücreleri boş döner.
    fn cell_text(&self, xml: &str, tag: &str, mut at: usize) -> (String, usize) {
        let mut text = String::new();
        while let Some(inner) = next_tag(xml, at).filter(|t| !t.closes("c")) {
            at = inner.upto;
            if inner.opens("v") && !inner.empty {
                let Some(stop) = next_tag(xml, at) else { break };
                let raw = &xml[at..stop.from];
                text = match attribute(tag, "t") {
                    Some("s") => raw.trim().parse().ok().and_then(|i: usize| self.shared.get(i)).cloned().unwrap_or_default(),
                    Some("str") => plain(raw),
                    _ => String::new(),
                };
                at = stop.upto;
            } else if inner.opens("is") && !inner.empty {
                let stop = tags_from(xml, at).find(|t| t.closes("is")).map_or(xml.len(), |t| t.from);
                text = text_in(&xml[at..stop]);
                at = stop;
            }
        }
        (text.trim().to_string(), at)
    }

    /// IP'ler, dosyadaki sırayla, her biri bir kez; yalnız seçili sütunlardan
    pub fn entries(&self) -> Vec<Entry> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for page in &self.pages {
            for m in page.marks.iter().filter(|m| self.columns[m.column].on) {
                for &ip in m.ips.iter().filter(|ip| seen.insert(**ip)) {
                    out.push(Entry { name: page.names[m.row].clone(), ip: Some(ip) });
                }
            }
        }
        out
    }

    /// `results` içinde olmayan IP'lerin sonucu yoktur. `clear`: IP'li satırlardaki eski zemin
    /// renkleri silinir, başlık satırları kalır.
    pub fn painted(&self, results: &HashMap<Ipv4Addr, Fill>, clear: bool) -> Option<Painted> {
        let css = self.zip.text(&self.styles)?;
        let formats = formats(&css);
        if formats.is_empty() || !tags(&css).any(|t| t.closes("fills")) {
            return None;
        }
        let filled: Vec<bool> = formats.iter().map(|f| attribute(f, "fillId").is_some_and(|id| id != "0")).collect();
        let mut done = Painted { data: Vec::new(), green: 0, amber: 0, red: 0, blank: 0 };
        // (eski biçim, zemin) -> yeni biçimin sırası
        let mut wanted: HashMap<(usize, Option<Fill>), usize> = HashMap::new();
        let mut order = Vec::new();
        let mut changed = Vec::new();

        for page in &self.pages {
            let xml = self.zip.text(&page.part)?;
            let mut cells = HashMap::new();
            for m in page.marks.iter().filter(|m| self.columns[m.column].on) {
                let worst = m.ips.iter().filter_map(|ip| results.get(ip)).max().copied();
                // Bazı IP'lerin sonucu yoksa hücre yeşil sayılmaz.
                let missing = m.ips.iter().any(|ip| !results.contains_key(ip));
                let color = worst.filter(|w| *w != Fill::Green || !missing);
                match color {
                    Some(Fill::Green) => done.green += 1,
                    Some(Fill::Amber) => done.amber += 1,
                    Some(Fill::Red) => done.red += 1,
                    None => done.blank += 1,
                }
                cells.extend(color.map(|c| (m.from, c)));
            }
            let mut out = String::with_capacity(xml.len() + xml.len() / 8);
            let mut copied = 0;
            for &row in &page.rows {
                for t in tags_from(&xml, row).take_while(|t| !t.closes("row")).filter(|t| t.opens("c") || t.opens("row")) {
                    let style = attribute(t.text, "s").and_then(|s| s.parse().ok()).unwrap_or(0);
                    let color = cells.get(&t.from).copied();
                    if color.is_none() && !(clear && filled.get(style) == Some(&true)) {
                        continue;
                    }
                    let id = *wanted.entry((style, color)).or_insert_with(|| {
                        order.push((style, color));
                        formats.len() + order.len() - 1
                    });
                    out += &xml[copied..t.from];
                    out += &with_attribute(t.text, "s", &id.to_string());
                    copied = t.upto;
                }
            }
            out += &xml[copied..];
            changed.push((page.part.clone(), out));
        }
        changed.push((self.styles.clone(), with_styles(&css, &formats, &order)));
        done.data = self.zip.with(&changed);
        Some(done)
    }
}

/// Başlık yoksa adlar, yazıları birbirinden en farklı olan sütundadır; eşitse ilki.
fn name_column(texts: &[Vec<(String, String)>]) -> Option<String> {
    let mut columns: Vec<(&str, HashSet<&str>)> = Vec::new();
    for (place, text) in texts.iter().flatten() {
        match columns.iter_mut().find(|c| c.0 == place) {
            Some(c) => _ = c.1.insert(text),
            None => columns.push((place, HashSet::from([text.as_str()]))),
        }
    }
    let most = columns.iter().map(|c| c.1.len()).max()?;
    columns.iter().find(|c| c.1.len() == most).map(|c| c.0.to_string())
}

/// XML'de bir etiket: ön eksiz adı, "<" ve ">" sonrası yerleri, kendisi
struct Tag<'a> {
    name: &'a str,
    text: &'a str,
    from: usize,
    upto: usize,
    closing: bool,
    empty: bool,
}

impl Tag<'_> {
    fn opens(&self, name: &str) -> bool {
        !self.closing && self.name == name
    }

    fn closes(&self, name: &str) -> bool {
        self.closing && self.name == name
    }
}

fn tags(s: &str) -> impl Iterator<Item = Tag<'_>> {
    tags_from(s, 0)
}

fn tags_from(s: &str, mut at: usize) -> impl Iterator<Item = Tag<'_>> {
    std::iter::from_fn(move || {
        let t = next_tag(s, at)?;
        at = t.upto;
        Some(t)
    })
}

/// `at` ya da sonrasındaki ilk etiket. Açıklama, CDATA ve <?...?> atlanır.
fn next_tag(s: &str, mut at: usize) -> Option<Tag<'_>> {
    let from = loop {
        let from = at + s.get(at..)?.find('<')?;
        let rest = &s[from..];
        let ending = match rest.as_bytes().get(1)? {
            b'?' => "?>",
            b'!' if rest.starts_with("<![CDATA[") => "]]>",
            b'!' if rest.starts_with("<!--") => "-->",
            b'!' => ">",
            _ => break from,
        };
        at = from + rest.find(ending)? + ending.len();
    };
    let mut quote = 0;
    let end = s.as_bytes()[from..].iter().position(|&b| {
        match b {
            b'"' | b'\'' if quote == 0 => quote = b,
            _ if b == quote => quote = 0,
            _ => return b == b'>' && quote == 0,
        }
        false
    })?;
    let upto = from + end + 1;
    let text = &s[from..upto];
    let inner = &text[1..end];
    let closing = inner.starts_with('/');
    let name = inner.trim_start_matches('/').split([' ', '\t', '\r', '\n', '/']).next()?;
    let name = name.rsplit(':').next()?;
    Some(Tag { name, text, from, upto, closing, empty: inner.ends_with('/') })
}

/// Etikette özelliğin değerinin yeri
fn attribute_at(tag: &str, name: &str) -> Option<(usize, usize)> {
    let mut at = tag.find(|c: char| c.is_ascii_whitespace())?;
    loop {
        let equals = at + tag[at..].find('=')?;
        let key = tag[at..equals].trim();
        let open = equals + tag[equals..].find(['"', '\''])?;
        let from = open + 1;
        let upto = from + tag[from..].find(tag[open..].chars().next()?)?;
        if key == name {
            return Some((from, upto));
        }
        at = upto + 1;
    }
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    attribute_at(tag, name).map(|(from, upto)| &tag[from..upto])
}

fn with_attribute(tag: &str, name: &str, value: &str) -> String {
    if let Some((from, upto)) = attribute_at(tag, name) {
        return format!("{}{value}{}", &tag[..from], &tag[upto..]);
    }
    let at = tag.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(tag.len());
    let at = if tag[..at].ends_with('/') { at - 1 } else { at };
    format!("{} {name}=\"{value}\"{}", &tag[..at], &tag[at..])
}

/// "&amp;" gibi kaçışları çözer.
fn plain(s: &str) -> String {
    let mut parts = s.split('&');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let Some((name, rest)) = part.split_once(';') else {
            out.push('&');
            out += part;
            continue;
        };
        let code = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => match (name.strip_prefix("#x"), name.strip_prefix('#')) {
                (Some(hex), _) => u32::from_str_radix(hex, 16).ok(),
                (_, Some(n)) => n.parse().ok(),
                _ => None,
            }
            .and_then(char::from_u32),
        };
        out.extend(code);
        out += rest;
    }
    out
}

/// `<si>` ya da `<is>` içindeki yazı: biçimli parçalar birleşir, okunuş notları (rPh) atlanır.
fn text_in(s: &str) -> String {
    let (mut out, mut skip, mut start) = (String::new(), false, None);
    for t in tags(s) {
        match t.name {
            "rPh" => skip = !t.closing && !t.empty,
            "t" if t.closing => {
                if let Some(from) = start.take() {
                    out += &plain(&s[from..t.from]);
                }
            }
            "t" if !t.empty && !skip => start = Some(t.upto),
            _ => {}
        }
    }
    out
}

fn read_shared(xml: &str) -> Vec<String> {
    let (mut out, mut from) = (Vec::new(), 0);
    for t in tags(xml).filter(|t| t.name == "si") {
        if t.closing {
            out.push(text_in(&xml[from..t.from]));
        } else if t.empty {
            out.push(String::new());
        }
        from = t.upto;
    }
    out
}

/// cellXfs'in biçimleri; `<xf>` içindeki hizalama ve koruma dahil
fn formats(css: &str) -> Vec<&str> {
    let (mut out, mut from) = (Vec::new(), 0);
    let inside = tags(css).skip_while(|t| !t.opens("cellXfs")).skip(1).take_while(|t| !t.closes("cellXfs"));
    for t in inside.filter(|t| t.name == "xf") {
        if !t.closing {
            from = t.from;
        }
        if t.closing || t.empty {
            out.push(&css[from..t.upto]);
        }
    }
    out
}

/// Üç yeni zemin ve her (biçim, renk) için eski biçimin o zeminli kopyası
fn with_styles(css: &str, formats: &[&str], order: &[(usize, Option<Fill>)]) -> String {
    let fills = tags(css).skip_while(|t| !t.opens("fills")).take_while(|t| !t.closes("fills")).filter(|t| t.opens("fill")).count();
    let mut out = String::with_capacity(css.len() + 1024);
    let mut copied = 0;
    for t in tags(css).filter(|t| t.name == "fills" || t.name == "cellXfs") {
        out += &css[copied..t.from];
        copied = t.upto;
        if !t.closing {
            let count = if t.name == "fills" { fills + FILLS.len() } else { formats.len() + order.len() };
            match attribute(t.text, "count") {
                Some(_) => out += &with_attribute(t.text, "count", &count.to_string()),
                None => out += t.text,
            }
            continue;
        }
        if t.name == "fills" {
            // Etiketlerin ön eki dosyadakiyle aynı olmalı: "</x:fills>" -> "x:"
            let x = &t.text[2..t.text.find("fills").unwrap_or(2)];
            for (_, color) in FILLS {
                out += &format!("<{x}fill><{x}patternFill patternType=\"solid\"><{x}fgColor rgb=\"{color}\"/><{x}bgColor indexed=\"64\"/></{x}patternFill></{x}fill>");
            }
        } else {
            for (style, color) in order {
                let old = formats.get(*style).unwrap_or(&formats[0]);
                let head = next_tag(old, 0).map_or(old.len(), |t| t.upto);
                let fill = color.map_or(0, |c| fills + c as usize);
                let tag = with_attribute(&old[..head], "fillId", &fill.to_string());
                out += &with_attribute(&tag, "applyFill", "1");
                out += &old[head..];
            }
        }
        out += t.text;
    }
    out + &css[copied..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::Writer;

    fn book(sheet: &str) -> Vec<u8> {
        let mut w = Writer::default();
        w.add("[Content_Types].xml", r#"<?xml version="1.0"?><Types><Override PartName="/xl/s.xml" ContentType="x.worksheet+xml"/><Override PartName="/xl/st.xml" ContentType="x.styles+xml"/></Types>"#);
        w.add("xl/s.xml", sheet);
        w.add("xl/st.xml", r#"<styleSheet><fills count="2"><fill/><fill/></fills><cellXfs count="1"><xf fillId="0"/></cellXfs></styleSheet>"#);
        w.finish()
    }

    const SHEET: &str = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Ad</t></is></c><c r="B1" t="inlineStr"><is><t>IP</t></is></c></row><!-- <row> --><row r="2"><c r="A2" t="inlineStr"><is><r><t>a &amp; </t></r><r><t>b</t></r></is></c><c r="B2" t="str"><f>"&lt;"</f><v>10.0.0.1</v></c></row></sheetData>"#;

    #[test]
    fn reads_and_paints() {
        let b = Workbook::open(book(SHEET)).unwrap();
        assert_eq!((b.columns.len(), b.columns[0].label.as_str()), (1, "B: IP"));
        let e = b.entries();
        assert_eq!((e.len(), e[0].name.as_str(), e[0].ip.unwrap().to_string().as_str()), (1, "a & b", "10.0.0.1"));
        let p = b.painted(&HashMap::from([(e[0].ip.unwrap(), Fill::Red)]), false).unwrap();
        let z = Reader::open(p.data).unwrap();
        assert_eq!(z.text("xl/s.xml").unwrap(), SHEET.replace(r#"<c r="B2" t="str">"#, r#"<c s="1" r="B2" t="str">"#));
        assert!(z.text("xl/st.xml").unwrap().contains(r#"<cellXfs count="2"><xf fillId="0"/><xf applyFill="1" fillId="4"/></cellXfs>"#));
    }

    /// Yarım kalmış ya da bozulmuş XML programı düşürmemeli.
    #[test]
    fn damaged_xml_never_panics() {
        let ip = HashMap::from([(Ipv4Addr::new(10, 0, 0, 1), Fill::Green)]);
        let try_sheet = |xml: &str| {
            if let Ok(b) = Workbook::open(book(xml)) {
                b.entries();
                b.painted(&ip, true);
            }
        };
        for i in 0..SHEET.len() {
            try_sheet(&SHEET[..i]);
            try_sheet(&SHEET[i..]);
            for c in ["<", ">", "\"", "/", "=", "ş", "<!", "&"] {
                try_sheet(&format!("{}{c}{}", &SHEET[..i], &SHEET[i + 1..]));
            }
        }
    }

    #[test]
    fn other_files_are_refused() {
        for d in [b"".as_slice(), b"10.0.0.1", b"\xD0\xCF\x11\xE0eski"] {
            assert!(Workbook::open(d.to_vec()).is_err());
        }
    }
}
