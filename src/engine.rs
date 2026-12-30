//! Host listesi, istatistikler ve ping işçileri. Arayüzden bağımsızdır.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashSet, VecDeque};
use std::net::Ipv4Addr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::parse::Entry;

const MAX_WORKERS: usize = 256;
const MAX_PORT_WORKERS: usize = 128;
/// Portlar her ping turunda değil, bu aralıkla kontrol edilir.
const PORT_INTERVAL: Duration = Duration::from_secs(60);
/// "Olası sorunlu" değerlendirmesinde bakılan son ping sayısı.
const RECENT: u32 = 20;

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
    /// Son pinglerin başarısızlıkları, her bit bir ping.
    recent: u32,
    pub open_ports: BTreeSet<u16>,
    /// Açıkken kapanan portlar
    pub lost_ports: BTreeSet<u16>,
    pub ports_checked: bool,
    pub ports_pending: usize,
    next_ports: Option<Instant>,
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
            recent: 0,
            open_ports: BTreeSet::new(),
            lost_ports: BTreeSet::new(),
            ports_checked: false,
            ports_pending: 0,
            next_ports: None,
        }
    }

    /// Son pinglerde kayıp var (daha önce yanıt vermiş bir hostta).
    pub fn is_lossy(&self) -> bool {
        self.ok > 0 && self.recent & ((1 << RECENT) - 1) != 0
    }

    /// Kesintili çalışıyor ya da açık bir portu kapanmış.
    pub fn is_suspect(&self) -> bool {
        self.is_lossy() || !self.lost_ports.is_empty()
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
        self.recent = self.recent << 1 | u32::from(result.is_err());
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
    fn connect(&self, ip: Ipv4Addr, port: u16, timeout_ms: u32) -> bool;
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
    ports: Vec<u16>,
    check_ports: bool,
    port_queue: VecDeque<(u64, u16)>,
    port_workers: usize,
}

