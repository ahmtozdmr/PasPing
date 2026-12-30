//! Küçük pencerelerin ortak kısmı: pencereyi ve denetimleri kurar, kapanana kadar bekler.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH, HFONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::ui::{send, wide};

// IsDialogMessageW Enter ve Esc için bu kimlikleri gönderir.
pub const ID_OK: usize = 1;
pub const ID_CANCEL: usize = 2;

/// Pencerelerin sahibinden aldığı görünüm
#[derive(Clone, Copy)]
pub struct Owner {
    pub wnd: HWND,
    pub font: HFONT,
    pub dpi: i32,
}

pub struct Dialog {
    wnd: HWND,
    owner: Owner,
}

impl Dialog {
    /// Ölçüler 96 dpi içindir. `proc` WM_COMMAND ve WM_CLOSE'u işler.
    pub fn new(owner: Owner, class: *const u16, title: &str, width: i32, height: i32, proc: WNDPROC) -> Self {
        let px = |v: i32| v * owner.dpi / 96;
        unsafe {
            let inst = GetModuleHandleW(null());
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: proc,
                hInstance: inst,
                hIcon: LoadIconW(inst, 1 as *const u16),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_BTNFACE + 1) as usize as HBRUSH,
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc); // ikinci açılışta zaten kayıtlıdır

            let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
            let mut size = RECT { left: 0, top: 0, right: px(width), bottom: px(height) };
            AdjustWindowRectEx(&mut size, style, 0, WS_EX_DLGMODALFRAME);
            let mut at = RECT::default();
            GetWindowRect(owner.wnd, &mut at);
            let wnd = CreateWindowExW(
                WS_EX_DLGMODALFRAME, class, wide(title).as_ptr(), style,
                at.left + px(120), at.top + px(60), size.right - size.left, size.bottom - size.top,
                owner.wnd, null_mut(), inst, null(),
            );
            Self { wnd, owner }
        }
    }

    /// `at`: sol, üst, genişlik, yükseklik
    pub fn child(&self, class: *const u16, text: &str, style: u32, id: usize, at: [i32; 4]) -> HWND {
        let [x, y, w, h] = at.map(|v| v * self.owner.dpi / 96);
        let edge = if class == w!("BUTTON") || class == w!("STATIC") { 0 } else { WS_EX_CLIENTEDGE };
        unsafe {
            let c = CreateWindowExW(
                edge, class, wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
                x, y, w, h, self.wnd, id as HMENU, GetModuleHandleW(null()), null(),
            );
            send(c, WM_SETFONT, self.owner.font as usize, 1);
            c
        }
    }

    /// İşaret kutulu liste; sütunlar: başlık, genişlik
    pub fn check_list(&self, id: usize, at: [i32; 4], columns: &[(&str, i32)]) -> HWND {
        let list = self.child(WC_LISTVIEWW, "", WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS, id, at);
        let ex = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT;
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
        for (i, (title, width)) in columns.iter().enumerate() {
            let mut t = wide(title);
            let c = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: width * self.owner.dpi / 96, pszText: t.as_mut_ptr(), ..Default::default() };
            send(list, LVM_INSERTCOLUMNW, i, &raw const c as isize);
        }
        list
    }

    /// `done` olana kadar bekler, sonra pencereyi kapatır. `key` tuşu kendisi işlediyse `true` döner.
    pub fn run(self, focus: HWND, done: impl Fn() -> bool, key: impl Fn(u16) -> bool) {
        unsafe {
            EnableWindow(self.owner.wnd, 0);
            ShowWindow(self.wnd, SW_SHOW);
            SetFocus(focus);
            let mut msg = MSG::default();
            while !done() {
                if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                    PostQuitMessage(0);
                    break;
                }
                let handled = msg.message == WM_KEYDOWN && key(msg.wParam as u16);
                if !handled && IsDialogMessageW(self.wnd, &msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            // Sahip pencere, bu pencere yok edilmeden etkinleşmeli; yoksa öne başka program gelir.
            EnableWindow(self.owner.wnd, 1);
            DestroyWindow(self.wnd);
            SetFocus(self.owner.wnd);
        }
    }
}

/// Listeye bir satır ekler.
pub fn add_row(list: HWND, index: usize, cells: &[String], on: bool) {
    for (col, text) in cells.iter().enumerate() {
        let mut t = wide(text);
        let item = LVITEMW { mask: LVIF_TEXT, iItem: index as i32, iSubItem: col as i32, pszText: t.as_mut_ptr(), ..Default::default() };
        send(list, if col == 0 { LVM_INSERTITEMW } else { LVM_SETITEMW }, 0, &raw const item as isize);
    }
    let item = LVITEMW { state: if on { 2 << 12 } else { 1 << 12 }, stateMask: LVIS_STATEIMAGEMASK, ..Default::default() };
    send(list, LVM_SETITEMSTATE, index, &raw const item as isize);
}

pub fn is_checked(list: HWND, index: usize) -> bool {
    send(list, LVM_GETITEMSTATE, index, LVIS_STATEIMAGEMASK as isize) >> 12 == 2
}
