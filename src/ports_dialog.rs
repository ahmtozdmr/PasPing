//! "Portlar" penceresi: işaretli portlar kontrol edilir, "activemq: 61616" gibi özel port eklenir.

use std::cell::RefCell;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::dialog::{Dialog, ID_CANCEL, ID_OK, Owner, add_row, is_checked};
use crate::ports::{self, Port};
use crate::ui::{send, set_text, window_text};

const ID_LIST: usize = 201;
const ID_INPUT: usize = 202;
const ID_ADD: usize = 203;
const ID_REMOVE: usize = 204;
const ID_STANDARD: usize = 205;
const ID_ALL: usize = 206;
const ID_NONE: usize = 207;

const HINT: &str = "Port eklemek için ad ve numara yazın, örn. activemq: 61616";

#[derive(Default)]
struct State {
    list: HWND,
    input: HWND,
    hint: HWND,
    ports: Vec<Port>,
    accepted: bool,
    done: bool,
}

thread_local!(static STATE: RefCell<State> = RefCell::default());

/// Denetimlerin kopyası; SendMessageW sırasında RefCell ödünç alınmış kalmaz.
fn handles() -> (HWND, HWND, HWND) {
    STATE.with_borrow(|s| (s.list, s.input, s.hint))
}

/// Tamam denirse yeni listeyi döner.
pub fn show(owner: Owner, current: Vec<Port>) -> Option<Vec<Port>> {
    let d = Dialog::new(owner, w!("PasPingPorts"), "Kontrol edilecek portlar", 430, 440, Some(wndproc));
    let (button, tab) = (w!("BUTTON"), WS_TABSTOP);
    let list = d.check_list(ID_LIST, [10, 10, 290, 340], &[("Ad", 170), ("Port", 80)]);
    d.child(button, "Tümünü işaretle", tab, ID_ALL, [310, 10, 110, 28]);
    d.child(button, "İşaretleri kaldır", tab, ID_NONE, [310, 44, 110, 28]);
    d.child(button, "Seçileni sil", tab, ID_REMOVE, [310, 78, 110, 28]);
    d.child(button, "Standart portlar", tab, ID_STANDARD, [310, 112, 110, 28]);
    let input = d.child(w!("EDIT"), "", tab | ES_AUTOHSCROLL as u32, ID_INPUT, [10, 360, 290, 23]);
    send(input, EM_SETCUEBANNER, 1, w!("activemq: 61616") as isize);
    d.child(button, "Ekle", tab, ID_ADD, [310, 358, 110, 28]);
    let hint = d.child(w!("STATIC"), HINT, 0, 0, [10, 388, 410, 16]);
    d.child(button, "Tamam", tab | BS_DEFPUSHBUTTON as u32, ID_OK, [194, 406, 110, 28]);
    d.child(button, "İptal", tab, ID_CANCEL, [310, 406, 110, 28]);
    STATE.set(State { list, input, hint, ..Default::default() });
    fill(current, None);

    d.run(input, || STATE.with_borrow(|s| s.done), |key| {
        let focus = unsafe { GetFocus() };
        if key == VK_RETURN && focus == input && !window_text(input).trim().is_empty() {
            add();
        } else if key == VK_DELETE && focus == list {
            remove();
        } else {
            return false;
        }
        true
    });
    let s = STATE.take();
    s.accepted.then_some(s.ports)
}

/// Listeyi yeniden doldurur; `select` numaralı port seçilip görünür yapılır.
fn fill(ports: Vec<Port>, select: Option<u16>) {
    let list = handles().0;
    send(list, LVM_DELETEALLITEMS, 0, 0);
    for (i, p) in ports.iter().enumerate() {
        add_row(list, i, &[p.name.clone(), p.port.to_string()], p.enabled);
        if select == Some(p.port) {
            let item = LVITEMW { state: LVIS_SELECTED | LVIS_FOCUSED, stateMask: LVIS_SELECTED | LVIS_FOCUSED, ..Default::default() };
            send(list, LVM_SETITEMSTATE, i, &raw const item as isize);
            send(list, LVM_ENSUREVISIBLE, i, 0);
        }
    }
    STATE.with_borrow_mut(|s| s.ports = ports);
}

/// Penceredeki işaretlerle birlikte güncel port listesi
fn current() -> Vec<Port> {
    let list = handles().0;
    let mut ports = STATE.with_borrow(|s| s.ports.clone());
    for (i, p) in ports.iter_mut().enumerate() {
        p.enabled = is_checked(list, i);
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
    let finish = |accepted| STATE.with_borrow_mut(|s| (s.accepted, s.done) = (accepted, true));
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
                    STATE.with_borrow_mut(|s| s.ports = ports);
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
