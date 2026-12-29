//! Listenin Excel'e bozulmadan aktarılması: pano için HTML ve metin, dosya için xlsx ve csv.

use crate::engine::Stamp;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Text(String),
    Int(u32),
    /// Ekranda tek ondalıkla gösterilir.
    Decimal(f64),
    Time(Stamp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Good,
    Warn,
    Bad,
}

impl Tone {
    /// RRGGBB
    pub fn rgb(self) -> u32 {
        match self {
            Tone::Normal => 0x00_0000,
            Tone::Good => 0x0A_7A2F,
            Tone::Warn => 0xB4_5F06,
            Tone::Bad => 0xC8_0000,
        }
    }
}

pub struct Table {
    /// Başlık ve karakter cinsinden sütun genişliği
    pub columns: Vec<(String, f64)>,
    pub rows: Vec<(Tone, Vec<Value>)>,
}

impl Value {
    pub fn display(&self, decimal: &str) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Text(t) => t.clone(),
            Value::Int(n) => n.to_string(),
            Value::Decimal(v) => format!("{v:.1}").replace('.', decimal),
            Value::Time([y, mo, d, h, mi, s]) => format!("{d:02}.{mo:02}.{y} {h:02}:{mi:02}:{s:02}"),
        }
    }
}

impl Table {
    fn lines(&self, decimal: &str, join: &str, quote: impl Fn(String) -> String) -> String {
        let mut out = self.columns.iter().map(|c| quote(c.0.clone())).collect::<Vec<_>>().join(join) + "\r\n";
        for (_, row) in &self.rows {
            out += &row.iter().map(|v| quote(v.display(decimal))).collect::<Vec<_>>().join(join);
            out += "\r\n";
        }
        out
    }

    pub fn to_tsv(&self, decimal: &str) -> String {
        self.lines(decimal, "\t", |s| s.replace(['\t', '\r', '\n'], " "))
    }

