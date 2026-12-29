//! "Portlar" penceresi: işaretli portlar kontrol edilir, "activemq: 61616" gibi özel port eklenir.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH, HFONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::ports::{self, Port};
use crate::ui::{send, set_text, wide, window_text};

const ID_LIST: usize = 201;
const ID_INPUT: usize = 202;
const ID_ADD: usize = 203;
const ID_REMOVE: usize = 204;
const ID_STANDARD: usize = 205;
const ID_ALL: usize = 206;
const ID_NONE: usize = 207;
// IsDialogMessageW Enter ve Esc için bu kimlikleri gönderir.
const ID_OK: usize = 1;
const ID_CANCEL: usize = 2;

const HINT: &str = "Port eklemek için ad ve numara yazın, örn. activemq: 61616";

#[derive(Default)]
struct Dialog {
    list: HWND,
    input: HWND,
    hint: HWND,
    ports: Vec<Port>,
    accepted: bool,
    done: bool,
}

thread_local!(static DIALOG: RefCell<Dialog> = RefCell::default());

/// Denetimlerin kopyası; SendMessageW sırasında RefCell ödünç alınmış kalmaz.
fn handles() -> (HWND, HWND, HWND) {
    DIALOG.with_borrow(|d| (d.list, d.input, d.hint))
}

/// Tamam denirse yeni listeyi döner.
pub fn show(owner: HWND, font: HFONT, dpi: i32, current: Vec<Port>) -> Option<Vec<Port>> {
    let px = |v: i32| v * dpi / 96;
    unsafe {
        let inst = GetModuleHandleW(null());
        let class = w!("PingViewPorts");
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
        RegisterClassExW(&wc); // ikinci açılışta zaten kayıtlıdır

        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let mut size = RECT { left: 0, top: 0, right: px(430), bottom: px(440) };
        AdjustWindowRectEx(&mut size, style, 0, WS_EX_DLGMODALFRAME);
        let mut at = RECT::default();
        GetWindowRect(owner, &mut at);
        let wnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME, class, w!("Kontrol edilecek portlar"), style,
            at.left + px(120), at.top + px(60), size.right - size.left, size.bottom - size.top,
            owner, null_mut(), inst, null(),
        );
        let child = |class: *const u16, text: &str, style: u32, id: usize, r: [i32; 4]| {
            let ex = if class == w!("BUTTON") || class == w!("STATIC") { 0 } else { WS_EX_CLIENTEDGE };
            let c = CreateWindowExW(
                ex, class, wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
                px(r[0]), px(r[1]), px(r[2]), px(r[3]), wnd, id as HMENU, inst, null(),
            );
            send(c, WM_SETFONT, font as usize, 1);
            c
        };
        let (button, tab) = (w!("BUTTON"), WS_TABSTOP);
        let list = child(WC_LISTVIEWW, "", tab | LVS_REPORT | LVS_SHOWSELALWAYS, ID_LIST, [10, 10, 290, 340]);
        child(button, "Tümünü işaretle", tab, ID_ALL, [310, 10, 110, 28]);
        child(button, "İşaretleri kaldır", tab, ID_NONE, [310, 44, 110, 28]);
        child(button, "Seçileni sil", tab, ID_REMOVE, [310, 78, 110, 28]);
        child(button, "Standart portlar", tab, ID_STANDARD, [310, 112, 110, 28]);
        let input = child(w!("EDIT"), "", tab | ES_AUTOHSCROLL as u32, ID_INPUT, [10, 360, 290, 23]);
        send(input, EM_SETCUEBANNER, 1, w!("activemq: 61616") as isize);
        child(button, "Ekle", tab, ID_ADD, [310, 358, 110, 28]);
        let hint = child(w!("STATIC"), HINT, 0, 0, [10, 388, 410, 16]);
        child(button, "Tamam", tab | BS_DEFPUSHBUTTON as u32, ID_OK, [194, 406, 110, 28]);
        child(button, "İptal", tab, ID_CANCEL, [310, 406, 110, 28]);

        let ex = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT;
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
        for (i, (title, width)) in [("Ad", 170), ("Port", 80)].into_iter().enumerate() {
            let mut t = wide(title);
            let c = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: px(width), pszText: t.as_mut_ptr(), ..Default::default() };
            send(list, LVM_INSERTCOLUMNW, i, &raw const c as isize);
        }
        DIALOG.set(Dialog { list, input, hint, ..Default::default() });
        fill(current, None);

        EnableWindow(owner, 0);
        ShowWindow(wnd, SW_SHOW);
        SetFocus(input);
        let mut msg = MSG::default();
        while !DIALOG.with_borrow(|d| d.done) {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                PostQuitMessage(0);
                break;
            }
            let key = |k: u16| msg.message == WM_KEYDOWN && msg.wParam == usize::from(k);
            if key(VK_RETURN) && GetFocus() == input && !window_text(input).trim().is_empty() {
                add();
            } else if key(VK_DELETE) && GetFocus() == list {
                remove();
            } else if IsDialogMessageW(wnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Sahip pencere, bu pencere yok edilmeden etkinleşmeli; yoksa öne başka program gelir.
        EnableWindow(owner, 1);
        DestroyWindow(wnd);
        SetFocus(owner);
    }
    let d = DIALOG.take();
    d.accepted.then_some(d.ports)
}

