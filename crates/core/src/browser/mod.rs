//! The browser process: CEF's initialization and its command line, the
//! request context and what it serves, and the main browser: its window,
//! hotkeys, DevTools and the messages from its page.
//!
//! Three of libcef's exports are hooked at attach, while the client's own
//! threads are still suspended.

mod assets;
mod background;
mod client;
mod devtools;
mod hotkeys;
mod setup;

use std::ffi::{c_int, c_void};
use std::path::PathBuf;

use pengu_cef::{CefStr, CefString, Ref, UserFreeString, call, cef_str};
use pengu_cef_sys::{
    _cef_app_t, _cef_browser_settings_t, _cef_client_t, _cef_command_line_t,
    _cef_dictionary_value_t, _cef_request_context_handler_t, _cef_request_context_settings_t,
    _cef_request_context_t, _cef_settings_t, cef_app_t, cef_main_args_t, cef_request_context_t,
    cef_string_t, cef_window_info_t,
};
use pengu_common::{log_debug, log_error, log_info};
use pengu_hook::{Error, Patched};

use crate::config::{self, Options};

/// Hook libcef's `cef_initialize`, `cef_browser_host_create_browser` and
/// `cef_request_context_create_context`.
pub(crate) fn install() {
    let Some(libcef) = pengu_cef_sys::libcef() else {
        return;
    };
    hook(
        "cef_initialize",
        libcef.cef_initialize.as_ref().ok().copied(),
        cef_initialize::install,
    );
    hook(
        "cef_browser_host_create_browser",
        libcef
            .cef_browser_host_create_browser
            .as_ref()
            .ok()
            .copied(),
        cef_browser_host_create_browser::install,
    );
    hook(
        "cef_request_context_create_context",
        libcef
            .cef_request_context_create_context
            .as_ref()
            .ok()
            .copied(),
        cef_request_context_create_context::install,
    );
}

fn hook<F>(name: &str, target: Option<F>, install: unsafe fn(F) -> Result<Patched, Error>) {
    let Some(target) = target else {
        log_error!("browser: {name} is not hooked, libcef lacks it");
        return;
    };
    // SAFETY: libcef's export of that name, of the type the hook declares,
    // patched while the client's threads are suspended.
    match unsafe { install(target) } {
        Ok(patched) => log_debug!(
            "browser: {name} hooked, target={:#x}, covered={}",
            patched.target,
            patched.covered
        ),
        Err(error) => log_error!("browser: {name} is not hooked, error={error}"),
    }
}

pengu_hook::export_hook! {
    /// `cef_initialize`: a transparent background, the cache paths, and a
    /// hook on the app's command line.
    unsafe extern "C" fn cef_initialize(
        args: *const cef_main_args_t,
        settings: *const _cef_settings_t,
        application: *mut cef_app_t,
        windows_sandbox_info: *mut c_void,
    ) -> c_int
    |original| {
        background::make_transparent();
        // SAFETY: the client's app, which CEF has not seen yet.
        if let Some(app) = unsafe { application.as_mut() } {
            if let Err(error) =
                on_before_command_line_processing::install(&mut app.on_before_command_line_processing)
            {
                log_error!("browser: the command line is left as the client made it, error={error}");
            }
        }
        if let (Some(cache), false) = (cache_dir(), settings.is_null()) {
            let settings = settings.cast_mut();
            // SAFETY: the settings cef_initialize was given, which CEF reads
            // during the call and the client clears after it.
            unsafe {
                CefString::from_path(&cache).store(&raw mut (*settings).cache_path);
                CefString::from_path(&cache).store(&raw mut (*settings).root_cache_path);
            }
        }
        original(args, settings, application, windows_sandbox_info)
    }
}

