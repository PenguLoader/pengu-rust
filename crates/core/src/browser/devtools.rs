//! DevTools for the main browser, in a window of its own. Its client is the
//! core's, so it keeps its own scale rather than the one the client gives
//! its pages, and zooms with Ctrl and `+`, `-` or `0`.

use std::collections::BTreeMap;
use std::ffi::{c_int, c_void};
use std::mem;
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use pengu_cef::{CefString, Ref, UserFreeString, call, implement};
use pengu_cef_sys::{
    _cef_browser_settings_t, _cef_browser_t, _cef_client_t, _cef_keyboard_handler_t,
    _cef_life_span_handler_t, _cef_window_info_t, MSG, cef_key_event_t, cef_rect_t, cef_string_t,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, ICON_BIG, ICON_SMALL, SWP_FRAMECHANGED, SWP_NOMOVE, SendMessageW, SetWindowPos,
    WM_GETICON, WM_SETICON, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

use super::hotkeys::{self, Key, Zoom};
use super::setup;
use crate::userinfo::without_userinfo;
use crate::{config, window};

/// The DevTools windows open, by the identifier of the browser each one
/// inspects.
static WINDOWS: Mutex<BTreeMap<c_int, usize>> = Mutex::new(BTreeMap::new());

fn windows() -> MutexGuard<'static, BTreeMap<c_int, usize>> {
    WINDOWS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Show DevTools for `browser`, or bring its window to the front if it is
/// open. Nothing unless `use_devtools` is on.
pub(super) fn open(browser: &Ref<_cef_browser_t>) {
    if !config::config().options.use_devtools {
        return;
    }
    // SAFETY: a live browser.
    let inspected = unsafe { call!(browser.get_identifier()) };
    let open = windows().get(&inspected).copied();
    if let Some(window) = open {
        window::make_foreground(window as HWND);
        return;
    }
    // SAFETY: a live browser; its host comes back owned.
    let Some(host) = (unsafe { Ref::from_raw(call!(browser.get_host())) }) else {
        return;
    };
    // SAFETY: a live host.
    let client_window = unsafe { call!(host.get_window_handle()) }.cast::<c_void>();
    let title = CefString::new(&format!(
        "League Client DevTools - {}",
        without_userinfo(&inspected_url(browser))
    ));
    let info = _cef_window_info_t {
        ex_style: WS_EX_APPWINDOW,
        style: WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE,
        // Next to the client's window, a little down and to the right.
        bounds: window::rect(client_window).map_or_else(cef_rect_t::default, |rect| cef_rect_t {
            x: rect.left + 100,
            y: rect.top + 100,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
        }),
        // Borrowed for the call, which copies it.
        window_name: borrowed(&title),
        ..Default::default()
    };
    let settings = _cef_browser_settings_t {
        size: mem::size_of::<_cef_browser_settings_t>(),
        ..Default::default()
    };
    let client = Client { inspected }.into_cef();
    // SAFETY: a live host, given structures it copies and the client's
    // reference, which it keeps.
    unsafe {
        call!(host.show_dev_tools(&info, client.into_raw(), &settings, ptr::null()));
    }
}

/// The URL of `browser`'s focused frame, or `about:blank`.
fn inspected_url(browser: &Ref<_cef_browser_t>) -> String {
    // SAFETY: a live browser; its frame comes back owned.
    let url = unsafe { Ref::from_raw(call!(browser.get_focused_frame())) }
        .map(|frame| {
            // SAFETY: a live frame; its URL comes back owned.
            let url = unsafe { UserFreeString::from_raw(call!(frame.get_url())) };
            url.as_str().to_string_lossy()
        })
        .unwrap_or_default();
    if url.is_empty() {
        "about:blank".to_owned()
    } else {
        url
    }
}

/// `string`'s units, borrowed: no destructor, so CEF never frees them.
fn borrowed(string: &CefString) -> cef_string_t {
    let raw = string.as_raw();
    cef_string_t {
        str_: raw.str_,
        length: raw.length,
        dtor: None,
    }
}

/// The DevTools browser's client: its life span and its keyboard.
struct Client {
    inspected: c_int,
}

implement! {
    impl _cef_client_t for Client {
        fn get_life_span_handler(&self) -> *mut _cef_life_span_handler_t {
            LifeSpan { inspected: self.inspected }.into_cef().into_raw()
        }

        fn get_keyboard_handler(&self) -> *mut _cef_keyboard_handler_t {
            Keyboard.into_cef().into_raw()
        }
    }
}

/// When the DevTools window comes and goes.
struct LifeSpan {
    inspected: c_int,
}

implement! {
    impl _cef_life_span_handler_t for LifeSpan {
        fn on_after_created(&self, browser: *mut _cef_browser_t) {
            // SAFETY: CEF hands over a reference to the DevTools browser.
            let Some(browser) = (unsafe { Ref::from_raw(browser) }) else {
                return;
            };
            // SAFETY: a live browser; its host comes back owned.
            let Some(host) = (unsafe { Ref::from_raw(call!(browser.get_host())) }) else {
                return;
            };
            // SAFETY: a live host.
            let window = unsafe { call!(host.get_window_handle()) }.cast::<c_void>();
            windows().insert(self.inspected, window as usize);
            // SAFETY: a live host.
            unsafe { call!(host.set_zoom_level(window::scaling(window) - 1.0)) };
            dress(window);
        }

        fn on_before_close(&self, browser: *mut _cef_browser_t) {
            // SAFETY: CEF hands over a reference to the browser, which is not
            // needed.
            drop(unsafe { Ref::from_raw(browser) });
            windows().remove(&self.inspected);
        }
    }
}

/// Dress a DevTools window as the client's: its icon, and a dark frame when
/// Windows is dark.
fn dress(window: HWND) {
    if let Some(main) = setup::main_window() {
        // SAFETY: windows of this process; an icon handle passes as is.
        unsafe {
            let icon = SendMessageW(main, WM_GETICON, ICON_BIG as usize, 0);
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, icon);
            SendMessageW(window, WM_SETICON, ICON_BIG as usize, icon);
        }
    }
    if window::is_dark_theme() {
        window::set_theme(window, true);
    }
    let mut client = RECT::default();
    // SAFETY: a window handle, and a rectangle the call fills.
    if unsafe { GetClientRect(window, &mut client) } != 0 {
        // A resize, as the C++ core made, so that the page fills the frame.
        // SAFETY: a window handle, not moved.
        unsafe {
            SetWindowPos(
                window,
                ptr::null_mut(),
                0,
                0,
                client.right - 5,
                client.bottom,
                SWP_NOMOVE | SWP_FRAMECHANGED,
            )
        };
    }
}

