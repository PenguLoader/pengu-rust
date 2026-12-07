//! `window.__native`: the calls the preload makes in the core, `main`'s
//! seven and `FlushDataStore`. Each runs on the main page's renderer thread,
//! inside a call from V8.

use std::ffi::c_int;
use std::path::{Path, PathBuf};

use pengu_cef::promise::{self, Data};
use pengu_cef::v8::{self, Value};
use pengu_cef::{CefStr, CefString, Ref, call, implement};
use pengu_cef_sys::{
    _cef_list_value_t, _cef_v8handler_t, _cef_v8value_t, PID_BROWSER,
    V8_PROPERTY_ATTRIBUTE_READONLY, cef_string_t,
};
use pengu_common::{guard, log_error, log_warn};

use super::datastore;
use crate::{config, paths, shell};

/// A `__native` function: its arguments, and what it returns, `None` being
/// `undefined`.
type Function = fn(&[Value]) -> Option<Value>;

struct Native {
    name: &'static str,
    /// What the log calls it.
    entry: &'static str,
    function: Function,
}

macro_rules! natives {
    ($($name:literal => $function:ident,)*) => {
        [$(Native {
            name: $name,
            entry: concat!("natives: ", $name),
            function: $function,
        },)*]
    };
}

const NATIVES: [Native; 8] = natives! {
    "LoadDataStore" => load_datastore,
    "SaveDataStore" => save_datastore,
    "FlushDataStore" => flush_datastore,
    "OpenDevTools" => open_devtools,
    "OpenPluginsFolder" => open_plugins_folder,
    "ReloadClient" => reload_client,
    "SetWindowVibrancy" => set_window_vibrancy,
    "SetWindowTheme" => set_window_theme,
};

/// `window.__native`: an object holding each function.
pub(super) fn object() -> Option<Value> {
    let object = v8::object()?;
    let handler = Natives.into_cef();
    for native in &NATIVES {
        let function = v8::function(&CefString::new(native.name), handler.clone())?;
        if !v8::set(
            &object,
            native.name,
            function,
            V8_PROPERTY_ATTRIBUTE_READONLY,
        ) {
            return None;
        }
    }
    Some(object)
}

/// The handler behind every function, which runs the one called, by name.
struct Natives;

implement! {
    impl _cef_v8handler_t for Natives {
        fn execute(
            &self,
            name: *const cef_string_t,
            object: *mut _cef_v8value_t,
            arguments_count: usize,
            arguments: *const *mut _cef_v8value_t,
            retval: *mut *mut _cef_v8value_t,
            exception: *mut cef_string_t,
        ) -> c_int {
            // SAFETY: CEF hands over a reference to the receiver and to each
            // of the `arguments_count` arguments.
            let (receiver, arguments) =
                unsafe { (Ref::from_raw(object), take(arguments, arguments_count)) };
            drop(receiver);
            // SAFETY: the function's name, alive for the call.
            let name = unsafe { CefStr::from_raw(name) };
            let Some(native) = NATIVES.iter().find(|native| name == native.name) else {
                return 0;
            };
            // A panic throws in the page, rather than return as if all went well.
            match guard(native.entry, || Err(()), || Ok((native.function)(&arguments))) {
                Ok(value) => {
                    // SAFETY: CEF passes where the result goes, and takes its
                    // reference.
                    if let (Some(value), Some(retval)) = (value, unsafe { retval.as_mut() }) {
                        *retval = value.into_raw();
                    }
                }
                Err(()) if !exception.is_null() => {
                    let message = CefString::new(&format!("{} failed", native.name));
                    // SAFETY: the exception's string, which CEF reads and frees.
                    unsafe { message.store(exception) };
                }
                Err(()) => {}
            }
            1
        }
    }
}

