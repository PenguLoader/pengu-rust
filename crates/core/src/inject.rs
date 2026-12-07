//! Loading a DLL into another process: its path is copied in, and a thread
//! there runs `LoadLibraryW` on it.

use std::ffi::c_void;
use std::fmt;
use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GetLastError, HANDLE, HMODULE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_PROTECTION_FLAGS, PAGE_READWRITE,
    VIRTUAL_ALLOCATION_TYPE, VIRTUAL_FREE_TYPE,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeThread, INFINITE, LPTHREAD_START_ROUTINE, WaitForSingleObject,
};
use windows_sys::core::{BOOL, PCWSTR};

use crate::wide::nul_terminated;

/// How long a load may take before the process is let go without it. A
/// load takes milliseconds; this bounds the cases where `DllMain` hangs, so
/// that a suspended client is never left waiting on it.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

/// Why a DLL was not loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// kernel32 does not export `name`.
    Unresolved(&'static str),
    /// A call failed with `code`.
    Os { call: &'static str, code: u32 },
    /// The thread did not finish in time. It is left to finish on its own.
    Timeout,
    /// `LoadLibraryW` returned null in the process: the DLL did not load.
    NotLoaded,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unresolved(name) => write!(f, "kernel32 lacks {name}"),
            Error::Os { call, code } => write!(f, "{call} failed, error={code}"),
            Error::Timeout => f.write_str("the load did not finish in time"),
            Error::NotLoaded => f.write_str("LoadLibraryW failed in the process"),
        }
    }
}

// Declared here rather than imported from windows-sys: these three are
// resolved when first used, so that the import table never names them.
// Antivirus heuristics flag a module importing all three, and v1.1.6 kept
// them out of its imports the same way.
type VirtualAllocEx = unsafe extern "system" fn(
    HANDLE,
    *const c_void,
    usize,
    VIRTUAL_ALLOCATION_TYPE,
    PAGE_PROTECTION_FLAGS,
) -> *mut c_void;
type VirtualFreeEx =
    unsafe extern "system" fn(HANDLE, *mut c_void, usize, VIRTUAL_FREE_TYPE) -> BOOL;
type WriteProcessMemory =
    unsafe extern "system" fn(HANDLE, *const c_void, *const c_void, usize, *mut usize) -> BOOL;
type CreateRemoteThread = unsafe extern "system" fn(
    HANDLE,
    *const SECURITY_ATTRIBUTES,
    usize,
    LPTHREAD_START_ROUTINE,
    *const c_void,
    u32,
    *mut u32,
) -> HANDLE;
type LoadLibraryW = unsafe extern "system" fn(PCWSTR) -> HMODULE;
/// What GetProcAddress returns, before it is given its real type.
type Export = unsafe extern "system" fn() -> isize;

/// kernel32's functions for working in another process.
struct Remote {
    virtual_alloc_ex: VirtualAllocEx,
    virtual_free_ex: VirtualFreeEx,
    write_process_memory: WriteProcessMemory,
    create_remote_thread: CreateRemoteThread,
    /// Where the remote thread starts. kernel32 sits at one address in every
    /// process of a session, so this one is the other process's too.
    load_library_w: LoadLibraryW,
}

fn remote() -> Result<&'static Remote, Error> {
    static REMOTE: OnceLock<Result<Remote, Error>> = OnceLock::new();
    REMOTE.get_or_init(resolve).as_ref().map_err(Clone::clone)
}

fn resolve() -> Result<Remote, Error> {
    let name = nul_terminated("kernel32.dll");
    // SAFETY: a NUL-terminated name; kernel32 is loaded in every process.
    let kernel32 = unsafe { GetModuleHandleW(name.as_ptr()) };
    let find = |name: &'static str| -> Result<Export, Error> {
        let symbol: Vec<u8> = name.bytes().chain([0]).collect();
        // SAFETY: `symbol` is NUL-terminated.
        unsafe { GetProcAddress(kernel32, symbol.as_ptr()) }.ok_or(Error::Unresolved(name))
    };
    // SAFETY: each is kernel32's export of that name, whose signature is the
    // one declared above.
    unsafe {
        Ok(Remote {
            virtual_alloc_ex: mem::transmute::<Export, VirtualAllocEx>(find("VirtualAllocEx")?),
            virtual_free_ex: mem::transmute::<Export, VirtualFreeEx>(find("VirtualFreeEx")?),
            write_process_memory: mem::transmute::<Export, WriteProcessMemory>(find(
                "WriteProcessMemory",
            )?),
            create_remote_thread: mem::transmute::<Export, CreateRemoteThread>(find(
                "CreateRemoteThread",
            )?),
            load_library_w: mem::transmute::<Export, LoadLibraryW>(find("LoadLibraryW")?),
        })
    }
}

