//! Win32 arayüzü: üstte düğmeler, ortada sanal liste, altta durum çubuğu.
//!
//! SendMessageW çağrıları listeden eşzamanlı bildirim doğurabilir; bu yüzden `App`
//! içindeki RefCell'ler hiçbir SendMessageW sırasında ödünç alınmış kalmamalıdır.

use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::engine::{Engine, Host, Stamp, Status};
use crate::{net, parse};

const ID_PASTE: usize = 101;
const ID_TOGGLE: usize = 102;
const ID_CLEAR: usize = 103;
const ID_ONLY_DOWN: usize = 104;
const ID_INTERVAL: usize = 105;
const ID_TIMEOUT: usize = 106;
const ID_LIST: usize = 107;
const ID_COPY: usize = 108;
const ID_COPY_IP: usize = 109;
const ID_DELETE: usize = 110;
const ID_SELECT_ALL: usize = 111;
const ID_MANUAL: usize = 112;
const ID_ADD: usize = 113;

const CF_UNICODETEXT: u32 = 13;

const RED: COLORREF = 0x0000_00C8;
const GREY: COLORREF = 0x0080_8080;

/// Başlık, genişlik, sağa yaslı mı
const COLUMNS: [(&str, i32, bool); 14] = [
    ("Hostname", 170, false),
    ("IP adresi", 110, false),
    ("Durum", 130, false),
    ("Süre (ms)", 70, true),
    ("Başarılı", 65, true),
    ("Hatalı", 60, true),
    ("% Kayıp", 65, true),
    ("Art arda hata", 85, true),
    ("Ort. (ms)", 70, true),
    ("Min (ms)", 65, true),
    ("Maks (ms)", 70, true),
    ("TTL", 45, true),
    ("Son başarılı", 130, false),
    ("Son hata", 130, false),
];

struct App {
    engine: Engine,
    dpi: i32,
    wnd: HWND,
    list: HWND,
    status: HWND,
    toggle: HWND,
    only_down: HWND,
    interval: HWND,
    timeout: HWND,
    manual: HWND,
    toolbar_height: i32,
    rows: RefCell<Vec<Host>>,
    version: Cell<u64>,
    /// Sütun ve azalan mı; `None` ise yapıştırma sırası
    sort: Cell<Option<(usize, bool)>>,
}

thread_local!(static APP: OnceCell<App> = const { OnceCell::new() });

fn with_app<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    APP.with(|a| a.get().map(f))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, msg, w, l) }
}

fn set_text(h: HWND, s: &str) {
    unsafe { SetWindowTextW(h, wide(s).as_ptr()) };
}