pengu_hook::member_hook! {
    /// The app's `on_before_command_line_processing`: the switches the
    /// options ask for, after the client's own.
    unsafe extern "C" fn on_before_command_line_processing(
        this: *mut _cef_app_t,
        process_type: *const cef_string_t,
        command_line: *mut _cef_command_line_t,
    )
    |original| {
        // The original is given the command line's reference, so a
        // reference of its own keeps it alive past that call.
        // SAFETY: CEF passes a live command line, or null.
        let line = unsafe { Ref::from_borrowed(command_line) };
        original(this, process_type, command_line);
        if let Some(line) = line {
            apply(&line, &config::config().options);
        }
    }
}

/// Append to `line` what `options` ask for, as the C++ core did.
fn apply(line: &Ref<_cef_command_line_t>, options: &Options) {
    if options.use_proxy {
        // SAFETY: a live command line; the string comes back owned.
        let current = unsafe { UserFreeString::from_raw(call!(line.get_command_line_string())) };
        if let Some(rebuilt) = without_no_proxy_server(current.as_str().units()) {
            let rebuilt = CefString::from_units(&rebuilt);
            // SAFETY: a live command line, and a string it only reads.
            unsafe {
                call!(line.reset());
                call!(line.init_from_string(rebuilt.as_raw()));
            }
        }
    }
    for (name, value) in switches(options) {
        let name = CefString::new(name);
        match value {
            // SAFETY: a live command line, and strings it only reads.
            None => unsafe { call!(line.append_switch(name.as_raw())) },
            Some(value) => {
                let value = CefString::new(&value);
                // SAFETY: as above.
                unsafe { call!(line.append_switch_with_value(name.as_raw(), value.as_raw())) }
            }
        }
    }
}

/// Switches `optimized_client` appends.
const OPTIMIZED: [&str; 10] = [
    "disable-background-timer-throttling",
    "disable-backgrounding-occluded-windows",
    "disable-renderer-backgrounding",
    "disable-metrics",
    "disable-component-update",
    "disable-domain-reliability",
    "disable-translate",
    "disable-gpu-watchdog",
    "disable-renderer-accessibility",
    "no-sandbox",
];

/// The switches `options` ask for, with their values, in the C++ core's
/// order.
fn switches(options: &Options) -> Vec<(&'static str, Option<String>)> {
    let mut switches = Vec::new();
    if (1..65535).contains(&options.debug_port) {
        switches.push((
            "remote-debugging-port",
            Some(options.debug_port.to_string()),
        ));
    }
    if options.insecure_mode {
        switches.push(("disable-web-security", None));
    }
    if options.optimized_client {
        switches.extend(OPTIMIZED.iter().map(|name| (*name, None)));
    }
    if options.super_potato {
        switches.push(("disable-smooth-scrolling", None));
        switches.push(("wm-window-animations-disabled", None));
        switches.push(("animation-duration-scale", Some("0".to_owned())));
    }
    switches
}

/// `command_line` without its first `--no-proxy-server`, which the client
/// passes and `use_proxy` takes away. `None` when it has none.
fn without_no_proxy_server(command_line: &[u16]) -> Option<Vec<u16>> {
    let needle: Vec<u16> = "--no-proxy-server".encode_utf16().collect();
    let at = command_line
        .windows(needle.len())
        .position(|window| window == needle)?;
    let mut rebuilt = command_line.to_vec();
    rebuilt.drain(at..at + needle.len());
    Some(rebuilt)
}

/// Riot's own cache folder, where the C++ core pointed CEF. Without
/// `%LOCALAPPDATA%` the client keeps its own.
fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join(r"Riot Games\League of Legends\Cache"))
}

