//! Message boxes: the one way to tell a user something before the client
//! shows, or when it never will.

use std::ptr;

use pengu_common::log_error;
use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_YESNO, MESSAGEBOX_STYLE, MessageBoxW};

use crate::wide::nul_terminated;

pub(crate) use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_TOPMOST,
};

/// Show `text` and wait for the user to close it.
pub(crate) fn alert(caption: &str, text: &str, style: MESSAGEBOX_STYLE) {
    show(caption, text, style);
}

/// Ask `text` with Yes and No, and wait: whether the user said yes.
pub(crate) fn confirm(caption: &str, text: &str) -> bool {
    show(caption, text, MB_ICONWARNING | MB_YESNO | MB_TOPMOST) == IDYES
}

fn show(caption: &str, text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    let caption = nul_terminated(caption);
    let text = nul_terminated(text);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(ptr::null_mut(), text.as_ptr(), caption.as_ptr(), style) }
}

/// Show `text` from a thread of its own, without waiting.
///
/// For `DllMain`, which runs under the loader lock: a box shown there would
/// hold the lock, and the client's start with it, until the user closed it.
/// The thread starts once `DllMain` returns.
pub(crate) fn alert_later(caption: &'static str, text: &'static str, style: MESSAGEBOX_STYLE) {
    let spawned = std::thread::Builder::new()
        .name("pengu-alert".into())
        .spawn(move || alert(caption, text, style));
    if let Err(error) = spawned {
        log_error!("dialog: not shown, text={text:?}, error={error}");
    }
}