/// The DevTools window's keys: Ctrl with `+`, `-` or `0` zooms.
struct Keyboard;

implement! {
    impl _cef_keyboard_handler_t for Keyboard {
        fn on_pre_key_event(
            &self,
            browser: *mut _cef_browser_t,
            event: *const cef_key_event_t,
            _os_event: *mut MSG,
            _is_keyboard_shortcut: *mut c_int,
        ) -> c_int {
            // SAFETY: CEF hands over a reference to the browser.
            let Some(browser) = (unsafe { Ref::from_raw(browser) }) else {
                return 0;
            };
            // SAFETY: the event, alive for the call.
            let step = unsafe { event.as_ref() }
                .map(Key::from_event)
                .and_then(hotkeys::zoom);
            let Some(step) = step else {
                return 0;
            };
            // SAFETY: a live browser; its host comes back owned.
            let Some(host) = (unsafe { Ref::from_raw(call!(browser.get_host())) }) else {
                return 0;
            };
            // SAFETY: a live host, for each call.
            unsafe {
                let level = match step {
                    Zoom::In => call!(host.get_zoom_level()) + 0.1,
                    Zoom::Out => call!(host.get_zoom_level()) - 0.1,
                    Zoom::Reset => window::scaling(call!(host.get_window_handle()).cast()) - 1.0,
                };
                call!(host.set_zoom_level(level));
            }
            1
        }
    }
}