/// Listeyi yeniden doldurur; `select` numaralı port seçilip görünür yapılır.
fn fill(ports: Vec<Port>, select: Option<u16>) {
    let list = handles().0;
    send(list, LVM_DELETEALLITEMS, 0, 0);
    for (i, p) in ports.iter().enumerate() {
        for (col, text) in [p.name.clone(), p.port.to_string()].iter().enumerate() {
            let mut t = wide(text);
            let item = LVITEMW { mask: LVIF_TEXT, iItem: i as i32, iSubItem: col as i32, pszText: t.as_mut_ptr(), ..Default::default() };
            send(list, if col == 0 { LVM_INSERTITEMW } else { LVM_SETITEMW }, 0, &raw const item as isize);
        }
        check(list, i, p.enabled);
        if select == Some(p.port) {
            let item = LVITEMW { state: LVIS_SELECTED | LVIS_FOCUSED, stateMask: LVIS_SELECTED | LVIS_FOCUSED, ..Default::default() };
            send(list, LVM_SETITEMSTATE, i, &raw const item as isize);
            send(list, LVM_ENSUREVISIBLE, i, 0);
        }
    }
    DIALOG.with_borrow_mut(|d| d.ports = ports);
}

fn check(list: HWND, index: usize, on: bool) {
    let item = LVITEMW { state: if on { 2 << 12 } else { 1 << 12 }, stateMask: LVIS_STATEIMAGEMASK, ..Default::default() };
    send(list, LVM_SETITEMSTATE, index, &raw const item as isize);
}

/// Penceredeki işaretlerle birlikte güncel port listesi
fn current() -> Vec<Port> {
    let list = handles().0;
    let mut ports = DIALOG.with_borrow(|d| d.ports.clone());
    for (i, p) in ports.iter_mut().enumerate() {
        p.enabled = send(list, LVM_GETITEMSTATE, i, LVIS_STATEIMAGEMASK as isize) >> 12 == 2;
    }
    ports
}

/// Kutudaki portları ekler; yazılan anlaşılamazsa `false` döner.
fn add() -> bool {
    let (_, input, hint) = handles();
    match ports::parse(&window_text(input)) {
        Ok(new) => {
            let last = new.last().map(|p| p.port);
            let mut all = current();
            ports::merge(&mut all, new);
            fill(all, last);
            set_text(input, "");
            set_text(hint, HINT);
            true
        }
        Err(bad) => {
            set_text(hint, &format!("\"{bad}\" anlaşılamadı. Örnek: activemq: 61616 (1-65535)"));
            unsafe { SetFocus(input) };
            false
        }
    }
}

fn remove() {
    let list = handles().0;
    let mut index = 0;
    let mut ports = current();
    ports.retain(|_| {
        index += 1;
        send(list, LVM_GETITEMSTATE, index - 1, LVIS_SELECTED as isize) == 0
    });
    fill(ports, None);
}

fn set_all(on: bool) {
    let mut ports = current();
    ports.iter_mut().for_each(|p| p.enabled = on);
    fill(ports, None);
}

unsafe extern "system" fn wndproc(wnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let finish = |accepted| DIALOG.with_borrow_mut(|d| (d.accepted, d.done) = (accepted, true));
    match msg {
        WM_COMMAND => {
            match w & 0xffff {
                ID_ADD => _ = add(),
                ID_REMOVE => remove(),
                ID_ALL => set_all(true),
                ID_NONE => set_all(false),
                ID_STANDARD => {
                    let mut ports = current();
                    let missing = ports::standard().into_iter().filter(|s| ports.iter().all(|p| p.port != s.port)).collect();
                    ports::merge(&mut ports, missing);
                    fill(ports, None);
                }
                // Kutuda "Ekle" denmeden bırakılmış port da eklenir.
                ID_OK if add() => {
                    let ports = current();
                    DIALOG.with_borrow_mut(|d| d.ports = ports);
                    finish(true);
                }
                ID_CANCEL => finish(false),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            finish(false);
            0
        }
        _ => unsafe { DefWindowProcW(wnd, msg, w, l) },
    }
}
