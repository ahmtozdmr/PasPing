//! tests/check_book.py için: bir Excel dosyasını okur, verilen sonuçlarla boyar.
//! Kullanım: book_check KAYNAK HEDEF YEŞİL,IP'LER KIRMIZI,IP'LER [SÜTUNLAR 101] [sil] [TURUNCU,IP'LER]
#![allow(dead_code)]

#[path = "../src/book.rs"]
mod book;
#[path = "../src/parse.rs"]
mod parse;
#[path = "../src/zip.rs"]
mod zip;

use book::Fill;

fn main() {
    let arg = |i| std::env::args().nth(i).unwrap_or_default();
    let mut b = match book::Workbook::open(std::fs::read(arg(1)).unwrap()) {
        Ok(b) => b,
        Err(e) => return println!("HATA: {e}"),
    };
    for (c, on) in b.columns.iter_mut().zip(arg(5).chars()) {
        c.on = on == '1';
    }
    for c in &b.columns {
        println!("{}: {} {} {}", c.label, c.cells, c.different(), if c.on { '+' } else { '-' });
    }
    for e in b.entries() {
        println!("{}|{}", e.name, e.ip.unwrap());
    }
    let mut results = std::collections::HashMap::new();
    for (i, fill) in [(3, Fill::Green), (4, Fill::Red), (7, Fill::Amber)] {
        results.extend(arg(i).split(',').filter_map(|ip| Some((ip.parse().ok()?, fill))));
    }
    let Some(p) = b.painted(&results, arg(6) == "sil") else { return println!("HATA: boyanamadı") };
    std::fs::write(arg(2), &p.data).unwrap();
    println!("= {} {} {}", p.green, p.red, p.blank);
}
