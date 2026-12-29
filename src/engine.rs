//! Host listesi, istatistikler ve ping işçileri. Arayüzden bağımsızdır.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};
use std::net::Ipv4Addr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::parse::Entry;

const MAX_WORKERS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// Yanıt gelmedi; Windows IP durum kodu.
    Failed(u32),
    DnsError,
    Waiting,
    Up,
}

#[derive(Debug, Clone, Copy)]
pub struct Reply {
    pub ms: u32,
    pub ttl: u8,
}

/// Yıl, ay, gün, saat, dakika, saniye
pub type Stamp = [u16; 6];

#[derive(Debug, Clone)]
pub struct Host {
    pub id: u64,
    pub name: String,
    pub ip: Option<Ipv4Addr>,
    /// Adres listeden değil DNS'ten geldi.
    from_dns: bool,
    pub status: Status,
    pub last: Option<Reply>,
    pub ok: u32,
    pub failed: u32,
    pub streak: u32,
    pub sum_ms: u64,
    pub min_ms: u32,
    pub max_ms: u32,
    pub last_ok: Option<Stamp>,
    pub last_fail: Option<Stamp>,
}

impl Host {
    fn new(id: u64, e: Entry) -> Self {
        Self {
            id,
            name: e.name,
            from_dns: e.ip.is_none(),
            ip: e.ip,
            status: Status::Waiting,
            last: None,
            ok: 0,
            failed: 0,
            streak: 0,
            sum_ms: 0,
            min_ms: 0,
            max_ms: 0,
            last_ok: None,
            last_fail: None,
        }
    }

    pub fn is_down(&self) -> bool {
        matches!(self.status, Status::Failed(_) | Status::DnsError)
    }

    pub fn avg(&self) -> Option<f64> {
        (self.ok > 0).then(|| self.sum_ms as f64 / f64::from(self.ok))
    }

    pub fn loss(&self) -> Option<f64> {
        let sent = self.ok + self.failed;
        (sent > 0).then(|| f64::from(self.failed) * 100.0 / f64::from(sent))
    }

    fn record(&mut self, result: Result<Reply, Status>, now: Stamp) {
        match result {
            Ok(r) => {
                self.min_ms = if self.ok == 0 { r.ms } else { self.min_ms.min(r.ms) };
                self.max_ms = self.max_ms.max(r.ms);
                self.sum_ms += u64::from(r.ms);
                self.ok += 1;
                self.streak = 0;
                self.last = Some(r);
                self.last_ok = Some(now);
                self.status = Status::Up;
            }
            Err(s) => {
                self.failed += 1;
                self.streak += 1;
                self.last = None;
                self.last_fail = Some(now);
                self.status = s;
            }
        }
    }
}

/// Ağ işlemleri; testlerde sahtesi kullanılır.
pub trait Net: Send + Sync + 'static {
    fn ping(&self, ip: Ipv4Addr, timeout_ms: u32) -> Result<Reply, u32>;
    fn resolve(&self, name: &str) -> Option<Ipv4Addr>;
    fn now(&self) -> Stamp;
}

struct State {
    hosts: BTreeMap<u64, Host>,
    due: BinaryHeap<Reverse<(Instant, u64)>>,
    next_id: u64,
    running: bool,
    /// Durdur/başlat sonrası eski turdan kalan sonuçların yeniden sıraya girmesini önler.
    epoch: u64,
    version: u64,
    interval: Duration,
    timeout_ms: u32,
    workers: usize,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    net: Box<dyn Net>,
}

#[derive(Clone)]
pub struct Engine(Arc<Shared>);

pub struct Added {
    pub added: usize,
    pub duplicates: usize,
}