/// Own the `count` values at `values`, as CEF hands them over. Empty, with
/// every one released, should any be null.
///
/// # Safety
///
/// `values` is null, or holds `count` values whose references the result
/// takes.
unsafe fn take(values: *const *mut _cef_v8value_t, count: usize) -> Vec<Value> {
    if values.is_null() || count == 0 {
        return Vec::new();
    }
    // SAFETY: `count` values, by the caller's contract.
    let values = unsafe { std::slice::from_raw_parts(values, count) };
    // SAFETY: each value's reference is handed over, by the caller's contract.
    let owned: Vec<Option<Value>> = values
        .iter()
        .map(|&value| unsafe { Ref::from_raw(value) })
        .collect();
    if owned.iter().any(Option::is_none) {
        return Vec::new();
    }
    owned.into_iter().flatten().collect()
}

/// A promise of the datastore's JSON. Where no promise can be made, the
/// JSON at once, which the preload's `await` takes as well.
fn load_datastore(_: &[Value]) -> Option<Value> {
    let path = config::datastore_path();
    promise::spawn("LoadDataStore", move || {
        datastore::load(&path).map(Data::String)
    })
    .or_else(|| {
        let json = datastore::load(&config::datastore_path()).unwrap_or_default();
        v8::string(&CefString::new(&json))
    })
}

/// Hand the JSON to the writer, and return at once.
fn save_datastore(arguments: &[Value]) -> Option<Value> {
    let json = arguments.first().and_then(v8::as_string);
    if let Some(json) = json.filter(|json| !json.is_empty()) {
        datastore::writer().save(json);
    }
    None
}

/// A promise settled when the writer has nothing left to write: resolved
/// where the file holds the latest JSON, else rejected.
fn flush_datastore(_: &[Value]) -> Option<Value> {
    let (promise, pending) = promise::pending("FlushDataStore")?;
    datastore::writer().flush(pending);
    Some(promise)
}

fn open_devtools(_: &[Value]) -> Option<Value> {
    send("@open-devtools", |_| {});
    None
}

fn reload_client(_: &[Value]) -> Option<Value> {
    send("@reload-client", |_| {});
    None
}

fn set_window_vibrancy(arguments: &[Value]) -> Option<Value> {
    let kind = arguments.first()?;
    let state = arguments.get(1);
    send("@set-window-vibrancy", |list| {
        // SAFETY: a live list and live values.
        unsafe {
            if call!(kind.is_null()) != 0 {
                call!(list.set_null(0));
            } else {
                call!(list.set_double(0, call!(kind.get_double_value())));
            }
            if let Some(state) = state {
                call!(list.set_double(1, call!(state.get_double_value())));
            }
        }
    });
    None
}

fn set_window_theme(arguments: &[Value]) -> Option<Value> {
    let dark = arguments.first()?;
    send("@set-window-theme", |list| {
        // SAFETY: a live list and a live value.
        unsafe { call!(list.set_bool(0, call!(dark.get_bool_value()))) };
    });
    None
}

/// Send the message `name` to the browser process, from the frame whose
/// context is running, `fill` setting its arguments.
fn send(name: &str, fill: impl FnOnce(&Ref<_cef_list_value_t>)) {
    if send_from_current_frame(name, fill).is_none() {
        log_error!("natives: a message is not sent, name={name}");
    }
}

fn send_from_current_frame(name: &str, fill: impl FnOnce(&Ref<_cef_list_value_t>)) -> Option<()> {
    let libcef = pengu_cef_sys::libcef()?;
    let current = libcef.cef_v8context_get_current_context.as_ref().ok()?;
    let create = libcef.cef_process_message_create.as_ref().ok()?;
    // SAFETY: libcef's function, on the thread V8 runs on; the context comes
    // back owned.
    let context = unsafe { Ref::from_raw(current()) }?;
    // SAFETY: a live context; its frame comes back owned.
    let frame = unsafe { Ref::from_raw(call!(context.get_frame())) }?;
    let name = CefString::new(name);
    // SAFETY: libcef's function, given a name it copies; the message comes
    // back owned.
    let message = unsafe { Ref::from_raw(create(name.as_raw())) }?;
    // SAFETY: a live message; its argument list comes back owned.
    let list = unsafe { Ref::from_raw(call!(message.get_argument_list())) }?;
    fill(&list);
    drop(list);
    // SAFETY: a live frame, given the message's reference, which it takes.
    unsafe { call!(frame.send_process_message(PID_BROWSER, message.into_raw())) };
    Some(())
}

