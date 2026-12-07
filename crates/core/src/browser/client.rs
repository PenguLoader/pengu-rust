//! The main browser's client, hooked as the browser is created: its life
//! span, to set the window up; its keyboard, for the hotkeys; and its
//! messages, for the `@` ones the main page's natives send.

use std::ffi::c_int;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use pengu_cef::{CefString, Ref, UserFreeString, call};
use pengu_cef_sys::{
    _cef_browser_t, _cef_client_t, _cef_frame_t, _cef_keyboard_handler_t, _cef_life_span_handler_t,
    _cef_process_message_t, MSG, PID_RENDERER, VTYPE_NULL, cef_key_event_t, cef_process_id_t,
};
use pengu_common::log_error;

use super::hotkeys::{self, Action, Key};
use super::{devtools, setup};
use crate::{config, dialog, window};

/// Hook the members of `client`, the main browser's, before CEF sees it.
pub(super) fn hook(client: *mut _cef_client_t) {
    // SAFETY: the main browser's client, which CEF has not seen yet.
    let Some(client) = (unsafe { client.as_mut() }) else {
        return;
    };
    let mut hooked = vec![
        (
            "life span",
            get_life_span_handler::install(&mut client.get_life_span_handler),
        ),
        (
            "messages",
            on_process_message_received::install(&mut client.on_process_message_received),
        ),
    ];
    if config::config().options.use_hotkeys {
        hooked.push((
            "keyboard",
            get_keyboard_handler::install(&mut client.get_keyboard_handler),
        ));
    }
    for (what, result) in hooked {
        if let Err(error) = result {
            log_error!("browser: the main client's {what} is not hooked, error={error}");
        }
    }
}

/// Log a handler left unhooked once: CEF asks for handlers on every event.
fn report_once(reported: &AtomicBool, what: &str, error: &dyn std::fmt::Display) {
    if !reported.swap(true, Ordering::Relaxed) {
        log_error!("browser: the main client's {what} is not hooked, error={error}");
    }
}

static LIFE_SPAN_REPORTED: AtomicBool = AtomicBool::new(false);
static KEYBOARD_REPORTED: AtomicBool = AtomicBool::new(false);

pengu_hook::member_hook! {
    /// The main client's `get_life_span_handler`: a hook on the handler's
    /// `on_after_created`.
    unsafe extern "C" fn get_life_span_handler(
        this: *mut _cef_client_t,
    ) -> *mut _cef_life_span_handler_t
    |original| {
        let handler = original(this);
        // SAFETY: the handler just returned, whose reference goes on to CEF;
        // only one of its members changes.
        if let Some(handler) = unsafe { handler.as_mut() } {
            if let Err(error) = on_after_created::install(&mut handler.on_after_created) {
                report_once(&LIFE_SPAN_REPORTED, "life span", &error);
            }
        }
        handler
    }
}

pengu_hook::member_hook! {
    /// The main client's `on_after_created`: the window set up, once the
    /// client's own handler is done.
    unsafe extern "C" fn on_after_created(
        this: *mut _cef_life_span_handler_t,
        browser: *mut _cef_browser_t,
    )
    |original| {
        // SAFETY: the browser just created, which the original is given; a
        // reference of this side's keeps it past that call.
        let kept = unsafe { Ref::from_borrowed(browser) };
        original(this, browser);
        if let Some(browser) = kept {
            setup::set_up(&browser);
        }
    }
}

pengu_hook::member_hook! {
    /// The main client's `get_keyboard_handler`: a hook on the handler's
    /// `on_pre_key_event`.
    unsafe extern "C" fn get_keyboard_handler(
        this: *mut _cef_client_t,
    ) -> *mut _cef_keyboard_handler_t
    |original| {
        let handler = original(this);
        // SAFETY: the handler just returned, whose reference goes on to CEF;
        // only one of its members changes.
        if let Some(handler) = unsafe { handler.as_mut() } {
            if let Err(error) = on_pre_key_event::install(&mut handler.on_pre_key_event) {
                report_once(&KEYBOARD_REPORTED, "keyboard", &error);
            }
        }
        handler
    }
}

pengu_hook::member_hook! {
    /// The main client's `on_pre_key_event`: the hotkeys, before the page
    /// sees them.
    unsafe extern "C" fn on_pre_key_event(
        this: *mut _cef_keyboard_handler_t,
        browser: *mut _cef_browser_t,
        event: *const cef_key_event_t,
        os_event: *mut MSG,
        is_keyboard_shortcut: *mut c_int,
    ) -> c_int
    |original| {
        // SAFETY: the event CEF passes, alive for the call.
        let action = unsafe { event.as_ref() }
            .map(Key::from_event)
            .and_then(hotkeys::action);
        let Some(action) = action else {
            return original(this, browser, event, os_event, is_keyboard_shortcut);
        };
        // SAFETY: the browser the key went to, alive for the call.
        if let Some(target) = unsafe { Ref::from_borrowed(browser) } {
            run(action, &target);
        }
        // Answered here, so the browser's reference, which the original
        // would have been given, ends here.
        // SAFETY: CEF handed this reference over, and nothing else takes it.
        drop(unsafe { Ref::from_raw(browser) });
        1
    }
}

