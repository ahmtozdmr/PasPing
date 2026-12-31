//! Win32 arayüzü: üstte düğmeler, ortada sanal liste, altta durum çubuğu.
//!
//! SendMessageW çağrıları listeden eşzamanlı bildirim doğurabilir; bu yüzden `App`
//! içindeki RefCell'ler hiçbir SendMessageW sırasında ödünç alınmış kalmamalıdır.

use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL, LOCALE_SLIST};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, SetDllDirectoryW};
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::book::{Fill, Workbook};
use crate::dialog::Owner;
use crate::engine::{Engine, Host, Net, Status};
use crate::export::{Table, Tone, Value};
use crate::ports::{self, Port};
use crate::settings::Settings;
use crate::update::{self, Version};
use crate::{columns_dialog, net, parse, ports_dialog};

const TITLE: &str = concat!("PasPing ", env!("CARGO_PKG_VERSION"));
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

const ID_PASTE: usize = 101;
const ID_TOGGLE: usize = 102;
const ID_CLEAR: usize = 103;
const ID_FILTER: usize = 104;
const ID_INTERVAL: usize = 105;
const ID_TIMEOUT: usize = 106;
const ID_LIST: usize = 107;
const ID_COPY: usize = 108;
const ID_COPY_IP: usize = 109;
const ID_DELETE: usize = 110;
const ID_SELECT_ALL: usize = 111;
const ID_MANUAL: usize = 112;
const ID_ADD: usize = 113;
const ID_CHECK_PORTS: usize = 114;
const ID_PORTS: usize = 115;
const ID_COLUMNS: usize = 116;
const ID_EXPORT: usize = 117;
const ID_SCAN: usize = 118;
const ID_IMPORT: usize = 119;
const ID_RESET: usize = 120;
const ID_LINK: usize = 121;
const ID_EXPORT_BOOK: usize = 122;
const ID_EXPORT_BOOK_CLEAR: usize = 123;
const ID_EXPORT_LIST: usize = 124;
/// Sütun menüsünde her sütun için bir kimlik
const ID_COLUMN_FIRST: usize = 300;

const CF_UNICODETEXT: u32 = 13;

/// Sağ üstteki sürüm ve GitHub bağlantısının genişliği
const LINK_WIDTH: i32 = 160;
/// Yeni sürüm bulundu; wParam sürümdür.
const WM_UPDATE: u32 = WM_APP + 1;
const GREY: COLORREF = 0x0080_8080;

struct Column {
    /// Ayar dosyasındaki adı
    key: &'static str,
    title: &'static str,
    width: i32,
    right: bool,
    value: fn(&Host, &[Port]) -> Value,
}

const fn col(key: &'static str, title: &'static str, width: i32, right: bool, value: fn(&Host, &[Port]) -> Value) -> Column {
    Column { key, title, width, right, value }
}

static COLUMNS: [Column; 16] = [
    col("name", "Hostname", 150, false, |h, _| text(h.name.clone())),
    col("ip", "IP adresi", 105, false, |h, _| h.ip.map_or(Value::Empty, |i| text(i.to_string()))),
    col("status", "Durum", 150, false, |h, _| text(status_text(h))),
    col("ms", "Süre (ms)", 65, true, |h, _| h.last.map_or(Value::Empty, |r| Value::Int(r.ms))),
    col("open", "Açık portlar", 260, false, |h, p| {
        if !h.open_ports.is_empty() {
            text(ports::describe(p, &h.open_ports))
        } else if h.ports_pending > 0 {
            text("Kontrol ediliyor".into())
        } else if h.ports_checked {
            text("Yok".into())
        } else {
            Value::Empty
        }
    }),
    col("lost", "Kapanan portlar", 110, false, |h, p| text(ports::describe(p, &h.lost_ports))),
    col("ok", "Başarılı", 60, true, |h, _| started(h, h.ok)),
    col("failed", "Hatalı", 55, true, |h, _| started(h, h.failed)),
    col("loss", "% Kayıp", 60, true, |h, _| h.loss().map_or(Value::Empty, Value::Decimal)),
    col("streak", "Art arda hata", 85, true, |h, _| started(h, h.streak)),
    col("avg", "Ort. (ms)", 65, true, |h, _| h.avg().map_or(Value::Empty, Value::Decimal)),
    col("min", "Min (ms)", 60, true, |h, _| if h.ok > 0 { Value::Int(h.min_ms) } else { Value::Empty }),
    col("max", "Maks (ms)", 70, true, |h, _| if h.ok > 0 { Value::Int(h.max_ms) } else { Value::Empty }),
    col("ttl", "TTL", 40, true, |h, _| h.last.map_or(Value::Empty, |r| Value::Int(r.ttl.into()))),
    col("last_ok", "Son başarılı", 130, false, |h, _| h.last_ok.map_or(Value::Empty, Value::Time)),
    col("last_fail", "Son hata", 130, false, |h, _| h.last_fail.map_or(Value::Empty, Value::Time)),
];

fn text(s: String) -> Value {
    if s.is_empty() { Value::Empty } else { Value::Text(s) }
}

fn started(h: &Host, v: u32) -> Value {
    if h.ok + h.failed > 0 { Value::Int(v) } else { Value::Empty }
}

fn status_text(h: &Host) -> String {
    match h.status {
        Status::Waiting => "Bekliyor".into(),
        Status::Up if h.is_lossy() => "Erişiliyor, kayıp var".into(),
        Status::Up if h.is_suspect() => "Erişiliyor, port kapandı".into(),
        Status::Up => "Erişiliyor".into(),
        Status::DnsError => "DNS bulunamadı".into(),
        Status::Failed(code) => net::error_text(code),
    }
}

fn tone(h: &Host) -> Tone {
    match h.status {
        Status::Waiting => Tone::Normal,
        Status::Up if h.is_suspect() => Tone::Warn,
        Status::Up => Tone::Good,
        Status::Failed(_) | Status::DnsError => Tone::Bad,
    }
}

type Filter = (&'static str, fn(&Host) -> bool, &'static str);
const FILTERS: [Filter; 4] = [
    ("Tümü", |_| true, ""),
    ("Erişilenler", |h| h.status == Status::Up, "Erişilen host yok"),
    ("Erişilemeyenler", Host::is_down, "Erişilemeyen host yok"),
    ("Olası sorunlular", Host::is_suspect, "Olası sorunlu host yok"),
];