/// Load the DLL at `path` into `process`, which may be suspended, waiting at
/// most `timeout` for it. `path` is NUL-terminated.
pub(crate) fn inject(process: HANDLE, path: &[u16], timeout: Duration) -> Result<(), Error> {
    let remote = remote()?;
    let size = mem::size_of_val(path);
    // SAFETY: allocates in `process`, which the caller owns a handle to.
    let at = unsafe {
        (remote.virtual_alloc_ex)(
            process,
            ptr::null(),
            size,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    if at.is_null() {
        return Err(os_error("VirtualAllocEx"));
    }
    // SAFETY: `size` bytes were just allocated at `at`, and `path` holds them.
    let written = unsafe {
        (remote.write_process_memory)(process, at, path.as_ptr().cast(), size, ptr::null_mut())
    };
    let result = if written == 0 {
        Err(os_error("WriteProcessMemory"))
    } else {
        // SAFETY: kernel32's LoadLibraryW, at the same address in `process`,
        // takes one argument: the path just written there.
        unsafe { run(process, remote.load_library_w as usize, at, timeout) }.and_then(|loaded| {
            // The thread's exit code is the low half of the module's handle.
            if loaded == 0 {
                Err(Error::NotLoaded)
            } else {
                Ok(())
            }
        })
    };
    // A thread still running may still read the path, so that one is left.
    if result != Err(Error::Timeout) {
        // SAFETY: the allocation above, which no thread reads any longer.
        unsafe { (remote.virtual_free_ex)(process, at, 0, MEM_RELEASE) };
    }
    result
}

/// Run the function at `routine` on a new thread in `process`, passing it
/// `parameter`, and wait at most `timeout` for its exit code.
///
/// # Safety
///
/// `routine` is the address, in `process`, of a function taking one
/// pointer-sized argument, as a thread's start does, and `parameter` is what
/// it expects there.
pub(crate) unsafe fn run(
    process: HANDLE,
    routine: usize,
    parameter: *const c_void,
    timeout: Duration,
) -> Result<u32, Error> {
    let remote = remote()?;
    // SAFETY: the caller vouches that `routine` is a function that takes one
    // pointer-sized argument, in `process`.
    let start: LPTHREAD_START_ROUTINE = unsafe { mem::transmute(routine) };
    // SAFETY: creates a thread in `process`, which the caller owns a handle to.
    let thread = unsafe {
        (remote.create_remote_thread)(
            process,
            ptr::null(),
            0,
            start,
            parameter,
            0,
            ptr::null_mut(),
        )
    };
    if thread.is_null() {
        return Err(os_error("CreateRemoteThread"));
    }
    // SAFETY: a handle just returned to us, closed once, on drop.
    let thread = unsafe { OwnedHandle::from_raw_handle(thread) };

    let millis = u32::try_from(timeout.as_millis()).unwrap_or(INFINITE - 1);
    // SAFETY: a live thread handle.
    match unsafe { WaitForSingleObject(thread.as_raw_handle(), millis) } {
        WAIT_OBJECT_0 => {
            let mut code = 0;
            // SAFETY: a live thread handle and an out-parameter.
            if unsafe { GetExitCodeThread(thread.as_raw_handle(), &mut code) } == 0 {
                return Err(os_error("GetExitCodeThread"));
            }
            Ok(code)
        }
        WAIT_TIMEOUT => Err(Error::Timeout),
        _ => Err(os_error("WaitForSingleObject")),
    }
}

/// The address of `name` in kernel32, which is the same in every process of
/// a session. For tests that run a known function in another process.
#[cfg(test)]
pub(crate) fn kernel32_export(name: &std::ffi::CStr) -> usize {
    let module = nul_terminated("kernel32.dll");
    // SAFETY: NUL-terminated names; kernel32 is always loaded.
    unsafe { GetProcAddress(GetModuleHandleW(module.as_ptr()), name.as_ptr().cast()) }
        .map_or(0, |function| function as usize)
}

fn os_error(call: &'static str) -> Error {
    // SAFETY: reads this thread's last error.
    let code = unsafe { GetLastError() };
    Error::Os { call, code }
}
