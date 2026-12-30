//! Excel dosyaları için küçük ZIP okuyucu ve yazıcı. Değişmeyen parçalar açılmadan,
//! sıkıştırılmış haliyle kopyalanır.

use std::collections::HashSet;

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec_with_limit;

/// Açılınca bundan büyük olan bir parça okunmaz ("zip bombası" koruması).
const PART_LIMIT: usize = 400 << 20;

#[derive(Clone)]
struct Entry {
    name: Vec<u8>,
    flags: u16,
    method: u16,
    time: [u8; 4],
    crc: u32,
    packed: u32,
    size: u32,
    attributes: u32,
}

pub struct Reader {
    data: Vec<u8>,
    /// Parça ve sıkıştırılmış verisinin dosyadaki yeri
    entries: Vec<(Entry, usize)>,
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

impl Reader {
    /// ZIP değilse, bozuksa, parolalıysa ya da ZIP64 ise `None`.
    pub fn open(data: Vec<u8>) -> Option<Self> {
        // Dizin sonu kaydı en sonda; ardından en çok 65535 baytlık bir açıklama gelebilir.
        let last = data.len().checked_sub(22)?;
        let end = (last.saturating_sub(65535)..=last).rev().find(|&i| data[i..].starts_with(b"PK\x05\x06"))?;
        let count = u16_at(&data, end + 10)?;
        let mut at = u32_at(&data, end + 16)? as usize;
        let (mut entries, mut names) = (Vec::new(), HashSet::new());
        for _ in 0..count {
            if !data.get(at..)?.starts_with(b"PK\x01\x02") {
                return None;
            }
            let lengths = [u16_at(&data, at + 28)?, u16_at(&data, at + 30)?, u16_at(&data, at + 32)?].map(usize::from);
            let entry = Entry {
                flags: u16_at(&data, at + 8)?,
                method: u16_at(&data, at + 10)?,
                time: data.get(at + 12..at + 16)?.try_into().ok()?,
                crc: u32_at(&data, at + 16)?,
                packed: u32_at(&data, at + 20)?,
                size: u32_at(&data, at + 24)?,
                attributes: u32_at(&data, at + 38)?,
                name: data.get(at + 46..at + 46 + lengths[0])?.to_vec(),
            };
            let local = u32_at(&data, at + 42)? as usize;
            if entry.flags & 1 != 0 || !matches!(entry.method, 0 | 8) || !data.get(local..)?.starts_with(b"PK\x03\x04") {
                return None;
            }
            let body = local + 30 + usize::from(u16_at(&data, local + 26)?) + usize::from(u16_at(&data, local + 28)?);
            data.get(body..body.checked_add(entry.packed as usize)?)?;
            // Aynı ad iki kez geçerse hangi parçanın okunacağı belirsizdir.
            if !names.insert(entry.name.clone()) {
                return None;
            }
            entries.push((entry, body));
            at += 46 + lengths.iter().sum::<usize>();
        }
        Some(Self { data, entries })
    }

    /// Parçanın metni; yoksa, bozuksa ya da çok büyükse `None`.
    pub fn text(&self, name: &str) -> Option<String> {
        let (e, at) = self.entries.iter().find(|(e, _)| e.name == name.as_bytes())?;
        let packed = &self.data[*at..at + e.packed as usize];
        let size = e.size as usize;
        if size > PART_LIMIT {
            return None;
        }
        let body = if e.method == 0 { packed.to_vec() } else { decompress_to_vec_with_limit(packed, size).ok()? };
        (body.len() == size && crc32(&body) == e.crc).then(|| String::from_utf8(body).ok())?
    }

    /// Dosyanın, verilen parçaları değiştirilmiş kopyası
    pub fn with(&self, changed: &[(String, String)]) -> Vec<u8> {
        let mut out = Writer::default();
        for (e, at) in &self.entries {
            match changed.iter().find(|(name, _)| name.as_bytes() == e.name) {
                Some((_, body)) => out.add_entry(e.clone(), body.as_bytes()),
                None => out.raw(e, &self.data[*at..at + e.packed as usize]),
            }
        }
        out.finish()
    }
}

#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    directory: Vec<u8>,
    count: u16,
}