pengu_hook::export_hook! {
    /// `cef_browser_host_create_browser`: the main browser, the one that
    /// loads the client's bootstrap page, is marked `is_main` in the extra
    /// information its renderer receives, and its client is hooked.
    unsafe extern "C" fn cef_browser_host_create_browser(
        window_info: *const cef_window_info_t,
        client: *mut _cef_client_t,
        url: *const cef_string_t,
        settings: *const _cef_browser_settings_t,
        extra_info: *mut _cef_dictionary_value_t,
        request_context: *mut _cef_request_context_t,
    ) -> c_int
    |original| {
        // SAFETY: the URL the browser is created for, alive for the call.
        let address = unsafe { CefStr::from_raw(url) };
        let mut extra_info = extra_info;
        if address.starts_with("https://riot:") && address.ends_with("/bootstrap.html") {
            if extra_info.is_null() {
                extra_info = new_dictionary();
            }
            if extra_info.is_null() {
                log_error!("browser: the main browser is not marked, libcef made no dictionary");
            } else {
                // SAFETY: a live dictionary, and a key it only reads.
                unsafe { call!(extra_info.set_null(cef_str!("is_main"))) };
                // Not the URL: it carries the password of the client's own API.
                log_info!("browser: the main browser is marked");
            }
            client::hook(client);
        }
        original(window_info, client, url, settings, extra_info, request_context)
    }
}

/// A new, empty dictionary, with the one reference a CEF call can be
/// given. Null when libcef cannot make one.
fn new_dictionary() -> *mut _cef_dictionary_value_t {
    match pengu_cef_sys::libcef().map(|libcef| &libcef.cef_dictionary_value_create) {
        // SAFETY: libcef's own function, which takes nothing.
        Some(Ok(create)) => unsafe { create() },
        _ => std::ptr::null_mut(),
    }
}

pengu_hook::export_hook! {
    /// `cef_request_context_create_context`: its cache path, and
    /// `https://plugins/` served in the context it makes.
    unsafe extern "C" fn cef_request_context_create_context(
        settings: *const _cef_request_context_settings_t,
        handler: *mut _cef_request_context_handler_t,
    ) -> *mut cef_request_context_t
    |original| {
        if let (Some(cache), false) = (cache_dir(), settings.is_null()) {
            // SAFETY: the settings the context is created with, which CEF
            // reads during the call and the client clears after it.
            unsafe {
                CefString::from_path(&cache).store(&raw mut (*settings.cast_mut()).cache_path);
            }
        }
        let context = original(settings, handler);
        // SAFETY: the context made for the client, whose reference it keeps.
        if let Some(context) = unsafe { Ref::from_borrowed(context) } {
            assets::register(&context);
        }
        context
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        config::Config::parse("", std::path::Path::new("")).options
    }

    #[test]
    fn the_defaults_ask_for_the_optimized_switches_alone() {
        let switches = switches(&options());
        let names: Vec<&str> = switches.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, OPTIMIZED);
        assert!(switches.iter().all(|(_, value)| value.is_none()));
    }

    #[test]
    fn each_option_appends_its_switches() {
        let options = Options {
            debug_port: 8888,
            insecure_mode: true,
            optimized_client: false,
            super_potato: true,
            ..options()
        };
        assert_eq!(
            switches(&options),
            [
                ("remote-debugging-port", Some("8888".to_owned())),
                ("disable-web-security", None),
                ("disable-smooth-scrolling", None),
                ("wm-window-animations-disabled", None),
                ("animation-duration-scale", Some("0".to_owned())),
            ]
        );
    }

    #[test]
    fn a_debug_port_outside_1_to_65534_is_ignored() {
        for port in [0, -1, 65535, 70000] {
            let options = Options {
                debug_port: port,
                optimized_client: false,
                ..options()
            };
            assert!(switches(&options).is_empty(), "{port}");
        }
    }

    #[test]
    fn the_proxy_switch_is_taken_out_once() {
        let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let line = wide("LeagueClientUx.exe --no-proxy-server --app-port=1 --no-proxy-server");
        assert_eq!(
            without_no_proxy_server(&line),
            Some(wide("LeagueClientUx.exe  --app-port=1 --no-proxy-server"))
        );
        assert_eq!(without_no_proxy_server(&wide("LeagueClientUx.exe")), None);
    }
}