impl Engine {
    pub fn new(net: impl Net) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new(State {
                hosts: BTreeMap::new(),
                due: BinaryHeap::new(),
                next_id: 1,
                running: false,
                epoch: 0,
                version: 1,
                interval: Duration::from_secs(5),
                timeout_ms: 1000,
                workers: 0,
            }),
            wake: Condvar::new(),
            net: Box::new(net),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap()
    }

    pub fn add(&self, entries: Vec<Entry>) -> Added {
        let mut s = self.lock();
        let key = |name: &str, ip: Option<Ipv4Addr>| (name.to_lowercase(), ip);
        let mut seen: HashSet<_> =
            s.hosts.values().map(|h| key(&h.name, h.ip.filter(|_| !h.from_dns))).collect();
        let mut out = Added { added: 0, duplicates: 0 };
        let now = Instant::now();
        for e in entries {
            if !seen.insert(key(&e.name, e.ip)) {
                out.duplicates += 1;
                continue;
            }
            let id = s.next_id;
            s.next_id += 1;
            s.hosts.insert(id, Host::new(id, e));
            if s.running {
                s.due.push(Reverse((now, id)));
            }
            out.added += 1;
        }
        s.version += 1;
        self.spawn_workers(&mut s);
        self.0.wake.notify_all();
        out
    }

    pub fn start(&self) {
        let mut s = self.lock();
        if s.running {
            return;
        }
        s.running = true;
        s.epoch += 1;
        s.version += 1;
        let now = Instant::now();
        s.due = s.hosts.keys().map(|&id| Reverse((now, id))).collect();
        self.spawn_workers(&mut s);
        self.0.wake.notify_all();
    }

    pub fn stop(&self) {
        let mut s = self.lock();
        s.running = false;
        s.epoch += 1;
        s.version += 1;
        s.due.clear();
    }

    pub fn is_running(&self) -> bool {
        self.lock().running
    }

    pub fn remove(&self, ids: &[u64]) {
        let mut s = self.lock();
        for id in ids {
            s.hosts.remove(id);
        }
        s.version += 1;
    }

    pub fn clear(&self) {
        let mut s = self.lock();
        s.hosts.clear();
        s.due.clear();
        s.version += 1;
    }

    pub fn set_interval(&self, secs: u32) {
        self.lock().interval = Duration::from_secs(u64::from(secs.clamp(1, 3600)));
    }

    pub fn set_timeout(&self, ms: u32) {
        self.lock().timeout_ms = ms.clamp(50, 10_000);
    }

    /// `seen` sürümünden beri değişiklik varsa listenin kopyasını verir.
    pub fn snapshot(&self, seen: u64) -> Option<(u64, Vec<Host>)> {
        let s = self.lock();
        (s.version != seen).then(|| (s.version, s.hosts.values().cloned().collect()))
    }

    fn spawn_workers(&self, s: &mut State) {
        while s.running && s.workers < s.hosts.len().min(MAX_WORKERS) {
            let engine = self.clone();
            let thread = std::thread::Builder::new().stack_size(256 * 1024);
            if thread.spawn(move || engine.work()).is_err() {
                break;
            }
            s.workers += 1;
        }
    }

    fn work(&self) {
        let net = &self.0.net;
        let mut s = self.lock();
        loop {
            let now = Instant::now();
            let Some(&Reverse((due, id))) = s.due.peek() else {
                s = self.0.wake.wait(s).unwrap();
                continue;
            };
            if due > now {
                s = self.0.wake.wait_timeout(s, due - now).unwrap().0;
                continue;
            }
            s.due.pop();
            let Some(host) = s.hosts.get(&id) else { continue };
            let (epoch, timeout) = (s.epoch, s.timeout_ms);
            // DNS'ten gelen adres, ping başarısız olduysa yeniden sorgulanır.
            let known = host.ip.filter(|_| !(host.from_dns && host.is_down()));
            let name = host.name.clone();
            drop(s);

            let ip = known.or_else(|| net.resolve(&name));
            let result = match ip {
                Some(ip) => net.ping(ip, timeout).map_err(Status::Failed),
                None => Err(Status::DnsError),
            };
            let stamp = net.now();

            s = self.lock();
            if let Some(host) = s.hosts.get_mut(&id) {
                if ip.is_some() {
                    host.ip = ip;
                }
                host.record(result, stamp);
                s.version += 1;
                if s.epoch == epoch {
                    let next = (now + s.interval).max(Instant::now());
                    s.due.push(Reverse((next, id)));
                    self.0.wake.notify_one();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10.0.0.0/8 yanıt verir, diğerleri vermez; "bilinen" adı çözülür.
    struct Fake;
    impl Net for Fake {
        fn ping(&self, ip: Ipv4Addr, _: u32) -> Result<Reply, u32> {
            if ip.octets()[0] == 10 { Ok(Reply { ms: u32::from(ip.octets()[3]), ttl: 64 }) } else { Err(11010) }
        }
        fn resolve(&self, name: &str) -> Option<Ipv4Addr> {
            (name == "bilinen").then_some(Ipv4Addr::new(10, 0, 0, 7))
        }
        fn now(&self) -> Stamp {
            [2026, 1, 1, 0, 0, 0]
        }
    }

    fn entry(name: &str, ip: Option<[u8; 4]>) -> Entry {
        Entry { name: name.into(), ip: ip.map(Into::into) }
    }
    fn hosts(e: &Engine) -> Vec<Host> {
        e.snapshot(0).unwrap().1
    }
    fn wait_until(e: &Engine, f: impl Fn(&[Host]) -> bool) -> Vec<Host> {
        for _ in 0..500 {
            let h = hosts(e);
            if f(&h) {
                return h;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("zaman aşımı: {:?}", hosts(e));
    }

    #[test]
    fn pings_and_counts() {
        let e = Engine::new(Fake);
        e.add(vec![entry("a", Some([10, 0, 0, 5])), entry("b", Some([192, 168, 0, 1])), entry("bilinen", None), entry("yok", None)]);
        e.start();
        let h = wait_until(&e, |h| h.iter().all(|h| h.status != Status::Waiting));
        assert_eq!((h[0].status, h[0].min_ms, h[0].max_ms, h[0].avg()), (Status::Up, 5, 5, Some(5.0)));
        assert_eq!((h[1].status, h[1].failed, h[1].loss()), (Status::Failed(11010), 1, Some(100.0)));
        assert_eq!((h[2].status, h[2].ip), (Status::Up, Some(Ipv4Addr::new(10, 0, 0, 7))));
        assert_eq!(h[3].status, Status::DnsError);
    }

    #[test]
    fn repeats_at_interval_and_stops() {
        let e = Engine::new(Fake);
        e.lock().interval = Duration::from_millis(50);
        e.start();
        e.add(vec![entry("a", Some([10, 0, 0, 1]))]);
        wait_until(&e, |h| h[0].ok >= 3);
        e.stop();
        std::thread::sleep(Duration::from_millis(100));
        let n = hosts(&e)[0].ok;
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(hosts(&e)[0].ok, n);
    }

    #[test]
    fn duplicates_are_skipped_even_after_dns() {
        let e = Engine::new(Fake);
        e.start();
        e.add(vec![entry("bilinen", None)]);
        wait_until(&e, |h| h[0].ip.is_some());
        let r = e.add(vec![entry("BILINEN", None), entry("a", Some([10, 0, 0, 1])), entry("A", Some([10, 0, 0, 1]))]);
        assert_eq!((r.added, r.duplicates), (1, 2));
    }

    #[test]
    fn thousand_hosts_finish_quickly() {
        let e = Engine::new(Fake);
        e.add((0..1000u16).map(|i| entry(&format!("h{i}"), Some([10, 0, (i >> 8) as u8, i as u8]))).collect());
        e.start();
        wait_until(&e, |h| h.iter().all(|h| h.ok > 0));
    }
}
