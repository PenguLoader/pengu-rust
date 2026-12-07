//! The renderer process: on the main page, `window.os`, `window.__native`
//! and `window.Pengu`, then the preload, which loads the plugins.
//!
//! libcef's `cef_execute_process` is hooked at attach. Through it the app's
//! render process handler is reached, and through that the two events the
//! core needs: a browser created, which says whether it is the main one,
//! and a context created, which on the main page sets everything up before
//! the client's own handler runs.

mod datastore;
mod natives;
mod plugins;
mod preload;

use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use pengu_cef::v8::{self, Value};
use pengu_cef::{CefString, Ref, UserFreeString, call, cef_str};
use pengu_cef_sys::{
    _cef_app_t, _cef_browser_t, _cef_dictionary_value_t, _cef_frame_t,
    _cef_render_process_handler_t, _cef_v8context_t, V8_PROPERTY_ATTRIBUTE_NONE,
    V8_PROPERTY_ATTRIBUTE_READONLY, cef_app_t, cef_main_args_t,
};
use pengu_common::{log_debug, log_error, log_info};

use crate::config::{self, Config};
use crate::os;

/// Whether this renderer's browser is the main one, as the browser process
/// marked it.
static IS_MAIN: AtomicBool = AtomicBool::new(false);

/// Hook libcef's `cef_execute_process`.
pub(crate) fn install() {
    let target = pengu_cef_sys::libcef()
        .and_then(|libcef| libcef.cef_execute_process.as_ref().ok().copied());
    let Some(target) = target else {
        log_error!("renderer: plugins are not loaded, libcef lacks cef_execute_process");
        return;
    };
    // SAFETY: libcef's export of that name, of the hook's type, patched while
    // the renderer's main thread is still suspended.
    match unsafe { cef_execute_process::install(target) } {
        Ok(patched) => log_debug!(
            "renderer: cef_execute_process hooked, target={:#x}, covered={}",
            patched.target,
            patched.covered
        ),
        Err(error) => log_error!(
            "renderer: plugins are not loaded, cef_execute_process is not hooked, error={error}"
        ),
    }
}

pengu_hook::export_hook! {
    /// `cef_execute_process`: a hook on the app's render process handler.
    unsafe extern "C" fn cef_execute_process(
        args: *const cef_main_args_t,
        application: *mut cef_app_t,
        windows_sandbox_info: *mut c_void,
    ) -> c_int
    |original| {
        // SAFETY: the renderer's app, which CEF has not seen yet.
        if let Some(app) = unsafe { application.as_mut() } {
            if let Err(error) =
                get_render_process_handler::install(&mut app.get_render_process_handler)
            {
                log_error!("renderer: plugins are not loaded, the app is not hooked, error={error}");
            }
        }
        original(args, application, windows_sandbox_info)
    }
}

/// Whether a handler left unhooked was logged: CEF asks for the handler on
/// every event, so it is logged once.
static REPORTED: AtomicBool = AtomicBool::new(false);

pengu_hook::member_hook! {
    /// The app's `get_render_process_handler`: hooks on two of the handler's
    /// events. CEF asks for the handler on every event, and may be given a
    /// new structure each time, so each one is hooked.
    unsafe extern "C" fn get_render_process_handler(
        this: *mut _cef_app_t,
    ) -> *mut _cef_render_process_handler_t
    |original| {
        let handler = original(this);
        // SAFETY: the handler just returned, whose reference goes on to CEF;
        // only two of its members change.
        let hooked = match unsafe { handler.as_mut() } {
            Some(handler) => on_browser_created::install(&mut handler.on_browser_created)
                .and_then(|()| on_context_created::install(&mut handler.on_context_created))
                .map_err(|error| error.to_string()),
            None => Err("the app has none".to_owned()),
        };
        if let Err(error) = hooked {
            if !REPORTED.swap(true, Ordering::Relaxed) {
                log_error!("renderer: plugins are not loaded, the handler is not hooked, error={error}");
            }
        }
        handler
    }
}

pengu_hook::member_hook! {
    /// The handler's `on_browser_created`: whether the browser is the main
    /// one.
    unsafe extern "C" fn on_browser_created(
        this: *mut _cef_render_process_handler_t,
        browser: *mut _cef_browser_t,
        extra_info: *mut _cef_dictionary_value_t,
    )
    |original| {
        // SAFETY: the browser's extra information, or null, which the
        // original is given next; the key is only read.
        let main = !extra_info.is_null()
            && unsafe { call!(extra_info.has_key(cef_str!("is_main"))) } != 0;
        IS_MAIN.store(main, Ordering::Relaxed);
        original(this, browser, extra_info);
    }
}