impl Writer {
    pub fn add(&mut self, name: &str, body: &str) {
        // Tarih: 1.1.1980; addaki karakterler UTF-8
        let entry = Entry { name: name.into(), flags: 0x800, method: 8, time: [0, 0, 0x21, 0], crc: 0, packed: 0, size: 0, attributes: 0 };
        self.add_entry(entry, body.as_bytes());
    }

    fn add_entry(&mut self, e: Entry, body: &[u8]) {
        let packed = compress_to_vec(body, 6);
        let e = Entry { method: 8, crc: crc32(body), packed: packed.len() as u32, size: body.len() as u32, ..e };
        self.raw(&e, &packed);
    }

    fn raw(&mut self, e: &Entry, packed: &[u8]) {
        let offset = self.out.len() as u32;
        let mut common = Vec::new();
        common.extend(20u16.to_le_bytes());
        common.extend((e.flags & !8).to_le_bytes()); // boyutlar başlıkta; ayrıca veri sonunda yok
        common.extend(e.method.to_le_bytes());
        common.extend(e.time);
        for v in [e.crc, e.packed, e.size] {
            common.extend(v.to_le_bytes());
        }
        common.extend((e.name.len() as u16).to_le_bytes());
        common.extend([0; 2]);

        self.out.extend(b"PK\x03\x04");
        self.out.extend(&common);
        self.out.extend(&e.name);
        self.out.extend(packed);

        self.directory.extend(b"PK\x01\x02\x14\0");
        self.directory.extend(&common);
        self.directory.extend([0; 6]);
        self.directory.extend(e.attributes.to_le_bytes());
        self.directory.extend(offset.to_le_bytes());
        self.directory.extend(&e.name);
        self.count += 1;
    }

    pub fn finish(mut self) -> Vec<u8> {
        let start = self.out.len() as u32;
        self.out.extend(&self.directory);
        self.out.extend(b"PK\x05\x06\0\0\0\0");
        self.out.extend(self.count.to_le_bytes());
        self.out.extend(self.count.to_le_bytes());
        self.out.extend((self.directory.len() as u32).to_le_bytes());
        self.out.extend(start.to_le_bytes());
        self.out.extend([0; 2]);
        self.out
    }
}

static CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, b| CRC_TABLE[((c ^ u32::from(*b)) & 255) as usize] ^ (c >> 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut w = Writer::default();
        w.add("a.xml", "bir bir bir bir");
        w.add("klasör/ş.xml", "iki");
        w.finish()
    }

    #[test]
    fn round_trip_and_replace() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let r = Reader::open(sample()).unwrap();
        assert_eq!(r.text("a.xml").unwrap(), "bir bir bir bir");
        let r = Reader::open(r.with(&[("a.xml".into(), "yeni".into())])).unwrap();
        assert_eq!((r.text("a.xml").unwrap().as_str(), r.text("klasör/ş.xml").unwrap().as_str()), ("yeni", "iki"));
        assert!(r.text("yok").is_none());
    }

    /// Bozuk dosyalar programı düşürmemeli.
    #[test]
    fn damaged_files_never_panic() {
        let good = sample();
        for cut in 0..good.len() {
            let _ = Reader::open(good[..cut].to_vec());
        }
        for i in 0..good.len() {
            for v in [0, 1, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[i] = v;
                if let Some(r) = Reader::open(bad) {
                    let _ = r.text("a.xml");
                    let _ = r.with(&[]);
                }
            }
        }
    }

    #[test]
    fn declared_size_is_enforced() {
        let mut data = sample();
        let at = data.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        data[at + 24] = 3; // gerçekte 15 bayt
        assert!(Reader::open(data).unwrap().text("a.xml").is_none());
    }
}
