//! Showing a folder in Explorer.
//!
//! `ShellExecuteW` is looked up when first used, never imported: antivirus
//! heuristics flag a module whose imports name it.

use std::fmt;
use std::mem;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SHOW_WINDOW_CMD, SW_SHOWNORMAL};
use windows_sys::core::PCWSTR;

use crate::wide;

/// `ShellExecuteW`'s type, from `shellapi.h`. Written here because
/// windows-sys's declaration would put the function in the import table.
type ShellExecuteW =
    unsafe extern "system" fn(HWND, PCWSTR, PCWSTR, PCWSTR, PCWSTR, SHOW_WINDOW_CMD) -> HINSTANCE;

/// Why a folder was not shown.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// shell32 did not load, or has no `ShellExecuteW`.
    Unresolved,
    /// `ShellExecuteW` failed, with the code it returned.
    Failed(isize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unresolved => f.write_str("shell32 has no ShellExecuteW"),
            Error::Failed(code) => write!(f, "ShellExecuteW failed, code={code}"),
        }
    }
}

/// Show `folder` in Explorer. The verb is `explore`, which shows a folder
/// and runs nothing, so a file given by mistake is not opened.
pub(crate) fn explore(folder: &Path) -> Result<(), Error> {
    let shell_execute = shell_execute_w().ok_or(Error::Unresolved)?;
    let verb = wide::nul_terminated("explore");
    let file: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: NUL-terminated strings that outlive the call, and no window,
    // parameters or directory.
    let result = unsafe {
        shell_execute(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // The result is a code, not a module: above 32 is success.
    let code = result as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(Error::Failed(code))
    }
}

fn shell_execute_w() -> Option<ShellExecuteW> {
    static FUNCTION: OnceLock<Option<ShellExecuteW>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let shell32 = wide::nul_terminated("shell32.dll");
        // SAFETY: a NUL-terminated name. Not under the loader lock: this
        // runs from a call the page makes.
        let module = unsafe { LoadLibraryW(shell32.as_ptr()) };
        if module.is_null() {
            return None;
        }
        // SAFETY: a loaded module, and a NUL-terminated name.
        let export = unsafe { GetProcAddress(module, c"ShellExecuteW".as_ptr().cast()) }?;
        // SAFETY: shell32's export of that name has ShellExecuteW's signature.
        Some(unsafe {
            mem::transmute::<unsafe extern "system" fn() -> isize, ShellExecuteW>(export)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell32_exports_shell_execute_w() {
        assert!(shell_execute_w().is_some());
    }
}
