//! This DLL, and the process it is loaded in.

use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError, HMODULE};
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};

use crate::wide;

/// The path of this DLL, NUL-terminated: what a process is given to load.
pub(crate) fn this_path() -> Option<&'static [u16]> {
    static PATH: OnceLock<Option<Vec<u16>>> = OnceLock::new();
    PATH.get_or_init(|| {
        let module = this()?;
        let mut path = path(module)?;
        path.push(0);
        Some(path)
    })
    .as_deref()
}

/// The path of the process's image, without a NUL.
pub(crate) fn image_path() -> Option<Vec<u16>> {
    path(ptr::null_mut())
}

/// The process's command line.
pub(crate) fn command_line() -> &'static [u16] {
    // SAFETY: the process's own command line, NUL-terminated and alive as
    // long as the process.
    unsafe { wide::from_ptr(GetCommandLineW()) }.unwrap_or_default()
}

/// This DLL's handle, from an address inside it.
fn this() -> Option<HMODULE> {
    static MARKER: u8 = 0;
    let mut module = ptr::null_mut();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: with FROM_ADDRESS, the name argument is an address in a module.
    let found = unsafe { GetModuleHandleExW(flags, (&raw const MARKER).cast(), &mut module) };
    (found != 0).then_some(module)
}

/// The full path of `module`, the process's image for null, without a NUL.
fn path(module: HMODULE) -> Option<Vec<u16>> {
    let mut buffer = vec![0u16; 260];
    loop {
        let capacity = u32::try_from(buffer.len()).ok()?;
        // SAFETY: `buffer` holds `capacity` units.
        let len = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), capacity) };
        if len == 0 {
            return None;
        }
        // A path that fills the buffer was cut short: try a bigger one.
        // SAFETY: reads this thread's last error.
        if len < capacity || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            buffer.truncate(len as usize);
            return Some(buffer);
        }
        if buffer.len() >= 0x8000 {
            return None;
        }
        buffer.resize(buffer.len() * 2, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_image_is_this_test_executable() {
        let image = String::from_utf16(&image_path().unwrap()).unwrap();
        let expected = std::env::current_exe().unwrap();
        assert!(
            image.eq_ignore_ascii_case(expected.to_str().unwrap()),
            "{image}"
        );
    }

    #[test]
    fn this_module_is_the_one_holding_this_code() {
        // In a test, the code is linked into the test executable.
        let path = this_path().unwrap();
        assert_eq!(path.last(), Some(&0));
        assert_eq!(path[..path.len() - 1], image_path().unwrap());
    }
}