    pub fn to_csv(&self, decimal: &str, sep: &str) -> Vec<u8> {
        let quote = |s: String| {
            if s.contains(sep) || s.contains(['"', '\r', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
        };
        // BOM, Excel'in Türkçe karakterleri doğru okuması için gerekir.
        [b"\xEF\xBB\xBF".as_slice(), self.lines(decimal, sep, quote).as_bytes()].concat()
    }

    /// Windows "HTML Format" pano verisi. Metin hücreleri "@" biçimiyle işaretlenir; böylece
    /// Excel hostname, IP veya port listesini sayı ya da tarihe çevirmez.
    pub fn to_clipboard_html(&self, decimal: &str) -> Vec<u8> {
        let mut table = String::from("<table border=1><tr>");
        for (title, _) in &self.columns {
            table += &format!("<th>{}</th>", escape(title));
        }
        table += "</tr>";
        for (tone, row) in &self.rows {
            table += &format!("<tr style=\"color:#{:06X}\">", tone.rgb());
            for v in row {
                let style = match v {
                    Value::Int(_) | Value::Decimal(_) => "",
                    _ => " style='mso-number-format:\"\\@\"'",
                };
                table += &format!("<td{style}>{}</td>", escape(&v.display(decimal)));
            }
            table += "</tr>";
        }
        table += "</table>";

        let before = "<html><head><meta charset=\"utf-8\"></head><body><!--StartFragment-->";
        let after = "<!--EndFragment--></body></html>";
        let header = |a: usize, b: usize, c: usize, d: usize| {
            format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n")
        };
        let start = header(0, 0, 0, 0).len();
        let fragment = start + before.len();
        let end = fragment + table.len();
        let mut out = header(start, end + after.len(), fragment, end) + before + &table + after;
        out.push('\0');
        out.into_bytes()
    }

    pub fn to_xlsx(&self) -> Vec<u8> {
        let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let pkg = "http://schemas.openxmlformats.org/package/2006";

        // Yazı tipleri: 0 normal, 1 başlık, 2.. tonlar. Hücre stilleri: 0 normal, 1 başlık,
        // sonra her ton için metin, tamsayı, ondalık, tarih.
        let tones = [Tone::Normal, Tone::Good, Tone::Warn, Tone::Bad];
        let mut fonts = String::from("<font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font>");
        let mut xfs = String::from("<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/>");
        for (i, t) in tones.iter().enumerate() {
            fonts += &format!("<font><sz val=\"11\"/><color rgb=\"FF{:06X}\"/><name val=\"Calibri\"/></font>", t.rgb());
            for fmt in [49, 1, 164, 165] {
                xfs += &format!("<xf numFmtId=\"{fmt}\" fontId=\"{}\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\"/>", i + 2);
            }
        }
        let styles = format!(
            "{head}<styleSheet xmlns=\"{main}\"><numFmts count=\"2\"><numFmt numFmtId=\"164\" formatCode=\"0.0\"/><numFmt numFmtId=\"165\" formatCode=\"dd\\.mm\\.yyyy\\ hh:mm:ss\"/></numFmts>\
             <fonts count=\"6\">{fonts}</fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
             <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
             <cellXfs count=\"18\">{xfs}</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"
        );

        let mut sheet = format!(
            "{head}<worksheet xmlns=\"{main}\"><sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews><cols>"
        );
        for (i, (_, width)) in self.columns.iter().enumerate() {
            sheet += &format!("<col min=\"{0}\" max=\"{0}\" width=\"{width:.1}\" customWidth=\"1\"/>", i + 1);
        }
        sheet += "</cols><sheetData><row r=\"1\">";
        let text = |at: &str, style: usize, t: &str| {
            format!("<c r=\"{at}\" s=\"{style}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", escape(t))
        };
        for (i, (title, _)) in self.columns.iter().enumerate() {
            sheet += &text(&format!("{}1", column_letter(i)), 1, title);
        }
        sheet += "</row>";
        for (r, (tone, row)) in self.rows.iter().enumerate() {
            let r = r + 2;
            let base = 2 + 4 * tones.iter().position(|t| t == tone).unwrap_or(0);
            sheet += &format!("<row r=\"{r}\">");
            for (c, v) in row.iter().enumerate() {
                let at = format!("{}{r}", column_letter(c));
                let number = |style: usize, n: String| format!("<c r=\"{at}\" s=\"{}\"><v>{n}</v></c>", base + style);
                sheet += &match v {
                    Value::Empty => String::new(),
                    Value::Text(t) => text(&at, base, t),
                    Value::Int(n) => number(1, n.to_string()),
                    Value::Decimal(n) => number(2, format!("{n:.3}")),
                    Value::Time(t) => number(3, format!("{:.8}", excel_date(*t))),
                };
            }
            sheet += "</row>";
        }
        let range = format!("A1:{}{}", column_letter(self.columns.len().max(1) - 1), self.rows.len() + 1);
        sheet += &format!("</sheetData><autoFilter ref=\"{range}\"/></worksheet>");

        zip(&[
            ("[Content_Types].xml", format!("{head}<Types xmlns=\"{pkg}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>")),
            ("_rels/.rels", format!("{head}<Relationships xmlns=\"{pkg}/relationships\"><Relationship Id=\"rId1\" Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
            ("xl/workbook.xml", format!("{head}<workbook xmlns=\"{main}\" xmlns:r=\"{rel}\"><sheets><sheet name=\"PingView\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>")),
            ("xl/_rels/workbook.xml.rels", format!("{head}<Relationships xmlns=\"{pkg}/relationships\"><Relationship Id=\"rId1\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{rel}/styles\" Target=\"styles.xml\"/></Relationships>")),
            ("xl/styles.xml", styles),
            ("xl/worksheets/sheet1.xml", sheet),
        ])
    }
}

/// XML/HTML için kaçış; XML'de yasak olan denetim karakterlerini atar.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn column_letter(i: usize) -> char {
    debug_assert!(i < 26);
    (b'A' + i as u8) as char
}

/// Excel seri tarihi: 30.12.1899'dan bu yana gün.
fn excel_date([y, mo, d, h, mi, s]: Stamp) -> f64 {
    let (y, mo, d) = (i64::from(y), i64::from(mo), i64::from(d));
    let (y, mo) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * mo + 2) / 5 + d - 1;
    let epoch = 693_899; // aynı formülle 30.12.1899
    (days - epoch) as f64 + f64::from(u32::from(h) * 3600 + u32::from(mi) * 60 + u32::from(s)) / 86400.0
}

/// Sıkıştırmasız ZIP
fn zip(files: &[(&str, String)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let offset = out.len() as u32;
        let mut common = Vec::new();
        for v in [20u16, 0x0800, 0, 0, 0x0021] {
            common.extend(v.to_le_bytes()); // sürüm, UTF-8, sıkıştırma yok, saat, tarih
        }
        for v in [crc32(data.as_bytes()), data.len() as u32, data.len() as u32] {
            common.extend(v.to_le_bytes());
        }
        common.extend((name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());

        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(data.as_bytes());

        directory.extend(b"PK\x01\x02");
        directory.extend(20u16.to_le_bytes());
        directory.extend(&common);
        directory.extend([0u8; 10]);
        directory.extend(offset.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    let size = directory.len() as u32;
    out.extend(directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0u8; 2]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, b| {
        (0..8).fold(crc ^ u32::from(*b), |c, _| if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table {
            columns: vec![("Hostname".into(), 20.0), ("Süre".into(), 9.0), ("Kayıp".into(), 9.0), ("Son".into(), 20.0), ("Portlar".into(), 40.0)],
            rows: vec![
                (Tone::Good, vec![Value::Text("00123".into()), Value::Int(4), Value::Decimal(12.5), Value::Time([2026, 12, 29, 6, 0, 0]), Value::Text("HTTP 80, HTTPS 443".into())]),
                (Tone::Bad, vec![Value::Text("a<b>&\"ş".into()), Value::Empty, Value::Decimal(100.0), Value::Empty, Value::Text("1E5".into())]),
            ],
        }
    }

    #[test]
    fn checksums_and_dates() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(excel_date([1900, 3, 1, 0, 0, 0]), 61.0);
        assert_eq!(excel_date([2026, 1, 1, 12, 0, 0]), 46023.5);
    }

    #[test]
    fn text_formats() {
        let csv = String::from_utf8(table().to_csv(",", ";")).unwrap();
        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains("00123;4;12,5;29.12.2026 06:00:00;HTTP 80, HTTPS 443\r\n"));
        assert!(csv.contains("\"a<b>&\"\"ş\";;100,0;;1E5"));
        assert!(table().to_tsv(",").contains("00123\t4\t12,5\t"));
    }

    #[test]
    fn html_offsets_point_at_fragment() {
        let html = table().to_clipboard_html(",");
        let text = std::str::from_utf8(&html).unwrap();
        let at = |key: &str| -> usize { text.split(key).nth(1).unwrap()[..10].parse().unwrap() };
        assert!(text[at("StartHTML:")..].starts_with("<html>"));
        assert!(text[..at("EndHTML:")].ends_with("</html>"));
        assert!(text[at("StartFragment:")..].starts_with("<table"));
        assert!(text[..at("EndFragment:")].ends_with("</table>"));
        assert!(text.contains("<td style='mso-number-format:\"\\@\"'>00123</td><td>4</td>"));
    }

    /// `PINGVIEW_TEST_DIR` verilirse dosyalar başka programlarla açılabilsin diye diske yazılır.
    #[test]
    fn xlsx_is_a_zip() {
        let data = table().to_xlsx();
        assert!(data.starts_with(b"PK\x03\x04"));
        if let Ok(dir) = std::env::var("PINGVIEW_TEST_DIR") {
            std::fs::write(format!("{dir}/t.xlsx"), data).unwrap();
            let html = table().to_clipboard_html(",");
            std::fs::write(format!("{dir}/t.html"), &html[..html.len() - 1]).unwrap();
        }
    }
}