struct App {
    engine: Engine,
    dpi: i32,
    wnd: HWND,
    list: HWND,
    status: HWND,
    toggle: HWND,
    filter: HWND,
    check_ports: HWND,
    font: HFONT,
    link: HWND,
    check_updates: bool,
    /// Yayımlanmış daha yeni sürüm
    newer: Cell<Option<Version>>,
    interval: HWND,
    timeout: HWND,
    manual: HWND,
    toolbar_height: i32,
    rows: RefCell<Vec<Host>>,
    version: Cell<u64>,
    /// Listedeki sütunların COLUMNS içindeki yerleri (eklenme sırasıyla)
    visible: RefCell<Vec<usize>>,
    ports: RefCell<Vec<Port>>,
    /// İçe aktarılan Excel ve yolu; sonuçları boyanmış olarak geri verilir.
    book: RefCell<Option<(Workbook, PathBuf)>>,
    decimal: String,
    /// Sütun ve azalan mı; `None` ise yapıştırma sırası
    sort: Cell<Option<(usize, bool)>>,
}

thread_local!(static APP: OnceCell<App> = const { OnceCell::new() });

fn with_app<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    APP.with(|a| a.get().map(f))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, msg, w, l) }
}

pub fn set_text(h: HWND, s: &str) {
    unsafe { SetWindowTextW(h, wide(s).as_ptr()) };
}

pub fn window_text(h: HWND) -> String {
    let mut buf = [0u16; 1024];
    let len = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..len as usize])
}

/// Windows bölge ayarından ondalık (Türkçe: ",") veya liste (Türkçe: ";") ayracı
fn locale(what: u32, default: &str) -> String {
    let mut buf = [0u16; 8];
    let len = unsafe { GetLocaleInfoEx(null(), what, buf.as_mut_ptr(), buf.len() as i32) };
    if len > 1 { String::from_utf16_lossy(&buf[..len as usize - 1]) } else { default.into() }
}

