//! The client's window, set up once the main browser exists: the page made
//! to show the window behind it (`use_transparency`), a dark frame, a shadow
//! and rounded corners (`use_decorations`), and silent mode.
//!
//! CEF puts its browser's window in the client's, and Chromium's in that:
//!
//! ```text
//! RCLIENT                  the client's top-level window
//!   CefBrowserWindow       CEF's, from create_browser
//!     Chrome_WidgetWin_0   Chromium's, which draws the page
//! ```
//!
//! Chromium's moves up to be the client's direct child, and CEF's is hidden,
//! so a transparent page shows the client's own window and any backdrop on
//! it, as an Electron app's does.

use std::ffi::c_void;
use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use pengu_cef::{Ref, call};
use pengu_cef_sys::_cef_browser_t;
use pengu_common::{guard, log_debug, log_error, log_info};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, FindWindowExW, GA_ROOT, GWLP_WNDPROC, GetAncestor, GetWindowLongPtrW,
    HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SHOW_WINDOW_CMD, SW_HIDE, SW_SHOW, SW_SHOWNA,
    SW_SHOWNOACTIVATE, SetParent, SetWindowLongPtrW, ShowWindow, WINDOWPOS, WM_WINDOWPOSCHANGING,
    WNDPROC,
};

use windows_sys::core::BOOL;

use crate::config;
use crate::wide::nul_terminated;
use crate::window;

/// The client's top-level window, once set up; zero before.
static MAIN: AtomicUsize = AtomicUsize::new(0);

/// The client's top-level window, once it is set up.
pub(super) fn main_window() -> Option<HWND> {
    let window = MAIN.load(Ordering::Acquire);
    (window != 0).then_some(window as HWND)
}

fn is_main(window: HWND) -> bool {
    window as usize == MAIN.load(Ordering::Acquire)
}

/// Set the client's window up around `browser`, the main one, once.
pub(super) fn set_up(browser: &Ref<_cef_browser_t>) {
    if MAIN.load(Ordering::Acquire) != 0 {
        return;
    }
    // SAFETY: a live browser; its host comes back owned.
    let Some(host) = (unsafe { Ref::from_raw(call!(browser.get_host())) }) else {
        log_error!("window: not set up, the main browser has no host");
        return;
    };
    // SAFETY: a live host.
    let browser_window = unsafe { call!(host.get_window_handle()) }.cast::<c_void>();
    // SAFETY: a window handle, or null, for which the call returns null.
    let root = unsafe { GetAncestor(browser_window, GA_ROOT) };
    if root.is_null()
        || MAIN
            .compare_exchange(0, root as usize, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return;
    }

    let options = &config::config().options;
    if options.use_transparency {
        show_through(browser_window, root);
    }
    // Not part of either switch: a dark frame also makes Windows 11's
    // backdrops render dark.
    window::set_theme(root, true);
    if options.use_decorations {
        window::enable_shadow(root);
    }
    if options.silent_mode {
        silence(root);
    }
    log_info!("window: the client's window is set up");
}

/// Move Chromium's window out of CEF's, `browser_window`, to be a direct
/// child of `root`, and hide CEF's: a transparent page then shows `root`.
fn show_through(browser_window: HWND, root: HWND) {
    let class = nul_terminated("Chrome_WidgetWin_0");
    // SAFETY: a window handle and a NUL-terminated class name.
    let widget =
        unsafe { FindWindowExW(browser_window, ptr::null_mut(), class.as_ptr(), ptr::null()) };
    if widget.is_null() {
        // CEF's window stays, or the page would vanish with it.
        log_error!("window: the page is not transparent, Chromium's window is not found");
        return;
    }
    // SAFETY: windows of this process.
    unsafe {
        ShowWindow(browser_window, SW_HIDE);
        SetParent(widget, root);
    }
}

/// Silent mode: the client's window shows without taking the focus, and is
/// never made topmost.
fn silence(window: HWND) {
    let hooks = [
        (
            "ShowWindow",
            c"ShowWindow",
            install_show_window as fn(Export) -> Result<(), String>,
        ),
        ("SetWindowPos", c"SetWindowPos", install_set_window_pos),
    ];
    for (name, symbol, install) in hooks {
        let result = user32_export(symbol)
            .ok_or_else(|| "user32 lacks it".to_owned())
            .and_then(install);
        match result {
            Ok(()) => log_debug!("window: {name} hooked"),
            Err(error) => log_error!("window: silent mode lacks {name}, error={error}"),
        }
    }
    subclass(window);
}

