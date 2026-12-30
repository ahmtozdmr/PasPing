//! İçe aktarılan Excel'de birden çok IP sütunu varsa: hangileri pinglensin?

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

use crate::book::IpColumn;
use crate::dialog::{Dialog, ID_CANCEL, ID_OK, Owner, add_row, is_checked};

thread_local! {
    static LIST: Cell<HWND> = const { Cell::new(null_mut()) };
    static COUNT: Cell<usize> = const { Cell::new(0) };
    static CHOSEN: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    /// Kapanınca: Tamam dendi mi
    static RESULT: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Seçilenleri sütunlara işler; vazgeçilirse `false` döner.
pub fn show(owner: Owner, columns: &mut [IpColumn]) -> bool {
    let d = Dialog::new(owner, w!("PasPingColumns"), "Hangi sütunlardaki IP'ler pinglensin?", 560, 300, Some(wndproc));
    let list = d.check_list(100, [10, 10, 540, 210], &[("Sütun", 200), ("Hücre", 60), ("Farklı IP", 75), ("İlk IP", 170)]);
    for (i, c) in columns.iter().enumerate() {
        add_row(list, i, &[c.label.clone(), c.cells.to_string(), c.different().to_string(), c.first.to_string()], c.on);
    }
    d.child(w!("STATIC"), "Gateway gibi tekrar eden sütunlar işaretsiz gelir.", 0, 0, [10, 230, 540, 18]);
    d.child(w!("BUTTON"), "Tamam", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, ID_OK, [324, 260, 110, 28]);
    d.child(w!("BUTTON"), "İptal", WS_TABSTOP, ID_CANCEL, [440, 260, 110, 28]);
    LIST.set(list);
    COUNT.set(columns.len());
    RESULT.set(None);

    // İşaretler pencere kapanınca okunamaz; Tamam denince saklanır.
    CHOSEN.set(Vec::new());
    d.run(list, || RESULT.get().is_some(), |_| false);
    let accepted = RESULT.get() == Some(true);
    if accepted {
        columns.iter_mut().zip(CHOSEN.take()).for_each(|(c, on)| c.on = on);
    }
    accepted
}

unsafe extern "system" fn wndproc(wnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match (msg, w & 0xffff) {
        (WM_COMMAND, ID_OK) => {
            let chosen: Vec<bool> = (0..COUNT.get()).map(|i| is_checked(LIST.get(), i)).collect();
            // Hiçbiri seçilmediyse pencere açık kalır.
            if chosen.contains(&true) {
                CHOSEN.set(chosen);
                RESULT.set(Some(true));
            }
            0
        }
        (WM_COMMAND, ID_CANCEL) | (WM_CLOSE, _) => {
            RESULT.set(Some(false));
            0
        }
        _ => unsafe { DefWindowProcW(wnd, msg, w, l) },
    }
}