pengu_hook::member_hook! {
    /// The handler's `on_context_created`: on the main page, the core's
    /// globals and the preload, before the client's own handler runs.
    unsafe extern "C" fn on_context_created(
        this: *mut _cef_render_process_handler_t,
        browser: *mut _cef_browser_t,
        frame: *mut _cef_frame_t,
        context: *mut _cef_v8context_t,
    )
    |original| {
        if IS_MAIN.load(Ordering::Relaxed) && is_main_page(frame) {
            set_up(context);
        }
        original(this, browser, frame, context);
    }
}

/// Whether `frame` shows the client's main page. Its URL is never logged:
/// it carries the password of the client's own API.
fn is_main_page(frame: *mut _cef_frame_t) -> bool {
    if frame.is_null() {
        return false;
    }
    // SAFETY: a live frame, which the original is given next; its URL comes
    // back owned.
    let url = unsafe { UserFreeString::from_raw(call!(frame.get_url())) };
    let url = url.as_str();
    url.starts_with("https://riot:") && url.ends_with("/index.html")
}

/// Give the main page the core's globals, then run the preload in it.
fn set_up(context: *mut _cef_v8context_t) {
    pengu_common::log::open_console("League Client (main renderer process)");
    // SAFETY: the context being created, which the original is given next,
    // or null; this takes a reference of its own.
    let Some(context) = (unsafe { Ref::from_borrowed(context) }) else {
        log_error!("renderer: plugins are not loaded, the main page has no context");
        return;
    };
    // SAFETY: a live context; its global comes back owned.
    let Some(window) = (unsafe { Ref::from_raw(call!(context.get_global())) }) else {
        log_error!("renderer: plugins are not loaded, the main page has no window");
        return;
    };
    let config = config::config();
    let plugins = plugins::discover(&config.plugins_dir);
    for entry in &plugins {
        log_debug!("renderer: a plugin, entry={}", entry.display());
    }
    expose(&window, "os", os_object());
    expose(&window, "__native", natives::object());
    expose(&window, "Pengu", pengu(config, &plugins));
    if preload::run(&context) {
        log_info!(
            "renderer: the main page is set up, plugins={}",
            plugins.len()
        );
    }
}

/// Set `window`'s read-only property `name` to `value`.
fn expose(window: &Value, name: &str, value: Option<Value>) {
    let set =
        value.is_some_and(|value| v8::set(window, name, value, V8_PROPERTY_ATTRIBUTE_READONLY));
    if !set {
        log_error!("renderer: window.{name} is not set");
    }
}

/// `window.os`: the system's name, version and build.
fn os_object() -> Option<Value> {
    let version = os::version();
    let object = v8::object()?;
    let fields = [
        ("name", "win".to_owned()),
        ("version", version.to_string()),
        ("build", version.build.to_string()),
    ];
    for (key, value) in fields {
        let value = v8::string(&CefString::new(&value))?;
        if !v8::set(&object, key, value, V8_PROPERTY_ATTRIBUTE_READONLY) {
            return None;
        }
    }
    Some(object)
}

/// `window.Pengu`: what the preload reads of the options, and the plugins
/// it loads.
fn pengu(config: &Config, plugins: &[PathBuf]) -> Option<Value> {
    let object = v8::object()?;
    let entries = plugins
        .iter()
        .map(|entry| v8::string(&CefString::from_path(entry)))
        .collect::<Option<Vec<_>>>()?;
    let fields = [
        // The preload sets it, to its own version.
        (
            "version",
            v8::string(&CefString::new(""))?,
            V8_PROPERTY_ATTRIBUTE_NONE,
        ),
        (
            "superPotato",
            v8::boolean(config.options.super_potato)?,
            V8_PROPERTY_ATTRIBUTE_READONLY,
        ),
        ("isMac", v8::boolean(false)?, V8_PROPERTY_ATTRIBUTE_READONLY),
        // Whether the window has a transparent surface, which backdrops need.
        (
            "useTransparency",
            v8::boolean(config.options.use_transparency)?,
            V8_PROPERTY_ATTRIBUTE_READONLY,
        ),
        (
            "plugins",
            v8::array(entries)?,
            V8_PROPERTY_ATTRIBUTE_READONLY,
        ),
        // The preload reads it, then deletes it.
        (
            "disabledPlugins",
            v8::string(&CefString::new(&config.disabled_plugins))?,
            V8_PROPERTY_ATTRIBUTE_NONE,
        ),
    ];
    for (key, value, attribute) in fields {
        if !v8::set(&object, key, value, attribute) {
            return None;
        }
    }
    Some(object)
}