pub fn run() {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let inst = GetModuleHandleW(null());
        let class = w!("PingViewMain");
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
            0, class, w!("PingView"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT,
            (1300 * dpi / 96).min(GetSystemMetrics(SM_CXSCREEN) * 95 / 100), 640 * dpi / 96,
            null_mut(), null_mut(), inst, null(),
        );
        let app = build(wnd, inst, dpi);
        APP.with(|a| _ = a.set(app));
        with_app(|a| {
            a.layout();
            a.engine.start();
            a.refresh();
            a.message("Excel'de hücreleri kopyalayıp Ctrl+V ile yapıştırın ya da yukarıdan elle ekleyin");
            SetFocus(a.list);
        });
        SetTimer(wnd, 1, 500, None);
        ShowWindow(wnd, SW_SHOWDEFAULT);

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

unsafe fn build(wnd: HWND, inst: HINSTANCE, dpi: i32) -> App {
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
    child(button, "Listeyi temizle", tab, ID_CLEAR, 105, 28);
    child(label, "   Aralık (sn):", 0, 0, 80, 16);
    let interval = child(edit, "5", number, ID_INTERVAL, 45, 23);
    child(label, "   Zaman aşımı (ms):", 0, 0, 120, 16);
    let timeout = child(edit, "1000", number, ID_TIMEOUT, 55, 23);
    child(label, "", 0, 0, 4, 16);
    let only_down = child(button, "Sadece erişilemeyenler", tab | BS_AUTOCHECKBOX as u32, ID_ONLY_DOWN, 170, 22);
    send(interval, EM_SETLIMITTEXT, 4, 0);
    send(timeout, EM_SETLIMITTEXT, 5, 0);

    x.set(px(8));
    y.set(px(42));
    child(label, " Elle ekle:", 0, 0, 62, 16);
    let manual = child(edit, "", tab | ES_AUTOHSCROLL as u32, ID_MANUAL, 360, 23);
    send(manual, EM_SETCUEBANNER, 1, w!("SRV01 10.0.0.1   veya   10.0.0.1   veya   SRV01") as isize);
    child(button, "Ekle (Enter)", tab, ID_ADD, 95, 28);

    let list = child(
        WC_LISTVIEWW, "",
        tab | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS, ID_LIST, 100, 100,
    );
    let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_HEADERDRAGDROP | LVS_EX_GRIDLINES;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
    for (i, (title, width, right)) in COLUMNS.iter().enumerate() {
        let mut t = wide(title);
        let c = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
            fmt: if *right { LVCFMT_RIGHT } else { LVCFMT_LEFT },
            cx: px(*width),
            pszText: t.as_mut_ptr(),
            ..Default::default()
        };
        send(list, LVM_INSERTCOLUMNW, i, &raw const c as isize);
    }

    let status = unsafe {
        CreateWindowExW(
            0, STATUSCLASSNAMEW, null(), WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP,
            0, 0, 0, 0, wnd, null_mut(), inst, null(),
        )
    };
    let parts = [px(130), px(270), px(430), -1];
    send(status, SB_SETPARTS, parts.len(), parts.as_ptr() as isize);

    App {
        engine: Engine::new(net::Windows),
        dpi,
        wnd,
        list,
        status,
        toggle,
        only_down,
        interval,
        timeout,
        manual,
        toolbar_height: px(78),
        rows: RefCell::default(),
        version: Cell::new(0),
        sort: Cell::new(None),
    }
}

impl App {
    fn layout(&self) {
        send(self.status, WM_SIZE, 0, 0);
        let (mut client, mut bar) = (RECT::default(), RECT::default());
        unsafe {
            GetClientRect(self.wnd, &mut client);
            GetWindowRect(self.status, &mut bar);
            let height = client.bottom - self.toolbar_height - (bar.bottom - bar.top);
            MoveWindow(self.list, 0, self.toolbar_height, client.right, height.max(0), 1);
        }
    }

    fn message(&self, s: &str) {
        self.status_text(3, s);
    }

    fn status_text(&self, part: usize, s: &str) {
        send(self.status, SB_SETTEXTW, part, wide(&format!(" {s}")).as_ptr() as isize);
    }