pub fn run() {
    unsafe {
        SetDllDirectoryW(w!("")); // DLL'ler çalışma klasöründen yüklenmesin
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32); // dosya kaydetme penceresi için
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_LINK_CLASS | ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let inst = GetModuleHandleW(null());
        let class = w!("PasPingMain");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            hIcon: LoadIconW(inst, 1 as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as usize as HBRUSH,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let dpi = GetDpiForSystem() as i32;
        let wnd = CreateWindowExW(
            0, class, wide(TITLE).as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT,
            (1300 * dpi / 96).min(GetSystemMetrics(SM_CXSCREEN) * 95 / 100), 640 * dpi / 96,
            null_mut(), null_mut(), inst, null(),
        );
        let settings = Settings::load();
        let app = build(wnd, inst, dpi, &settings);
        APP.with(|a| _ = a.set(app));
        with_app(|a| {
            a.layout();
            a.engine.set_interval(settings.interval);
            a.engine.set_timeout(settings.timeout);
            a.engine.set_ports(enabled(&settings.ports));
            a.engine.set_check_ports(settings.check_ports);
            a.engine.start();
            a.refresh();
            a.message("Ctrl+V ile yapıştırın, elle ekleyin ya da Excel dosyası bırakın");
            SetFocus(a.list);
        });
        DragAcceptFiles(wnd, 1);
        SetTimer(wnd, 1, 500, None);
        ShowWindow(wnd, SW_SHOWDEFAULT);
        if settings.check_updates {
            let wnd = wnd as usize;
            std::thread::spawn(move || {
                if let Some(version) = update::newer() {
                    PostMessageW(wnd as HWND, WM_UPDATE, version.pack(), 0);
                }
            });
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN && with_app(|a| a.shortcut(msg.wParam as u16)) == Some(true) {
                continue;
            }
            if IsDialogMessageW(wnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe fn build(wnd: HWND, inst: HINSTANCE, dpi: i32, settings: &Settings) -> App {
    let px = |v: i32| v * dpi / 96;
    let font = unsafe {
        let mut m = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, m.cbSize, (&raw mut m).cast(), 0, dpi as u32);
        CreateFontIndirectW(&m.lfMessageFont)
    };
    let (x, y) = (Cell::new(px(8)), Cell::new(px(8)));
    let child = |class: *const u16, text: &str, style: u32, id: usize, w: i32, h: i32| unsafe {
        let ex = if class == w!("EDIT") { WS_EX_CLIENTEDGE } else { 0 };
        let c = CreateWindowExW(
            ex, class, wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
            x.get(), y.get() + (px(28) - px(h)) / 2, px(w), px(h), wnd, id as HMENU, inst, null(),
        );
        send(c, WM_SETFONT, font as usize, 1);
        x.set(x.get() + px(w) + px(6));
        c
    };
    let (button, edit, label) = (w!("BUTTON"), w!("EDIT"), w!("STATIC"));
    let tab = WS_TABSTOP;
    let number = tab | (ES_NUMBER | ES_RIGHT) as u32;

    child(button, "Yapıştır (Ctrl+V)", tab, ID_PASTE, 125, 28);
    let toggle = child(button, "Durdur", tab, ID_TOGGLE, 80, 28);
    child(button, "Sıfırla", tab, ID_RESET, 70, 28);
    child(button, "Listeyi temizle", tab, ID_CLEAR, 105, 28);
    child(label, "   Aralık (sn):", 0, 0, 80, 16);
    let interval = child(edit, &settings.interval.to_string(), number, ID_INTERVAL, 45, 23);
    child(label, "   Zaman aşımı (ms):", 0, 0, 120, 16);
    let timeout = child(edit, &settings.timeout.to_string(), number, ID_TIMEOUT, 55, 23);
    child(label, "   Göster:", 0, 0, 55, 16);
    let filter = child(w!("COMBOBOX"), "", tab | CBS_DROPDOWNLIST as u32 | WS_VSCROLL, ID_FILTER, 140, 23);
    for (name, ..) in FILTERS {
        send(filter, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
    }
    send(filter, CB_SETCURSEL, 0, 0);
    unsafe { SetWindowPos(filter, null_mut(), 0, 0, px(140), px(200), SWP_NOMOVE | SWP_NOZORDER) };
    send(interval, EM_SETLIMITTEXT, 4, 0);
    send(timeout, EM_SETLIMITTEXT, 5, 0);

    x.set(px(8));
    y.set(px(42));
    child(label, " Elle ekle:", 0, 0, 62, 16);
    let manual = child(edit, "", tab | ES_AUTOHSCROLL as u32, ID_MANUAL, 250, 23);
    send(manual, EM_SETCUEBANNER, 1, w!("SRV01 10.0.0.1 ya da 10.0.0.0/24") as isize);
    child(button, "Ekle (Enter)", tab, ID_ADD, 95, 28);
    let check_ports = child(button, "Portları kontrol et", tab | BS_AUTOCHECKBOX as u32, ID_CHECK_PORTS, 135, 22);
    send(check_ports, BM_SETCHECK, if settings.check_ports { BST_CHECKED } else { BST_UNCHECKED } as usize, 0);
    child(button, "Portlar...", tab, ID_PORTS, 80, 28);
    child(button, "Sütunlar", tab, ID_COLUMNS, 80, 28);
    child(button, "İçe aktar...", tab, ID_IMPORT, 95, 28);
    child(button, "Dışa aktar...", tab, ID_EXPORT, 100, 28);
    let link = child(WC_LINK, &format!("<a>{TITLE} - GitHub</a>"), tab, ID_LINK, LINK_WIDTH, 18);

    let list = child(
        WC_LISTVIEWW, "",
        tab | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS, ID_LIST, 100, 100,
    );
    let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_HEADERDRAGDROP | LVS_EX_GRIDLINES;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
    let status = unsafe {
        CreateWindowExW(
            0, STATUSCLASSNAMEW, null(), WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP,
            0, 0, 0, 0, wnd, null_mut(), inst, null(),
        )
    };
    let parts = [px(230), px(330), px(460), px(590), px(720), -1];
    send(status, SB_SETPARTS, parts.len(), parts.as_ptr() as isize);

    let app = App {
        engine: Engine::new(net::Windows),
        dpi,
        wnd,
        list,
        status,
        toggle,
        filter,
        check_ports,
        font,
        link,
        check_updates: settings.check_updates,
        newer: Cell::new(None),
        interval,
        timeout,
        manual,
        toolbar_height: px(78),
        rows: RefCell::default(),
        version: Cell::new(0),
        visible: RefCell::default(),
        ports: RefCell::new(settings.ports.clone()),
        book: RefCell::default(),
        decimal: locale(LOCALE_SDECIMAL, ","),
        sort: Cell::new(None),
    };
    let find = |key: &str| COLUMNS.iter().position(|c| c.key == key);
    let mut columns: Vec<(usize, i32)> = Vec::new();
    for (key, width) in &settings.columns {
        if let Some(i) = find(key).filter(|i| columns.iter().all(|c| c.0 != *i)) {
            columns.push((i, *width));
        }
    }
    if columns.is_empty() {
        columns = COLUMNS.iter().enumerate().map(|(i, c)| (i, c.width)).collect();
    }
    app.set_columns(&columns);
    app
}

fn enabled(ports: &[Port]) -> Vec<u16> {
    ports.iter().filter(|p| p.enabled).map(|p| p.port).collect()
}

impl App {
    /// Sütunları baştan kurar: COLUMNS içindeki yer ve 96 dpi'deki genişlik
    fn set_columns(&self, columns: &[(usize, i32)]) {
        while send(self.list, LVM_DELETECOLUMN, 0, 0) != 0 {}
        *self.visible.borrow_mut() = columns.iter().map(|c| c.0).collect();
        for (i, (col, width)) in columns.iter().enumerate() {
            let c = &COLUMNS[*col];
            let mut t = wide(c.title);
            let c = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
                fmt: if c.right { LVCFMT_RIGHT } else { LVCFMT_LEFT },
                cx: width * self.dpi / 96,
                pszText: t.as_mut_ptr(),
                ..Default::default()
            };
            send(self.list, LVM_INSERTCOLUMNW, i, &raw const c as isize);
        }
        self.show_sort_arrow();
    }

    /// Sütunlar ekrandaki sırayla (kullanıcı sürükleyip değiştirebilir)
    fn columns(&self) -> Vec<(usize, i32)> {
        let visible = self.visible.borrow().clone();
        let mut order: Vec<i32> = (0..visible.len() as i32).collect();
        send(self.list, LVM_GETCOLUMNORDERARRAY, order.len(), order.as_mut_ptr() as isize);
        order
            .into_iter()
            .map(|i| (visible[i as usize], send(self.list, LVM_GETCOLUMNWIDTH, i as usize, 0) as i32 * 96 / self.dpi))
            .collect()
    }

    fn toggle_column(&self, col: usize) {
        let mut columns = self.columns();
        if let Some(i) = columns.iter().position(|c| c.0 == col) {
            if columns.len() == 1 {
                self.message("En az bir sütun görünmeli");
                return;
            }
            columns.remove(i);
        } else {
            let at = columns.iter().position(|c| c.0 > col).unwrap_or(columns.len());
            columns.insert(at, (col, COLUMNS[col].width));
        }
        self.set_columns(&columns);
        self.save();
    }

    fn save(&self) {
        let number = |id, default| unsafe {
            let mut ok = 0;
            let v = GetDlgItemInt(self.wnd, id as i32, &mut ok, 0);
            if ok != 0 && v > 0 { v } else { default }
        };
        let settings = Settings {
            interval: number(ID_INTERVAL, 5),
            timeout: number(ID_TIMEOUT, 1000),
            check_ports: self.checks_ports(),
            check_updates: self.check_updates,
            columns: self.columns().into_iter().map(|(c, w)| (COLUMNS[c].key.into(), w)).collect(),
            ports: self.ports.borrow().clone(),
        };
        if !settings.save() {
            self.message("Ayarlar kaydedilemedi: programın bulunduğu klasöre yazılamıyor");
        }
    }

    fn checks_ports(&self) -> bool {
        send(self.check_ports, BM_GETCHECK, 0, 0) == BST_CHECKED as isize
    }

    fn filter(&self) -> Filter {
        FILTERS[(send(self.filter, CB_GETCURSEL, 0, 0) as usize).min(FILTERS.len() - 1)]
    }
    fn layout(&self) {
        send(self.status, WM_SIZE, 0, 0);
        let (mut client, mut bar) = (RECT::default(), RECT::default());
        unsafe {
            GetClientRect(self.wnd, &mut client);
            GetWindowRect(self.status, &mut bar);
            let height = client.bottom - self.toolbar_height - (bar.bottom - bar.top);
            // Bağlantı sağ üstte durur; pencere darsa üstteki kutulara binmesin diye gizlenir.
            let px = |v: i32| v * self.dpi / 96;
            let left = client.right - px(LINK_WIDTH + 8);
            SetWindowPos(self.link, null_mut(), left, px(14), 0, 0, SWP_NOSIZE | SWP_NOZORDER);
            ShowWindow(self.link, if left > px(945) { SW_SHOW } else { SW_HIDE });
            MoveWindow(self.list, 0, self.toolbar_height, client.right, height.max(0), 1);
        }
    }

    /// Bağlantı pencere darken gizlendiği için haber başlıkta da durur.
    fn update_found(&self, version: Version) {
        self.newer.set(Some(version));
        set_text(self.link, &format!("<a>Yeni sürüm: {version} - İndir</a>"));
        set_text(self.wnd, &format!("{TITLE} (yeni sürüm var: {version})"));
    }

    fn message(&self, s: &str) {
        self.status_text(5, s);
    }

    fn status_text(&self, part: usize, s: &str) {
        send(self.status, SB_SETTEXTW, part, wide(&format!(" {s}")).as_ptr() as isize);
    }

    /// Motordaki son durumu listeye yansıtır; seçim satır numarasına değil hosta bağlı kalır.
    fn refresh(&self) {
        let Some((version, all)) = self.engine.snapshot(self.version.get()) else { return };
        self.version.set(version);

        let count = |f: fn(&Host) -> bool| all.iter().filter(|h| f(h)).count();
        let (total, waiting) = (all.len(), count(|h| h.status == Status::Waiting));
        let up = count(|h| h.status == Status::Up);
        // Her host en az bir kez sonuç verince ilk tur tamamdır.
        let done = total - waiting;
        self.status_text(0, &match total {
            0 => "Liste boş".into(),
            _ if !self.engine.is_running() => format!("Durduruldu: {done} / {total}"),
            _ if waiting == 0 => format!("Tamamlandı: {total} / {total}"),
            _ => format!("Kontrol ediliyor: {done} / {total} (%{})", done * 100 / total),
        });
        self.status_text(1, &format!("Erişilen: {up}"));
        self.status_text(2, &format!("Erişilemeyen: {}", count(Host::is_down)));
        self.status_text(3, &format!("Olası sorunlu: {}", count(Host::is_suspect)));
        let scanned = count(|h| h.status == Status::Up && h.ports_checked);
        self.status_text(4, &if self.checks_ports() { format!("Portlar: {scanned} / {up}") } else { "Portlar: kapalı".into() });

        let mut rows = all;
        rows.retain(self.filter().1);
        if let Some((col, desc)) = self.sort.get() {
            rows.sort_by(|a, b| if desc { compare(b, a, col) } else { compare(a, b, col) });
        }

        let same_order = {
            let old = self.rows.borrow();
            old.len() == rows.len() && old.iter().zip(&rows).all(|(a, b)| a.id == b.id)
        };
        if same_order {
            *self.rows.borrow_mut() = rows;
        } else {
            let selected: HashSet<u64> = self.selected_ids().into_iter().collect();
            let focused = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
            let focused = self.rows.borrow().get(focused as usize).map(|h| h.id);
            self.set_state(usize::MAX, 0);
            let count = rows.len();
            *self.rows.borrow_mut() = rows;
            send(self.list, LVM_SETITEMCOUNT, count, (LVSICF_NOSCROLL | LVSICF_NOINVALIDATEALL) as isize);
            let restore: Vec<(usize, u32)> = self
                .rows
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let sel = if selected.contains(&h.id) { LVIS_SELECTED } else { 0 };
                    (i, sel | if focused == Some(h.id) { LVIS_FOCUSED } else { 0 })
                })
                .filter(|(_, state)| *state != 0)
                .collect();
            for (i, state) in restore {
                self.set_state(i, state);
            }
        }
        unsafe { InvalidateRect(self.list, null(), 0) };
    }

    fn force_refresh(&self) {
        self.version.set(0);
        self.refresh();
    }

    fn set_state(&self, index: usize, state: u32) {
        let item = LVITEMW { state, stateMask: LVIS_SELECTED | LVIS_FOCUSED, ..Default::default() };
        send(self.list, LVM_SETITEMSTATE, index, &raw const item as isize);
    }

    fn selected_ids(&self) -> Vec<u64> {
        let mut indexes = Vec::new();
        let mut i = -1isize;
        loop {
            i = send(self.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 {
                break;
            }
            indexes.push(i as usize);
        }
        let rows = self.rows.borrow();
        indexes.iter().filter_map(|&i| rows.get(i)).map(|h| h.id).collect()
    }

    /// Kısayol işlendiyse `true` döner. Sayı kutularında normal düzenleme tuşları korunur.
    fn shortcut(&self, key: u16) -> bool {
        let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL)) < 0 && GetKeyState(i32::from(VK_MENU)) >= 0 };
        let focus = unsafe { GetFocus() };
        let number_box = focus == self.interval || focus == self.timeout;
        let editing = number_box || focus == self.manual;
        match key {
            b if ctrl && b == u16::from(b'V') => {
                // Kutuya sığan metin kutuya, Excel listesi listeye yapışır.
                let fits = |t: String| match number_box {
                    true => t.trim().bytes().all(|b| b.is_ascii_digit()),
                    false => !t.trim().contains(['\n', '\t']),
                };
                if editing && clipboard_text(self.wnd).is_none_or(fits) {
                    return false;
                }
                self.paste();
            }
            b if ctrl && !editing && b == u16::from(b'C') => self.copy_rows(),
            b if ctrl && b == u16::from(b'S') => self.export(),
            b if ctrl && b == u16::from(b'O') => self.import(),
            b if ctrl && !editing && b == u16::from(b'A') => self.set_state(usize::MAX, LVIS_SELECTED),
            VK_RETURN if focus == self.manual => self.add_manual(),
            VK_DELETE if !editing => self.delete_selected(),
            _ => return false,
        }
        true
    }

    fn paste(&self) {
        let Some(text) = clipboard_text(self.wnd) else {
            self.message("Panoda metin yok. Önce Excel'de hücreleri kopyalayın.");
            return;
        };
        self.add(parse::parse(&text));
    }

    fn add_manual(&self) {
        let text = window_text(self.manual);
        if text.trim().is_empty() {
            self.message("Eklemek için hostname ve/veya IP yazın");
        } else if self.add(parse::parse_typed(&text)) {
            set_text(self.manual, "");
        }
        unsafe { SetFocus(self.manual) };
    }

    /// Satırların hepsi anlaşıldıysa `true` döner.
    fn add(&self, parsed: parse::Parsed) -> bool {
        let result = self.engine.add(parsed.entries);
        if result.added > 0 {
            self.engine.start();
            self.update_toggle();
        }
        let mut msg = format!("{} host eklendi", result.added);
        if result.duplicates > 0 {
            msg += &format!(", {} tekrar atlandı", result.duplicates);
        }
        if let Some(first) = parsed.skipped.first() {
            let sample: String = first.chars().take(70).collect();
            msg += &format!(", {} satır anlaşılamadı (ör. \"{sample}\")", parsed.skipped.len());
        }
        self.message(&msg);
        self.refresh();
        parsed.skipped.is_empty()
    }

    /// Listede görünen satır ve sütunlar, ekrandaki sırayla
    fn table(&self, keep: impl Fn(&Host) -> bool) -> Table {
        let columns = self.columns();
        let ports = self.ports.borrow();
        let rows = self.rows.borrow();
        Table {
            columns: columns.iter().map(|&(c, w)| (COLUMNS[c].title.into(), f64::from(w) / 6.5)).collect(),
            rows: rows
                .iter()
                .filter(|h| keep(h))
                .map(|h| (tone(h), columns.iter().map(|&(c, _)| (COLUMNS[c].value)(h, &ports)).collect()))
                .collect(),
        }
    }

    fn copy_rows(&self) {
        let selected: HashSet<u64> = self.selected_ids().into_iter().collect();
        let table = self.table(|h| selected.is_empty() || selected.contains(&h.id));
        let html = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
        let data = [(CF_UNICODETEXT, unicode(&table.to_tsv(&self.decimal))), (html, table.to_clipboard_html(&self.decimal))];
        self.copied(&data, &format!("{} satır kopyalandı, Excel'e yapıştırabilirsiniz", table.rows.len()));
    }

    fn import(&self) {
        if let Some(path) = ask_path(self.wnd, None, "Excel dosyası (*.xlsx, *.xlsm)\0*.xlsx;*.xlsm\0", "xlsx") {
            self.open_book(path);
        }
    }

    /// Dosyadaki IP'leri listeye ekler; dosya, sonuçlarıyla geri verilmek üzere bellekte kalır.
    fn open_book(&self, path: PathBuf) {
        const LIMIT: u64 = 200 << 20;
        unsafe { SetCursor(LoadCursorW(null_mut(), IDC_WAIT)) };
        let data = match std::fs::metadata(&path) {
            Ok(m) if m.len() > LIMIT => return self.warn("Dosya çok büyük (en fazla 200 MB)."),
            _ => std::fs::read(&path),
        };
        let Ok(data) = data else { return self.warn(&format!("Dosya okunamadı: {}", path.display())) };
        let mut book = match Workbook::open(data) {
            Ok(book) => book,
            Err(reason) => return self.warn(reason),
        };
        match book.columns.len() {
            0 => return self.warn("Dosyanın hücrelerinde IP adresi bulunamadı."),
            1 => {}
            _ => {
                if !columns_dialog::show(self.owner(), &mut book.columns) {
                    return;
                }
            }
        }
        let mut entries = book.entries();
        let found = entries.len();
        // Listede başka bir adla duran IP yeniden eklenmez.
        let listed: HashSet<_> = self.hosts().iter().filter_map(|h| h.ip).collect();
        entries.retain(|e| e.ip.is_none_or(|ip| !listed.contains(&ip)));
        if self.engine.add(entries).added > 0 {
            self.engine.start();
            self.update_toggle();
        }
        self.message(&format!("{}: {found} IP bulundu. Sonuçlar gelince \"Dışa aktar...\" ile boyanmış kopyasını alın", file_name(&path)));
        *self.book.borrow_mut() = Some((book, path));
        self.refresh();
    }

    /// Pencereye bırakılan dosyalar
    fn dropped(&self, drop: HDROP) {
        let mut buf = [0u16; 1024];
        let (count, len) = unsafe {
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            let len = DragQueryFileW(drop, 0, buf.as_mut_ptr(), buf.len() as u32);
            DragFinish(drop);
            SetForegroundWindow(self.wnd);
            (count, len as usize)
        };
        // Küçük bir pencere açıkken bırakılan dosya beklemez.
        if unsafe { IsWindowEnabled(self.wnd) } == 0 {
            return;
        }
        match count {
            0 => {}
            1 => self.open_book(from_wide(&buf[..len])),
            _ => self.warn("Bir seferde bir Excel dosyası bırakın."),
        }
    }

    fn warn(&self, text: &str) {
        unsafe { MessageBoxW(self.wnd, wide(text).as_ptr(), wide(TITLE).as_ptr(), MB_ICONWARNING) };
    }

    fn owner(&self) -> Owner {
        Owner { wnd: self.wnd, font: self.font, dpi: self.dpi }
    }

    /// Süzgeçten bağımsız bütün hostlar
    fn hosts(&self) -> Vec<Host> {
        self.engine.snapshot(0).map(|s| s.1).unwrap_or_default()
    }

    /// İçe aktarılmış Excel varsa hangisinin istendiğini sorar.
    fn export(&self) {
        let name = self.book.borrow().as_ref().map(|(_, path)| file_name(path));
        let Some(name) = name else { return self.export_list() };
        unsafe {
            let menu = CreatePopupMenu();
            let title = wide(&format!("Excel'i boyanmış olarak: {}", name.replace('&', "&&")));
            AppendMenuW(menu, MF_STRING, ID_EXPORT_BOOK, title.as_ptr());
            AppendMenuW(menu, MF_STRING, ID_EXPORT_BOOK_CLEAR, w!("Excel'i boyanmış olarak, satırlardaki eski renkleri silerek"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, ID_EXPORT_LIST, w!("Ekrandaki listeyi"));
            self.menu_under(menu, ID_EXPORT);
        }
    }

    fn export_book(&self, clear: bool) {
        let Some(source) = self.book.borrow().as_ref().map(|(_, path)| path.clone()) else { return };
        let macros = source.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsm"));
        let (kind, filter) = if macros { ("xlsm", "Excel (*.xlsm)\0*.xlsm\0") } else { ("xlsx", "Excel (*.xlsx)\0*.xlsx\0") };
        let name = format!("{} - sonuç.{kind}", source.file_stem().unwrap_or_default().to_string_lossy());
        let Some(path) = ask_path(self.wnd, Some(&name), filter, kind) else { return };
        let same = match (std::fs::canonicalize(&path), std::fs::canonicalize(&source)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if same {
            return self.warn("Özgün dosyanın üstüne yazılmaz; başka bir ad verin.");
        }
        let mut results: HashMap<_, Fill> = HashMap::new();
        for h in self.hosts() {
            let fill = match tone(&h) {
                Tone::Good => Fill::Green,
                Tone::Warn => Fill::Amber,
                Tone::Bad => Fill::Red,
                Tone::Normal => continue,
            };
            if let Some(ip) = h.ip {
                results.entry(ip).and_modify(|f| *f = fill.max(*f)).or_insert(fill);
            }
        }
        unsafe { SetCursor(LoadCursorW(null_mut(), IDC_WAIT)) };
        let painted = self.book.borrow().as_ref().and_then(|(book, _)| book.painted(&results, clear));
        let Some(p) = painted else {
            return self.warn("Bu dosya boyanamadı: biçim bilgisi okunamadı. Excel'de yeniden kaydedip deneyin.");
        };
        if std::fs::write(&path, &p.data).is_err() {
            return self.warn("Dosya yazılamadı. Excel'de açıksa kapatıp yeniden deneyin.");
        }
        let blank = if p.blank > 0 { format!(", {} hücrenin sonucu yok", p.blank) } else { String::new() };
        self.message(&format!("Kaydedildi: {} yeşil, {} turuncu, {} kırmızı hücre{blank}: {}", p.green, p.amber, p.red, file_name(&path)));
    }

    fn export_list(&self) {
        let table = self.table(|_| true);
        if table.rows.is_empty() {
            self.message("Dışa aktarılacak satır yok");
            return;
        }
        let [y, mo, d, h, mi, _] = net::Windows.now();
        let name = format!("PasPing {y}-{mo:02}-{d:02} {h:02}{mi:02}");
        let filter = "Excel çalışma kitabı (*.xlsx)\0*.xlsx\0CSV (*.csv)\0*.csv\0";
        let Some(path) = ask_path(self.wnd, Some(&name), filter, "xlsx") else { return };
        let csv = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
        let data = if csv { table.to_csv(&self.decimal, &locale(LOCALE_SLIST, ";")) } else { table.to_xlsx() };
        let name = file_name(&path);
        self.message(&match std::fs::write(&path, data) {
            Ok(()) => format!("{} satır aktarıldı: {name}", table.rows.len()),
            Err(_) => format!("{name} yazılamadı. Dosya Excel'de açıksa kapatıp tekrar deneyin"),
        });
    }

    fn edit_ports(&self) {
        let current = self.ports.borrow().clone();
        if let Some(new) = ports_dialog::show(self.owner(), current) {
            self.engine.set_ports(enabled(&new));
            self.message(&format!("{} port kontrol edilecek", enabled(&new).len()));
            *self.ports.borrow_mut() = new;
            self.save();
            self.force_refresh();
        }
    }

    fn copy_ips(&self) {
        let selected: HashSet<u64> = self.selected_ids().into_iter().collect();
        let ips: Vec<String> =
            self.rows.borrow().iter().filter(|h| selected.contains(&h.id)).filter_map(|h| h.ip).map(|i| i.to_string()).collect();
        self.copied(&[(CF_UNICODETEXT, unicode(&ips.join("\r\n")))], &format!("{} IP kopyalandı", ips.len()));
    }

    fn copied(&self, data: &[(u32, Vec<u8>)], ok: &str) {
        let done = set_clipboard(self.wnd, data);
        self.message(if done { ok } else { "Panoya kopyalanamadı, tekrar deneyin" });
    }

    fn delete_selected(&self) {
        let ids = self.selected_ids();
        if !ids.is_empty() {
            self.engine.remove(&ids);
            self.set_state(usize::MAX, 0);
            self.message(&format!("{} host silindi", ids.len()));
            self.refresh();
        }
    }

    fn update_toggle(&self) {
        set_text(self.toggle, if self.engine.is_running() { "Durdur" } else { "Başlat" });
    }

    fn command(&self, id: usize, code: u32) {
        match id {
            ID_PASTE => self.paste(),
            ID_ADD => self.add_manual(),
            ID_TOGGLE => {
                if self.engine.is_running() {
                    self.engine.stop();
                } else {
                    self.engine.start();
                }
                self.update_toggle();
                self.refresh();
            }
            ID_CLEAR => {
                self.engine.clear();
                *self.book.borrow_mut() = None;
                self.message("Liste temizlendi");
                self.refresh();
            }
            ID_FILTER if code == CBN_SELCHANGE => self.force_refresh(),
            ID_CHECK_PORTS => self.engine.set_check_ports(self.checks_ports()),
            ID_PORTS => self.edit_ports(),
            ID_COLUMNS => self.column_menu(true),
            ID_EXPORT => self.export(),
            ID_EXPORT_BOOK => self.export_book(false),
            ID_EXPORT_BOOK_CLEAR => self.export_book(true),
            ID_EXPORT_LIST => self.export_list(),
            ID_IMPORT => self.import(),
            ID_RESET => {
                self.engine.reset();
                self.refresh();
            }
            ID_SCAN => {
                let ids = self.selected_ids();
                self.engine.scan_ports(&ids);
                self.message(&format!("{} hostun portları kontrol ediliyor", ids.len()));
            }
            ID_COLUMN_FIRST.. => self.toggle_column(id - ID_COLUMN_FIRST),
            ID_COPY => self.copy_rows(),
            ID_COPY_IP => self.copy_ips(),
            ID_DELETE => self.delete_selected(),
            ID_SELECT_ALL => self.set_state(usize::MAX, LVIS_SELECTED),
            ID_INTERVAL | ID_TIMEOUT if code == EN_CHANGE => {
                let mut ok = 0;
                let value = unsafe { GetDlgItemInt(self.wnd, id as i32, &mut ok, 0) };
                if ok != 0 && value > 0 {
                    if id == ID_INTERVAL { self.engine.set_interval(value) } else { self.engine.set_timeout(value) }
                }
            }
            _ => {}
        }
    }

    fn sort_by(&self, col: usize) {
        // Artan, azalan, yapıştırma sırası
        self.sort.set(match self.sort.get() {
            Some((c, false)) if c == col => Some((col, true)),
            Some((c, true)) if c == col => None,
            _ => Some((col, false)),
        });
        self.show_sort_arrow();
        self.force_refresh();
    }

    fn show_sort_arrow(&self) {
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        for (i, col) in self.visible.borrow().iter().enumerate() {
            let arrow = match self.sort.get() {
                Some((c, desc)) if c == *col => if desc { HDF_SORTDOWN } else { HDF_SORTUP },
                _ => 0,
            };
            let align = if COLUMNS[*col].right { HDF_RIGHT } else { HDF_LEFT };
            let item = HDITEMW { mask: HDI_FORMAT, fmt: HDF_STRING | align | arrow, ..Default::default() };
            send(header, HDM_SETITEMW, i, &raw const item as isize);
        }
    }

    /// Sütun ekle/çıkar menüsü; düğmenin altında ya da farenin yanında açılır.
    fn column_menu(&self, at_button: bool) {
        let visible = self.visible.borrow().clone();
        unsafe {
            let menu = CreatePopupMenu();
            for (i, c) in COLUMNS.iter().enumerate() {
                let checked = if visible.contains(&i) { MF_CHECKED } else { MF_UNCHECKED };
                AppendMenuW(menu, MF_STRING | checked, ID_COLUMN_FIRST + i, wide(c.title).as_ptr());
            }
            if at_button {
                self.menu_under(menu, ID_COLUMNS);
            } else {
                let mut p = POINT::default();
                GetCursorPos(&mut p);
                TrackPopupMenu(menu, TPM_RIGHTBUTTON, p.x, p.y, 0, self.wnd, null());
                DestroyMenu(menu);
            }
        }
    }

    /// Menüyü bir düğmenin altında açar ve yok eder.
    fn menu_under(&self, menu: HMENU, button: usize) {
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(GetDlgItem(self.wnd, button as i32), &mut r);
            TrackPopupMenu(menu, TPM_RIGHTBUTTON, r.left, r.bottom, 0, self.wnd, null());
            DestroyMenu(menu);
        }
    }

    fn context_menu(&self) {
        let any = !self.selected_ids().is_empty();
        let need = if any { MF_STRING } else { MF_STRING | MF_GRAYED };
        unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, need, ID_COPY, w!("Satırları kopyala\tCtrl+C"));
            AppendMenuW(menu, need, ID_COPY_IP, w!("IP adreslerini kopyala"));
            AppendMenuW(menu, need, ID_SCAN, w!("Portları şimdi kontrol et"));
            AppendMenuW(menu, need, ID_DELETE, w!("Listeden sil\tDel"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, ID_PASTE, w!("Yapıştır\tCtrl+V"));
            AppendMenuW(menu, MF_STRING, ID_SELECT_ALL, w!("Tümünü seç\tCtrl+A"));
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            TrackPopupMenu(menu, TPM_RIGHTBUTTON, p.x, p.y, 0, self.wnd, null());
            DestroyMenu(menu);
        }
    }

    unsafe fn notify(&self, l: LPARAM) -> LRESULT {
        let hdr = unsafe { &*(l as *const NMHDR) };
        if hdr.hwndFrom == self.link && matches!(hdr.code, NM_CLICK | NM_RETURN) {
            let page = if self.newer.get().is_some() { concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest") } else { REPOSITORY };
            unsafe { ShellExecuteW(self.wnd, w!("open"), wide(page).as_ptr(), null(), null(), SW_SHOWNORMAL) };
        }
        if hdr.hwndFrom != self.list {
            return 0;
        }
        match hdr.code {
            LVN_GETDISPINFOW => {
                let item = unsafe { &mut (*(l as *mut NMLVDISPINFOW)).item };
                if item.mask & LVIF_TEXT != 0 && item.cchTextMax > 0 {
                    let rows = self.rows.borrow();
                    let col = self.visible.borrow().get(item.iSubItem as usize).copied();
                    let text = match (rows.get(item.iItem as usize), col) {
                        (Some(h), Some(col)) => (COLUMNS[col].value)(h, &self.ports.borrow()).display(&self.decimal),
                        _ => String::new(),
                    };
                    let mut text: Vec<u16> = text.encode_utf16().collect();
                    text.truncate(item.cchTextMax as usize - 1);
                    text.push(0);
                    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), item.pszText, text.len()) };
                }
                0
            }
            NM_CUSTOMDRAW => {
                let cd = unsafe { &mut *(l as *mut NMLVCUSTOMDRAW) };
                match cd.nmcd.dwDrawStage {
                    CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
                    CDDS_ITEMPREPAINT => {
                        if let Some(h) = self.rows.borrow().get(cd.nmcd.dwItemSpec) {
                            let rgb = tone(h).rgb();
                            cd.clrText = match h.status {
                                Status::Waiting => GREY,
                                _ => rgb >> 16 | rgb & 0xFF00 | (rgb & 0xFF) << 16,
                            };
                        }
                        CDRF_NEWFONT as LRESULT
                    }
                    _ => CDRF_DODEFAULT as LRESULT,
                }
            }
            LVN_COLUMNCLICK => {
                let at = unsafe { (*(l as *const NMLISTVIEW)).iSubItem } as usize;
                let col = self.visible.borrow().get(at).copied();
                if let Some(col) = col {
                    self.sort_by(col);
                }
                0
            }
            LVN_GETEMPTYMARKUP => {
                let m = unsafe { &mut *(l as *mut NMLVEMPTYMARKUP) };
                m.dwFlags = EMF_CENTERED;
                let empty = self.filter().2;
                let text = match empty {
                    "" => "Excel'de hostname ve IP hücrelerini kopyalayıp buraya Ctrl+V ile yapıştırın, yukarıdan elle ekleyin ya da bir Excel dosyasını buraya bırakın",
                    text => text,
                };
                let text = wide(text);
                m.szMarkup[..text.len()].copy_from_slice(&text);
                1
            }
            _ => 0,
        }
    }
}