impl State {
    fn cancel_ports(&mut self) {
        self.port_queue.clear();
        for h in self.hosts.values_mut() {
            h.ports_pending = 0;
            h.next_ports = None;
        }
    }
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    port_wake: Condvar,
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
                ports: Vec::new(),
                check_ports: false,
                port_queue: VecDeque::new(),
                port_workers: 0,
            }),
            wake: Condvar::new(),
            port_wake: Condvar::new(),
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
        let mut ips: HashSet<Ipv4Addr> = s.hosts.values().filter_map(|h| h.ip).collect();
        let mut out = Added { added: 0, duplicates: 0 };
        let now = Instant::now();
        for e in entries {
            // Adsız IP (ör. subnetten gelen), listede başka bir adla duruyorsa tekrar eklenmez.
            let known_ip = e.name.is_empty() && e.ip.is_some_and(|ip| ips.contains(&ip));
            if known_ip || !seen.insert(key(&e.name, e.ip)) {
                out.duplicates += 1;
                continue;
            }
            ips.extend(e.ip);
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
        s.cancel_ports();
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
        s.port_queue.clear();
        s.version += 1;
    }

    /// Sayaçları ve port sonuçlarını siler, bütün hostları baştan yoklar.
    pub fn reset(&self) {
        let mut s = self.lock();
        s.cancel_ports();
        for h in s.hosts.values_mut() {
            let entry = Entry { name: std::mem::take(&mut h.name), ip: h.ip.filter(|_| !h.from_dns) };
            *h = Host::new(h.id, entry);
        }
        s.epoch += 1;
        s.version += 1;
        let now = Instant::now();
        s.due = if s.running { s.hosts.keys().map(|&id| Reverse((now, id))).collect() } else { BinaryHeap::new() };
        self.0.wake.notify_all();
    }

    pub fn set_interval(&self, secs: u32) {
        self.lock().interval = Duration::from_secs(u64::from(secs.clamp(1, 3600)));
    }

    pub fn set_timeout(&self, ms: u32) {
        self.lock().timeout_ms = ms.clamp(50, 10_000);
    }

    pub fn set_ports(&self, ports: Vec<u16>) {
        let mut s = self.lock();
        if s.ports == ports {
            return;
        }
        s.cancel_ports();
        for h in s.hosts.values_mut() {
            h.open_ports.retain(|p| ports.contains(p));
            h.lost_ports.retain(|p| ports.contains(p));
            h.ports_checked = false;
        }
        s.ports = ports;
        s.version += 1;
    }

    pub fn set_check_ports(&self, on: bool) {
        let mut s = self.lock();
        s.check_ports = on;
        if on {
            s.hosts.values_mut().for_each(|h| h.next_ports = None);
        } else {
            s.cancel_ports();
        }
        s.version += 1;
    }

    /// Ping'e yanıt vermeseler de verilen hostların portlarını hemen kontrol eder.
    pub fn scan_ports(&self, ids: &[u64]) {
        let mut s = self.lock();
        for id in ids {
            self.queue_ports(&mut s, *id);
        }
        s.version += 1;
    }

    fn queue_ports(&self, s: &mut State, id: u64) {
        let Some(host) = s.hosts.get_mut(&id) else { return };
        if host.ip.is_none() || host.ports_pending > 0 || s.ports.is_empty() {
            return;
        }
        host.ports_pending = s.ports.len();
        host.next_ports = Some(Instant::now() + PORT_INTERVAL);
        s.port_queue.extend(s.ports.iter().map(|&p| (id, p)));
        while s.port_workers < s.port_queue.len().min(MAX_PORT_WORKERS) {
            let engine = self.clone();
            let thread = std::thread::Builder::new().stack_size(256 * 1024);
            if thread.spawn(move || engine.port_work()).is_err() {
                break;
            }
            s.port_workers += 1;
        }
        self.0.port_wake.notify_all();
    }

    fn port_work(&self) {
        let net = &self.0.net;
        let mut s = self.lock();
        loop {
            let Some((id, port)) = s.port_queue.pop_front() else {
                s = self.0.port_wake.wait(s).unwrap();
                continue;
            };
            let Some(host) = s.hosts.get(&id) else { continue };
            let Some(ip) = host.ip else { continue };
            let was_open = host.open_ports.contains(&port);
            let timeout = s.timeout_ms;
            drop(s);
            // Açık bilinen bir port tek denemeyle kapanmış sayılmaz.
            let open = net.connect(ip, port, timeout) || was_open && net.connect(ip, port, timeout);
            s = self.lock();

            let wanted = s.ports.contains(&port);
            if let Some(host) = s.hosts.get_mut(&id) {
                if wanted && open {
                    host.open_ports.insert(port);
                    host.lost_ports.remove(&port);
                } else if wanted && host.open_ports.remove(&port) {
                    host.lost_ports.insert(port);
                }
                if host.ports_pending > 0 {
                    host.ports_pending -= 1;
                    host.ports_checked |= host.ports_pending == 0;
                }
                s.version += 1;
            }
        }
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
                let ports_due = host.status == Status::Up && host.next_ports.is_none_or(|t| t <= Instant::now());
                s.version += 1;
                if s.epoch == epoch {
                    if ports_due && s.check_ports {
                        self.queue_ports(&mut s, id);
                    }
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
    static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    impl Net for Fake {
        fn ping(&self, ip: Ipv4Addr, _: u32) -> Result<Reply, u32> {
            if ip.octets()[0] == 10 { Ok(Reply { ms: u32::from(ip.octets()[3]), ttl: 64 }) } else { Err(11010) }
        }
        fn resolve(&self, name: &str) -> Option<Ipv4Addr> {
            (name == "bilinen").then_some(Ipv4Addr::new(10, 0, 0, 7))
        }
        /// 10.0.0.9'un 443'ü CLOSED ile kapanır; 80 ve 443 dışındaki portlar kapalıdır.
        fn connect(&self, ip: Ipv4Addr, port: u16, _: u32) -> bool {
            port == 80 || port == 443 && !(ip.octets()[3] == 9 && CLOSED.load(std::sync::atomic::Ordering::SeqCst))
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
    fn unnamed_ip_already_listed_is_skipped() {
        let e = Engine::new(Fake);
        e.add(vec![entry("a", Some([10, 0, 0, 1]))]);
        let r = e.add(vec![entry("", Some([10, 0, 0, 1])), entry("", Some([10, 0, 0, 2]))]);
        assert_eq!((r.added, r.duplicates), (1, 1));
    }

    #[test]
    fn ports_are_checked_for_reachable_hosts() {
        let e = Engine::new(Fake);
        e.set_ports(vec![22, 80, 443]);
        e.set_check_ports(true);
        e.add(vec![entry("a", Some([10, 0, 0, 9])), entry("b", Some([192, 168, 0, 1]))]);
        e.start();
        let h = wait_until(&e, |h| h[0].ports_checked && h[1].failed > 0);
        assert_eq!(h[0].open_ports.iter().copied().collect::<Vec<_>>(), [80, 443]);
        assert!(!h[0].is_suspect() && !h[1].ports_checked && h[1].ports_pending == 0);

        e.scan_ports(&[h[1].id]);
        wait_until(&e, |h| h[1].ports_checked && h[1].open_ports.len() == 2);

        CLOSED.store(true, std::sync::atomic::Ordering::SeqCst);
        e.scan_ports(&[h[0].id]);
        let h = wait_until(&e, |h| h[0].ports_pending == 0 && !h[0].lost_ports.is_empty());
        assert_eq!(h[0].lost_ports.iter().copied().collect::<Vec<_>>(), [443]);
        assert!(h[0].is_suspect());

        e.set_ports(vec![80]);
        assert!(hosts(&e)[0].lost_ports.is_empty());
    }

    #[test]
    fn suspect_heals_after_enough_good_pings() {
        let mut h = Host::new(1, entry("a", Some([10, 0, 0, 1])));
        let (ok, bad) = (Ok(Reply { ms: 1, ttl: 64 }), Err(Status::Failed(11010)));
        h.record(bad, [0; 6]);
        assert!(!h.is_suspect()); // hiç yanıt vermedi: erişilemeyen
        h.record(ok, [0; 6]);
        assert!(h.is_suspect());
        (0..RECENT - 1).for_each(|_| h.record(ok, [0; 6]));
        assert!(!h.is_suspect());
    }

    #[test]
    fn reset_starts_over() {
        let e = Engine::new(Fake);
        e.add(vec![entry("a", Some([10, 0, 0, 1])), entry("bilinen", None)]);
        e.start();
        wait_until(&e, |h| h.iter().all(|h| h.ok > 0));
        e.stop();
        e.reset();
        let h = hosts(&e);
        assert!(h.iter().all(|h| h.ok == 0 && h.status == Status::Waiting));
        assert_eq!((h[0].ip.is_some(), h[1].ip, h[1].name.as_str()), (true, None, "bilinen"));
        e.start();
        wait_until(&e, |h| h.iter().all(|h| h.ok > 0));
    }

    #[test]
    fn thousand_hosts_finish_quickly() {
        let e = Engine::new(Fake);
        e.add((0..1000u16).map(|i| entry(&format!("h{i}"), Some([10, 0, (i >> 8) as u8, i as u8]))).collect());
        e.start();
        wait_until(&e, |h| h.iter().all(|h| h.ok > 0));
    }
}