    /// Motordaki son durumu listeye yansıtır; seçim satır numarasına değil hosta bağlı kalır.
    fn refresh(&self) {
        let Some((version, all)) = self.engine.snapshot(self.version.get()) else { return };
        self.version.set(version);

        let total = all.len();
        let up = all.iter().filter(|h| h.status == Status::Up).count();
        let down = all.iter().filter(|h| h.is_down()).count();
        self.status_text(0, &format!("Toplam: {total}"));
        self.status_text(1, &format!("Erişilen: {up}"));
        self.status_text(2, &format!("Erişilemeyen: {down}"));

        let mut rows = all;
        if send(self.only_down, BM_GETCHECK, 0, 0) == BST_CHECKED as isize {
            rows.retain(Host::is_down);
        }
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
        let mut buf = [0u16; 512];
        let len = unsafe { GetWindowTextW(self.manual, buf.as_mut_ptr(), buf.len() as i32) };
        let text = String::from_utf16_lossy(&buf[..len as usize]);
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
            let sample: String = first.chars().take(40).collect();
            msg += &format!(", {} satır anlaşılamadı (ör. \"{sample}\")", parsed.skipped.len());
        }
        self.message(&msg);
        self.refresh();
        parsed.skipped.is_empty()
    }

    fn copy_rows(&self) {
        let selected: HashSet<u64> = self.selected_ids().into_iter().collect();
        let mut out = COLUMNS.map(|c| c.0).join("\t") + "\r\n";
        let mut count = 0;
        for h in self.rows.borrow().iter().filter(|h| selected.is_empty() || selected.contains(&h.id)) {
            let cells: Vec<String> = (0..COLUMNS.len()).map(|c| cell(h, c)).collect();
            out += &(cells.join("\t") + "\r\n");
            count += 1;
        }
        self.copied(&out, &format!("{count} satır kopyalandı, Excel'e yapıştırabilirsiniz"));
    }

    fn copy_ips(&self) {
        let selected: HashSet<u64> = self.selected_ids().into_iter().collect();
        let ips: Vec<String> =
            self.rows.borrow().iter().filter(|h| selected.contains(&h.id)).map(|h| cell(h, 1)).filter(|s| !s.is_empty()).collect();
        self.copied(&ips.join("\r\n"), &format!("{} IP kopyalandı", ips.len()));
    }

    fn copied(&self, text: &str, ok: &str) {
        let done = set_clipboard(self.wnd, text);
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
            }
            ID_CLEAR => {
                self.engine.clear();
                self.message("Liste temizlendi");
                self.refresh();
            }
            ID_ONLY_DOWN => self.force_refresh(),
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
        let header = send(self.list, LVM_GETHEADER, 0, 0) as HWND;
        for (i, (_, _, right)) in COLUMNS.iter().enumerate() {
            let arrow = match self.sort.get() {
                Some((c, desc)) if c == i => if desc { HDF_SORTDOWN } else { HDF_SORTUP },
                _ => 0,
            };
            let align = if *right { HDF_RIGHT } else { HDF_LEFT };
            let item = HDITEMW { mask: HDI_FORMAT, fmt: HDF_STRING | align | arrow, ..Default::default() };
            send(header, HDM_SETITEMW, i, &raw const item as isize);
        }
        self.force_refresh();
    }

    fn context_menu(&self) {
        let any = !self.selected_ids().is_empty();
        let need = if any { MF_STRING } else { MF_STRING | MF_GRAYED };
        unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, need, ID_COPY, w!("Satırları kopyala\tCtrl+C"));
            AppendMenuW(menu, need, ID_COPY_IP, w!("IP adreslerini kopyala"));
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
        if hdr.hwndFrom != self.list {
            return 0;
        }
        match hdr.code {
            LVN_GETDISPINFOW => {
                let item = unsafe { &mut (*(l as *mut NMLVDISPINFOW)).item };
                if item.mask & LVIF_TEXT != 0 && item.cchTextMax > 0 {
                    let rows = self.rows.borrow();
                    let text = rows.get(item.iItem as usize).map(|h| cell(h, item.iSubItem as usize));
                    let mut text: Vec<u16> = text.unwrap_or_default().encode_utf16().collect();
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
                            if h.is_down() {
                                cd.clrText = RED;
                            } else if h.status == Status::Waiting {
                                cd.clrText = GREY;
                            }
                        }
                        CDRF_NEWFONT as LRESULT
                    }
                    _ => CDRF_DODEFAULT as LRESULT,
                }
            }
            LVN_COLUMNCLICK => {
                self.sort_by(unsafe { (*(l as *const NMLISTVIEW)).iSubItem } as usize);
                0
            }
            LVN_GETEMPTYMARKUP => {
                let m = unsafe { &mut *(l as *mut NMLVEMPTYMARKUP) };
                m.dwFlags = EMF_CENTERED;
                let text = if send(self.only_down, BM_GETCHECK, 0, 0) == BST_CHECKED as isize {
                    "Erişilemeyen host yok"
                } else {
                    "Excel'de hostname ve IP hücrelerini kopyalayıp buraya Ctrl+V ile yapıştırın ya da yukarıdan elle ekleyin"
                };
                let text = wide(text);
                m.szMarkup[..text.len()].copy_from_slice(&text);
                1
            }
            NM_RCLICK => {
                self.context_menu();
                0
            }
            _ => 0,
        }
    }
}