unsafe extern "system" fn wndproc(wnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_SIZE => with_app(|a| { a.layout(); 0 }),
        WM_DROPFILES => with_app(|a| { a.dropped(w as HDROP); 0 }),
        WM_UPDATE => with_app(|a| { a.update_found(Version::unpack(w)); 0 }),
        WM_TIMER => with_app(|a| { a.refresh(); 0 }),
        WM_COMMAND => with_app(|a| { a.command(w & 0xffff, (w >> 16) as u32); 0 }),
        // Sağ tık başlıktaysa sütunlar, listedeyse satır menüsü
        WM_CONTEXTMENU => with_app(|a| {
            let (mut r, mut p) = (RECT::default(), POINT::default());
            unsafe {
                GetWindowRect(send(a.list, LVM_GETHEADER, 0, 0) as HWND, &mut r);
                GetCursorPos(&mut p);
            }
            let on_header = l != -1 && unsafe { PtInRect(&r, p) } != 0; // -1: klavyeden
            if on_header {
                a.column_menu(false);
            } else if w == a.list as usize {
                a.context_menu();
            }
            0
        }),
        WM_NOTIFY => with_app(|a| unsafe { a.notify(l) }),
        WM_GETMINMAXINFO => with_app(|a| {
            unsafe { (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 960 * a.dpi / 96, y: 300 * a.dpi / 96 } };
            0
        }),
        WM_DESTROY => {
            with_app(App::save);
            unsafe { PostQuitMessage(0) };
            Some(0)
        }
        _ => None,
    };
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(wnd, msg, w, l) })
}