/// What `GetProcAddress` returns, before it is given its type.
type Export = unsafe extern "system" fn() -> isize;

fn user32_export(name: &std::ffi::CStr) -> Option<Export> {
    let user32 = nul_terminated("user32.dll");
    // SAFETY: a NUL-terminated name; the core imports from user32, so it is
    // loaded, and these are its own exports rather than this DLL's imports.
    unsafe { GetProcAddress(GetModuleHandleW(user32.as_ptr()), name.as_ptr().cast()) }
}

fn install_show_window(export: Export) -> Result<(), String> {
    // SAFETY: user32's ShowWindow, of the hook's type, patched while the
    // client runs: the engine writes the entry last.
    unsafe { show_window::install(mem::transmute::<Export, show_window::Fn>(export)) }
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn install_set_window_pos(export: Export) -> Result<(), String> {
    // SAFETY: user32's SetWindowPos, as above.
    unsafe { set_window_pos::install(mem::transmute::<Export, set_window_pos::Fn>(export)) }
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pengu_hook::export_hook! {
    /// user32's `ShowWindow`, in silent mode: the client's window shows
    /// without taking the focus.
    unsafe extern "system" fn show_window(window: HWND, command: SHOW_WINDOW_CMD) -> BOOL
    |original| {
        let command = if is_main(window) && (command == SW_SHOWNOACTIVATE || command == SW_SHOW) {
            SW_SHOWNA
        } else {
            command
        };
        original(window, command)
    }
}

pengu_hook::export_hook! {
    /// user32's `SetWindowPos`, in silent mode: the client's window is not
    /// made topmost.
    unsafe extern "system" fn set_window_pos(
        window: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: SET_WINDOW_POS_FLAGS,
    ) -> BOOL
    |original| {
        if is_main(window) && insert_after == HWND_TOPMOST {
            return 1;
        }
        original(window, insert_after, x, y, width, height, flags)
    }
}

/// The client's window procedure, before silent mode's.
static PROCEDURE: AtomicUsize = AtomicUsize::new(0);

/// Put silent mode's window procedure before the client's, which keeps the
/// window from being made topmost from outside the client.
fn subclass(window: HWND) {
    // SAFETY: a window of this process.
    let previous = unsafe { GetWindowLongPtrW(window, GWLP_WNDPROC) };
    PROCEDURE.store(previous.cast_unsigned(), Ordering::SeqCst);
    let ours: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT = procedure;
    // SAFETY: as above, with a procedure of this DLL, which stays loaded.
    let replaced =
        unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, (ours as usize).cast_signed()) };
    if replaced == 0 {
        log_error!("window: silent mode lacks its window procedure");
    } else if replaced != previous {
        // Another procedure came in between: that one is the original.
        PROCEDURE.store(replaced.cast_unsigned(), Ordering::SeqCst);
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guard(
        "window: silent mode's window procedure",
        || previous(window, message, wparam, lparam),
        || {
            if message == WM_WINDOWPOSCHANGING {
                // SAFETY: this message's lparam is the position about to be
                // set, which the procedure may change.
                if let Some(position) = unsafe { (lparam as *mut WINDOWPOS).as_mut() } {
                    if position.hwndInsertAfter == HWND_TOPMOST {
                        position.hwndInsertAfter = ptr::null_mut();
                        return 1;
                    }
                }
            }
            previous(window, message, wparam, lparam)
        },
    )
}

fn previous(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the window's procedure before ours, as GetWindowLongPtrW gave
    // it: a function of this type, or a handle CallWindowProcW resolves.
    let procedure = unsafe { mem::transmute::<usize, WNDPROC>(PROCEDURE.load(Ordering::SeqCst)) };
    // SAFETY: as Windows calls a window procedure.
    unsafe { CallWindowProcW(procedure, window, message, wparam, lparam) }
}
