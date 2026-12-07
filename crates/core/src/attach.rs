//! What `DllMain` does in each of the client's processes.
//!
//! It runs under the loader lock, on the thread that loaded this DLL, while
//! the client's own threads are still suspended.

use std::ffi::c_int;
use std::fmt;

use pengu_cef_sys::CEF_VERSION_MAJOR;
use pengu_common::{log_error, log_info};

use crate::dialog::{self, MB_ICONWARNING, MB_OK, MB_TOPMOST};
use crate::role::{self, Role};
use crate::{browser, launcher, module, renderer};

/// Find which process this is and set it up.
pub(crate) fn attach() {
    let image = module::image_path().unwrap_or_default();
    match role::role(&image, module::command_line()) {
        Role::Browser => browser(),
        Role::Renderer => renderer(),
        Role::Other => {}
    }
}

fn browser() {
    if let Err(refusal) = check_cef() {
        log_error!("core: the browser runs without Pengu, {refusal}");
        dialog::alert_later(
            "Pengu Loader",
            refusal.message(),
            MB_ICONWARNING | MB_OK | MB_TOPMOST,
        );
        return;
    }
    pengu_common::log::open_console("League Client (browser process)");
    log_info!("core: in the browser, pid={}", std::process::id());
    browser::install();
    launcher::install();
}

fn renderer() {
    if let Err(refusal) = check_cef() {
        log_error!("core: a renderer runs without Pengu, {refusal}");
        return;
    }
    log_info!("core: in a renderer, pid={}", std::process::id());
    renderer::install();
}

/// Why the core stays out of a client.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    /// No libcef is loaded.
    NoLibcef,
    /// libcef has no `cef_version_info`.
    NoVersion,
    /// libcef is another major version than the core's bindings.
    Version(c_int),
}

impl Refusal {
    /// What the user is told.
    fn message(&self) -> &'static str {
        match self {
            Refusal::NoLibcef => "Failed to load Chromium Embedded Framework.",
            Refusal::NoVersion | Refusal::Version(_) => {
                "Pengu does not support your Client version."
            }
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NoLibcef => f.write_str("libcef is not loaded"),
            Refusal::NoVersion => f.write_str("libcef has no cef_version_info"),
            Refusal::Version(major) => {
                write!(
                    f,
                    "CEF {major} is not CEF {CEF_VERSION_MAJOR}, cef_version={major}"
                )
            }
        }
    }
}

/// Whether this process's libcef is the major version the core's bindings
/// describe: anything else lays its structures out differently.
fn check_cef() -> Result<(), Refusal> {
    let libcef = pengu_cef_sys::libcef().ok_or(Refusal::NoLibcef)?;
    let version_info = libcef
        .cef_version_info
        .as_ref()
        .map_err(|_| Refusal::NoVersion)?;
    // SAFETY: libcef's own export; entry 0 is CEF_VERSION_MAJOR.
    accept(unsafe { version_info(0) })
}

fn accept(major: c_int) -> Result<(), Refusal> {
    if u32::try_from(major) == Ok(CEF_VERSION_MAJOR) {
        Ok(())
    } else {
        Err(Refusal::Version(major))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bindings_major_version_is_accepted() {
        assert_eq!(accept(108), Ok(()));
        assert_eq!(accept(91), Err(Refusal::Version(91)));
        assert_eq!(accept(109), Err(Refusal::Version(109)));
        assert_eq!(accept(-1), Err(Refusal::Version(-1)));
    }

    #[test]
    fn a_process_without_libcef_is_refused() {
        assert_eq!(check_cef(), Err(Refusal::NoLibcef));
    }
}