fn open_plugins_folder(arguments: &[Value]) -> Option<Value> {
    let root = &config::config().plugins_dir;
    let asked = arguments
        .first()
        .and_then(v8::as_string)
        .filter(|path| !path.is_empty());
    let (folder, found) = plugins_folder(root, asked.as_deref().map(Path::new), Path::is_dir);
    if let (Some(asked), false) = (&asked, found) {
        log_warn!(
            "natives: the plugins folder is shown in place of a path that is not a folder inside it, path={asked}"
        );
    }
    // Only a folder ever reaches the shell.
    if !folder.is_dir() {
        log_error!(
            "natives: the plugins folder is not shown, it is not a folder, folder={}",
            folder.display()
        );
        return v8::boolean(false);
    }
    if let Err(error) = shell::explore(&folder) {
        log_error!(
            "natives: the plugins folder is not shown, folder={}, error={error}",
            folder.display()
        );
    }
    v8::boolean(found)
}

/// What `OpenPluginsFolder` shows for the path it was `asked`: that folder,
/// where it is a folder inside the plugins folder `root`, else `root`. And
/// whether it is the one asked for.
fn plugins_folder(
    root: &Path,
    asked: Option<&Path>,
    is_dir: impl Fn(&Path) -> bool,
) -> (PathBuf, bool) {
    let Some(asked) = asked else {
        return (root.to_owned(), true);
    };
    // An absolute path replaces the root in `join`; the guard then refuses
    // it.
    let candidate = paths::normalize(&root.join(asked));
    if paths::is_inside(root, &candidate) && !paths::names_device(&candidate) && is_dir(&candidate)
    {
        (candidate, true)
    } else {
        (root.to_owned(), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r"C:\data\.pengu\plugins";

    fn shown(asked: Option<&str>) -> (PathBuf, bool) {
        // `con` among them, so that the guard alone refuses it.
        let folders = [
            ROOT,
            r"C:\data\.pengu\plugins\theme",
            r"C:\data\.pengu\plugins\con",
            r"C:\Windows",
        ];
        plugins_folder(Path::new(ROOT), asked.map(Path::new), |path| {
            folders.iter().any(|folder| Path::new(folder) == path)
        })
    }

    fn root() -> PathBuf {
        PathBuf::from(ROOT)
    }

    #[test]
    fn no_path_shows_the_plugins_folder() {
        assert_eq!(shown(None), (root(), true));
    }

    #[test]
    fn a_folder_inside_is_shown() {
        let theme = root().join("theme");
        assert_eq!(shown(Some("theme")), (theme.clone(), true));
        assert_eq!(shown(Some(r"theme\")), (theme.clone(), true));
        assert_eq!(shown(Some("other/../theme")), (theme, true));
        assert_eq!(shown(Some(".")), (root(), true));
    }

    #[test]
    fn anything_else_shows_the_plugins_folder_and_says_so() {
        for asked in [
            "missing",
            r"theme\run.bat",
            r"C:\Windows",
            r"\Windows",
            "C:Windows",
            r"..\..\..\Windows",
            r"theme\..\..\..\..\Windows",
            r"\\server\share",
            r"\\?\C:\Windows",
            "con",
        ] {
            assert_eq!(shown(Some(asked)), (root(), false), "{asked}");
        }
    }

    #[test]
    fn the_natives_are_main_s_seven_and_flush_datastore() {
        let names: Vec<&str> = NATIVES.iter().map(|native| native.name).collect();
        assert_eq!(
            names,
            [
                "LoadDataStore",
                "SaveDataStore",
                "FlushDataStore",
                "OpenDevTools",
                "OpenPluginsFolder",
                "ReloadClient",
                "SetWindowVibrancy",
                "SetWindowTheme",
            ]
        );
        assert_eq!(NATIVES[4].entry, "natives: OpenPluginsFolder");
    }
}
