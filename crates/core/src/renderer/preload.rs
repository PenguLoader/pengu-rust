//! The preload: the script that loads the plugins, run on the main page.
//!
//! It runs as the page's context is created, through the context's `eval`,
//! before this returns: so its hooks on the client's own plugins are in
//! place before any script of the page's runs. Run through the frame, it
//! would be queued, and could run after the page's first scripts.
//!
//! A release build carries it as `packages/preload`'s build wrote it. A
//! debug build reads that file each time it runs, so a rebuilt preload
//! needs no rebuilt core.

use std::borrow::Cow;
use std::io;

use pengu_cef::CefString;
use pengu_cef::v8::{self, Context};
use pengu_common::log_error;

use crate::userinfo::without_userinfo;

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

/// Run the preload in `context`, the main page's, as it is created. Whether
/// it ran to its end.
pub(super) fn run(context: &Context) -> bool {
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
    match v8::eval(context, &code, url.as_ref(), 1) {
        Ok(_) => true,
        Err(thrown) => {
            log_error!(
                "renderer: the preload threw, line={}, message={}",
                thrown.line,
                without_userinfo(&thrown.message)
            );
            false
        }
    }
}