fn compare(a: &Host, b: &Host, col: usize) -> Ordering {
    let float = |x: Option<f64>, y: Option<f64>| x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    match COLUMNS[col].key {
        "name" => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        "ip" => a.ip.cmp(&b.ip),
        "status" => (a.status, !a.is_suspect()).cmp(&(b.status, !b.is_suspect())),
        "ms" => a.last.map(|r| r.ms).cmp(&b.last.map(|r| r.ms)),
        "open" => a.open_ports.len().cmp(&b.open_ports.len()).then_with(|| a.open_ports.cmp(&b.open_ports)),
        "lost" => a.lost_ports.len().cmp(&b.lost_ports.len()),
        "ok" => a.ok.cmp(&b.ok),
        "failed" => a.failed.cmp(&b.failed),
        "loss" => float(a.loss(), b.loss()),
        "streak" => a.streak.cmp(&b.streak),
        "avg" => float(a.avg(), b.avg()),
        "min" => a.min_ms.cmp(&b.min_ms),
        "max" => a.max_ms.cmp(&b.max_ms),
        "ttl" => a.last.map(|r| r.ttl).cmp(&b.last.map(|r| r.ttl)),
        "last_ok" => a.last_ok.cmp(&b.last_ok),
        _ => a.last_fail.cmp(&b.last_fail),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn from_wide(units: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(units).into()
}

/// Dosya sorar: `save` önerilen adsa kaydetmek için, yoksa açmak için.
fn ask_path(wnd: HWND, save: Option<&str>, filter: &str, extension: &str) -> Option<PathBuf> {
    let mut file = wide(save.unwrap_or_default());
    file.resize(1024, 0);
    let (filter, extension) = (wide(filter), wide(extension));
    let flags = if save.is_some() { OFN_OVERWRITEPROMPT | OFN_HIDEREADONLY } else { OFN_FILEMUSTEXIST | OFN_HIDEREADONLY };
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: wnd,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrDefExt: extension.as_ptr(),
        Flags: flags | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    let chosen = unsafe { if save.is_some() { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) } };
    let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
    (chosen != 0).then(|| from_wide(&file[..len]))
}

/// Excel veya bir RDP oturumu panoyu kısa süre kilitleyebilir; birkaç kez dener.
fn open_clipboard(wnd: HWND) -> bool {
    (0..10).any(|i| {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        unsafe { OpenClipboard(wnd) != 0 }
    })
}

fn clipboard_text(wnd: HWND) -> Option<String> {
    if !open_clipboard(wnd) {
        return None;
    }
    unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT);
        let ptr = if handle.is_null() { null_mut() } else { GlobalLock(handle) }.cast::<u16>();
        let text = (!ptr.is_null()).then(|| {
            let max = GlobalSize(handle) / 2;
            let units = std::slice::from_raw_parts(ptr, max);
            let len = units.iter().position(|&u| u == 0).unwrap_or(max);
            let text = String::from_utf16_lossy(&units[..len]);
            GlobalUnlock(handle);
            text
        });
        CloseClipboard();
        text.filter(|t| !t.trim().is_empty())
    }
}

fn unicode(s: &str) -> Vec<u8> {
    wide(s).into_iter().flat_map(u16::to_le_bytes).collect()
}

fn set_clipboard(wnd: HWND, formats: &[(u32, Vec<u8>)]) -> bool {
    if !open_clipboard(wnd) {
        return false;
    }
    unsafe {
        EmptyClipboard();
        let ok = formats.iter().all(|(format, data)| {
            let mem = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if mem.is_null() {
                return false;
            }
            let ptr = GlobalLock(mem).cast::<u8>();
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            GlobalUnlock(mem);
            !SetClipboardData(*format, mem).is_null()
        });
        CloseClipboard();
        ok
    }
}
