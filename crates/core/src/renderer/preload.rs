//! The preload: the script that loads the plugins, run on the main page.
//!
//! A release build carries it as `packages/preload`'s build wrote it. A
//! debug build reads that file each time it runs, so a rebuilt preload
//! needs no rebuilt core.

use std::borrow::Cow;
use std::io;
use std::ptr;

use pengu_cef::{CefString, call};
use pengu_cef_sys::_cef_frame_t;
use pengu_common::log_error;

/// Where the preload's build writes it, as `build.rs` found it.
const PATH: &str = env!("PENGU_PRELOAD");

#[cfg(not(debug_assertions))]
fn source() -> io::Result<Cow<'static, str>> {
    Ok(Cow::Borrowed(include_str!(env!("PENGU_PRELOAD"))))
}

#[cfg(debug_assertions)]
fn source() -> io::Result<Cow<'static, str>> {
    std::fs::read_to_string(PATH).map(Cow::Owned)
}

/// Run the preload in `frame`, the main page's. Whether it was run.
pub(super) fn run(frame: *mut _cef_frame_t) -> bool {
    let script = match source() {
        Ok(script) => script,
        Err(error) => {
            log_error!(
                "renderer: plugins are not loaded, the preload is not read, file={PATH}, error={error}"
            );
            return false;
        }
    };
    let code = CefString::new(&script);
    // A debug build names it, so that DevTools lists it among the sources.
    let url = cfg!(debug_assertions).then(|| CefString::new("https://plugins/@/preload"));
    let url = url
        .as_ref()
        .map_or(ptr::null(), |url| ptr::from_ref(url.as_raw()));
    // SAFETY: the main page's frame, alive for the call, given strings it
    // copies.
    unsafe { call!(frame.execute_java_script(code.as_raw(), url, 1)) };
    true
}
