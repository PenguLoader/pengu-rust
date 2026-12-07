//! The two entries Windows calls: `DllMain`, which the C runtime's startup
//! calls by name, and ordinal 6000, which rundll32 calls for the bootstrap.
//!
//! Each is a label that jumps to a Rust function. A `#[no_mangle]` function
//! would also be exported by name, since rustc exports every such symbol from
//! a cdylib, and core.dll's export table holds ordinal 6000 alone
//! (build.rs). A jump, not a call, so the function returns to the caller.

use std::ffi::c_void;

use pengu_common::guard;
use windows_sys::Win32::Foundation::{HINSTANCE, HMODULE, HWND, TRUE};
use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::core::{BOOL, PCWSTR};

core::arch::global_asm!(
    ".globl DllMain",
    ".p2align 4",
    "DllMain:",
    "    jmp {dll_main}",
    ".globl pengu_bootstrap",
    ".p2align 4",
    "pengu_bootstrap:",
    "    jmp {bootstrap}",
    dll_main = sym dll_main,
    bootstrap = sym bootstrap,
);

/// `DllMain`, under the loader lock.
extern "system" fn dll_main(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: this DLL's handle, as the loader passed it.
        unsafe { DisableThreadLibraryCalls(module) };
        guard("core: attach", || (), crate::attach::attach);
    }
    TRUE
}

/// Ordinal 6000: `rundll32 "<core.dll>", #6000 <the client's command line>`.
/// The ordinal form reaches here with the Unicode command line.
extern "system" fn bootstrap(
    _window: HWND,
    _instance: HINSTANCE,
    command_line: PCWSTR,
    _show: i32,
) -> i32 {
    crate::bootstrap::run(command_line)
}