fn run(action: Action, browser: &Ref<_cef_browser_t>) {
    match action {
        Action::DevTools => devtools::open(browser),
        // SAFETY: a live browser.
        Action::Reload => unsafe { call!(browser.reload_ignore_cache()) },
        Action::Restart => {
            if dialog::confirm(
                "Pengu Loader",
                "Do you want to do a full League Client restart?",
            ) {
                restart(browser);
            }
        }
    }
}

/// Have the client restart itself, asked through its own API from its page.
fn restart(browser: &Ref<_cef_browser_t>) {
    // SAFETY: a live browser; its main frame comes back owned.
    let Some(frame) = (unsafe { Ref::from_raw(call!(browser.get_main_frame())) }) else {
        return;
    };
    let code = CefString::new("fetch('/riotclient/kill-and-restart-ux', { method: 'POST' })");
    // SAFETY: a live frame, given a string it copies.
    unsafe { call!(frame.execute_java_script(code.as_raw(), ptr::null(), 1)) };
}

pengu_hook::member_hook! {
    /// The main client's `on_process_message_received`: the `@` messages of
    /// the main page's natives.
    unsafe extern "C" fn on_process_message_received(
        this: *mut _cef_client_t,
        browser: *mut _cef_browser_t,
        frame: *mut _cef_frame_t,
        source_process: cef_process_id_t,
        message: *mut _cef_process_message_t,
    ) -> c_int
    |original| {
        if source_process == PID_RENDERER && answer(browser, message) {
            // Answered here, so the references the original would have been
            // given end here.
            // SAFETY: CEF handed each over, and nothing else takes them.
            drop(unsafe { (Ref::from_raw(browser), Ref::from_raw(frame), Ref::from_raw(message)) });
            return 1;
        }
        original(this, browser, frame, source_process, message)
    }
}

/// Answer `message` if it is one of the core's own: whether it was.
fn answer(browser: *mut _cef_browser_t, message: *mut _cef_process_message_t) -> bool {
    if message.is_null() {
        return false;
    }
    // SAFETY: a live message; its name comes back owned.
    let name = unsafe { UserFreeString::from_raw(call!(message.get_name())) };
    let name = name.as_str();
    if name == "@open-devtools" {
        // SAFETY: the browser the message came from, alive for the call.
        if let Some(browser) = unsafe { Ref::from_borrowed(browser) } {
            devtools::open(&browser);
        }
    } else if name == "@reload-client" {
        if !browser.is_null() {
            // SAFETY: a live browser.
            unsafe { call!(browser.reload_ignore_cache()) };
        }
    } else if name == "@set-window-vibrancy" || name == "@set-window-theme" {
        let options = &config::config().options;
        // A backdrop needs the page to show through: without transparency
        // the message is answered and nothing is applied.
        if name == "@set-window-vibrancy" && !options.use_transparency {
            return true;
        }
        // SAFETY: a live message; its arguments come back owned.
        let arguments = unsafe { Ref::from_raw(call!(message.get_argument_list())) };
        if let (Some(arguments), Some(main)) = (arguments, setup::main_window()) {
            // SAFETY: a live list, for each call; a missing index reads as 0.
            unsafe {
                if name == "@set-window-theme" {
                    window::set_theme(main, call!(arguments.get_bool(0)) != 0);
                } else if call!(arguments.get_type(0)) == VTYPE_NULL {
                    window::clear_vibrancy(main, options.use_decorations);
                } else {
                    let kind = whole(call!(arguments.get_double(0)));
                    let parameter = whole(call!(arguments.get_double(1)));
                    window::apply_vibrancy(main, kind, parameter, options.use_decorations);
                }
            }
        }
    } else {
        return false;
    }
    true
}

/// A number from the page as a `u32`: NaN and below zero as 0, and past the
/// range as its maximum, which is what the cast does.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a saturating cast is the conversion wanted"
)]
fn whole(value: f64) -> u32 {
    value as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_from_the_page_saturates_into_a_u32() {
        assert_eq!(whole(4.0), 4);
        assert_eq!(whole(4_278_190_335.0), 0xFF00_00FF);
        assert_eq!(whole(-1.0), 0);
        assert_eq!(whole(f64::NAN), 0);
        assert_eq!(whole(1e20), u32::MAX);
    }
}
