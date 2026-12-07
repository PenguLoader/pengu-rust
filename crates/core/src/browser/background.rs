//! A transparent background for the client's browsers: libcef's
//! `CefContext::GetBackgroundColor` made to return 0, `SK_ColorTRANSPARENT`.
//!
//! libcef does not export it, so it is found by its first bytes, as the C++
//! core found it. It is patched only where those bytes occur once in
//! libcef's code: elsewhere they could be another function's, which a
//! patch would break.

use std::time::Instant;

use pengu_common::{log_debug, log_error};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::image;
use crate::wide::nul_terminated;

/// `GetBackgroundColor`'s first bytes in CEF 108's libcef: `cmp r8d, 1; je;
/// cmp r8d, 2; jne; xor r8d, r8d`, which test the windowless state.
const PATTERN: [u8; 15] = [
    0x41, 0x83, 0xF8, 0x01, 0x74, 0x0B, 0x41, 0x83, 0xF8, 0x02, 0x75, 0x0A, 0x45, 0x31, 0xC0,
];

/// Make every browser's background transparent. Before CEF initializes, so
/// that no thread runs the function while it is patched.
pub(super) fn make_transparent() {
    let name = nul_terminated("libcef.dll");
    // SAFETY: a NUL-terminated name.
    let libcef = unsafe { GetModuleHandleW(name.as_ptr()) };
    if libcef.is_null() {
        return;
    }
    let started = Instant::now();
    // SAFETY: libcef stays loaded for the process's life.
    let sections = unsafe { image::code_sections(libcef) };
    let found: Vec<*const u8> = sections
        .iter()
        .flat_map(|section| {
            image::find(section, &PATTERN)
                .into_iter()
                .map(|at| section.as_ptr().wrapping_add(at))
        })
        .collect();
    let &[target] = found.as_slice() else {
        log_error!(
            "background: the client's background stays opaque, GetBackgroundColor matched {} places",
            found.len()
        );
        return;
    };
    // SAFETY: the one function those bytes begin, which nothing runs before
    // CEF initializes, and whose callers read a 32-bit colour.
    match unsafe { pengu_hook::return_zero(target.cast_mut()) } {
        Ok(()) => log_debug!(
            "background: transparent, target={target:p}, scanned_ms={}",
            started.elapsed().as_millis()
        ),
        Err(error) => {
            log_error!("background: the client's background stays opaque, error={error}");
        }
    }
}