unsafe extern "system" fn wndproc(wnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_SIZE => with_app(|a| { a.layout(); 0 }),
        WM_TIMER => with_app(|a| { a.refresh(); 0 }),
        WM_COMMAND => with_app(|a| { a.command(w & 0xffff, (w >> 16) as u32); 0 }),
        WM_NOTIFY => with_app(|a| unsafe { a.notify(l) }),
        WM_GETMINMAXINFO => with_app(|a| {
            unsafe { (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 900 * a.dpi / 96, y: 300 * a.dpi / 96 } };
            0
        }),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            Some(0)
        }
        _ => None,
    };
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(wnd, msg, w, l) })
}

fn cell(h: &Host, col: usize) -> String {
    let started = h.ok + h.failed > 0;
    let num = |v: u32| if started { v.to_string() } else { String::new() };
    let ok_only = |v: u32| if h.ok > 0 { v.to_string() } else { String::new() };
    let decimal = |v: Option<f64>| v.map(|v| format!("{v:.1}").replace('.', ",")).unwrap_or_default();
    match col {
        0 => h.name.clone(),
        1 => h.ip.map(|i| i.to_string()).unwrap_or_default(),
        2 => match h.status {
            Status::Waiting => "Bekliyor".into(),
            Status::Up => "Erişiliyor".into(),
            Status::DnsError => "DNS bulunamadı".into(),
            Status::Failed(code) => net::error_text(code),
        },
        3 => h.last.map(|r| r.ms.to_string()).unwrap_or_default(),
        4 => num(h.ok),
        5 => num(h.failed),
        6 => decimal(h.loss()),
        7 => num(h.streak),
        8 => decimal(h.avg()),
        9 => ok_only(h.min_ms),
        10 => ok_only(h.max_ms),
        11 => h.last.map(|r| r.ttl.to_string()).unwrap_or_default(),
        12 => stamp(h.last_ok),
        13 => stamp(h.last_fail),
        _ => String::new(),
    }
}

fn stamp(s: Option<Stamp>) -> String {
    s.map(|[y, mo, d, h, mi, s]| format!("{d:02}.{mo:02}.{y} {h:02}:{mi:02}:{s:02}")).unwrap_or_default()
}

fn compare(a: &Host, b: &Host, col: usize) -> Ordering {
    let float = |x: Option<f64>, y: Option<f64>| x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    match col {
        0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        1 => a.ip.cmp(&b.ip),
        2 => a.status.cmp(&b.status),
        3 => a.last.map(|r| r.ms).cmp(&b.last.map(|r| r.ms)),
        4 => a.ok.cmp(&b.ok),
        5 => a.failed.cmp(&b.failed),
        6 => float(a.loss(), b.loss()),
        7 => a.streak.cmp(&b.streak),
        8 => float(a.avg(), b.avg()),
        9 => a.min_ms.cmp(&b.min_ms),
        10 => a.max_ms.cmp(&b.max_ms),
        11 => a.last.map(|r| r.ttl).cmp(&b.last.map(|r| r.ttl)),
        12 => a.last_ok.cmp(&b.last_ok),
        _ => a.last_fail.cmp(&b.last_fail),
    }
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

fn set_clipboard(wnd: HWND, text: &str) -> bool {
    let units = wide(text);
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
        if mem.is_null() || !open_clipboard(wnd) {
            return false;
        }
        let ptr = GlobalLock(mem).cast::<u16>();
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
        GlobalUnlock(mem);
        EmptyClipboard();
        let ok = !SetClipboardData(CF_UNICODETEXT, mem).is_null();
        CloseClipboard();
        ok
    }
}
