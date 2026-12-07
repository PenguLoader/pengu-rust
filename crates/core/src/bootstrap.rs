//! The IFEO bootstrap, ordinal 6000.
//!
//! Windows runs `rundll32 "<core.dll>", #6000 <command line>` in place of
//! LeagueClientUx.exe, and rundll32 passes on only what follows the entry:
//! the client's own command line. The bootstrap starts the client from it,
//! suspended and as a debuggee, which is what keeps IFEO from redirecting it
//! again. It detaches, loads the core into the client, lets it run, and
//! waits for it to exit: LeagueClient.exe waits on the process it started to
//! know when the client is gone, and that process is this one.
//!
//! League always launches. Reparenting, detaching and loading the core are
//! each best effort, and a panic in any of them is stopped where it happens.
//! Nothing here touches CEF: rundll32 has none.

use std::cell::Cell;
use std::marker::PhantomData;
use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;

use pengu_common::{guard, log_error, log_info, log_warn};
use windows_sys::Wdk::Foundation::NtClose;
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessDebugObjectHandle};
use windows_sys::Win32::Foundation::{
    FALSE, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE, NTSTATUS,
};
use windows_sys::Win32::System::Diagnostics::Debug::DebugActiveProcessStop;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, DEBUG_ONLY_THIS_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess,
    GetProcessTimes, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    OpenProcess, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread,
    STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows_sys::core::PCWSTR;

use crate::dialog::{self, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_TOPMOST};
use crate::{inject, module, wide};

/// What a launch came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The client was not created, even without reparenting.
    NotCreated { error: u32 },
    /// The client ran and exited with `code`.
    Exited {
        code: u32,
        /// It ran under the bootstrap's parent rather than the bootstrap.
        reparented: bool,
        /// The bootstrap's debugger was detached from it.
        detached: bool,
        /// The core was loaded into it.
        injected: bool,
    },
    /// A panic after the client was created: it was let run, unwatched.
    Abandoned,
}

/// The entry's body, given rundll32's command line. Returns the entry's
/// result, which rundll32 ignores.
pub(crate) fn run(command_line: PCWSTR) -> i32 {
    // SAFETY: rundll32 passes a NUL-terminated string that outlives the call.
    let command_line = unsafe { wide::from_ptr(command_line) }.unwrap_or_default();
    if command_line
        .iter()
        .all(|&unit| unit == u16::from(b' ') || unit == u16::from(b'\t'))
    {
        dialog::alert(
            "Pengu Loader",
            "This program is started automatically by Windows when the League client \
             launches. There is nothing to do here.",
            MB_ICONINFORMATION | MB_OK,
        );
        return 0;
    }

    match start(command_line, inherited_parent, load_core) {
        Outcome::NotCreated { error } => {
            dialog::alert(
                "Pengu Loader bootstrapper",
                &format!("Failed to create LeagueClientUx process, last error: 0x{error:08X}."),
                MB_ICONWARNING | MB_OK | MB_TOPMOST,
            );
            1
        }
        Outcome::Exited { .. } | Outcome::Abandoned => 0,
    }
}

/// Launch the client from `command_line`, reparented onto what `parent`
/// opens and with the core loaded by `inject`, and wait for it.
///
/// A panic before the client exists launches it plainly instead.
pub(crate) fn start(
    command_line: &[u16],
    parent: impl FnOnce() -> Option<OwnedHandle>,
    inject: impl FnOnce(HANDLE) -> bool,
) -> Outcome {
    let created = Cell::new(false);
    let outcome = guard(
        "bootstrap",
        || {
            if created.get() {
                Outcome::Abandoned
            } else {
                launch(command_line, None, |_| false, &Cell::new(false))
            }
        },
        || {
            let parent = guard("bootstrap: parent", || None, parent);
            launch(command_line, parent, inject, &created)
        },
    );
    match outcome {
        Outcome::NotCreated { error } => {
            log_error!("bootstrap: the client was not created, error={error:#x}");
        }
        Outcome::Exited { code, .. } => log_info!("bootstrap: the client exited, code={code}"),
        Outcome::Abandoned => log_error!("bootstrap: the client runs unwatched after a panic"),
    }
    outcome
}

fn launch(
    command_line: &[u16],
    parent: Option<OwnedHandle>,
    inject: impl FnOnce(HANDLE) -> bool,
    created: &Cell<bool>,
) -> Outcome {
    let (client, reparented) = match create(command_line, parent.as_ref()) {
        Ok(created) => created,
        Err(error) => return Outcome::NotCreated { error },
    };
    created.set(true);
    drop(parent);

    // Before the core loads: a debuggee's new threads wait on a debugger,
    // and the load runs on a new thread.
    let detached = guard("bootstrap: detach", || false, || detach_debugger(&client));
    let injected = guard("bootstrap: inject", || false, || inject(client.process()));
    log_info!(
        "bootstrap: the client runs, pid={}, reparented={reparented}, detached={detached}, core={injected}",
        client.id
    );

    let code = client.wait();
    Outcome::Exited {
        code,
        reparented,
        detached,
        injected,
    }
}

/// The client, created suspended. Dropped while still suspended, it is let
/// run: nothing leaves the client suspended.
struct Client {
    process: OwnedHandle,
    thread: OwnedHandle,
    id: u32,
    suspended: bool,
}

impl Client {
    fn process(&self) -> HANDLE {
        self.process.as_raw_handle()
    }

    fn resume(&mut self) {
        if self.suspended {
            self.suspended = false;
            // SAFETY: the thread's own handle, from CreateProcessW.
            if unsafe { ResumeThread(self.thread.as_raw_handle()) } == u32::MAX {
                log_error!(
                    "bootstrap: the client's thread did not resume, error={}",
                    last_error()
                );
            }
        }
    }

    /// Let it run, and wait for its exit code.
    fn wait(mut self) -> u32 {
        self.resume();
        let mut code = 0;
        // SAFETY: the process's own handle, from CreateProcessW.
        unsafe {
            WaitForSingleObject(self.process(), INFINITE);
            GetExitCodeProcess(self.process(), &mut code);
        }
        code
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.resume();
    }
}

/// Create the client suspended and as this thread's debuggee: under
/// `parent` when that works, else under this process.
fn create(command_line: &[u16], parent: Option<&OwnedHandle>) -> Result<(Client, bool), u32> {
    let flags = CREATE_SUSPENDED | DEBUG_ONLY_THIS_PROCESS;
    if let Some(parent) = parent {
        let handle = parent.as_raw_handle();
        if let Some(mut attribute) = ParentAttribute::new(&handle) {
            let startup = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of_u32::<STARTUPINFOEXW>(),
                    ..Default::default()
                },
                lpAttributeList: attribute.as_ptr(),
            };
            // Refused even with the handle granted, most plausibly when the
            // parent's job object restricts its children. Losing the
            // ancestry is acceptable; losing the client is not.
            match create_with(
                command_line,
                flags | EXTENDED_STARTUPINFO_PRESENT,
                &startup.StartupInfo,
            ) {
                Ok(client) => return Ok((client, true)),
                Err(error) => log_warn!(
                    "bootstrap: reparenting refused, the client starts under the bootstrap, error={error}"
                ),
            }
        }
    }
    let startup = STARTUPINFOW {
        cb: size_of_u32::<STARTUPINFOW>(),
        ..Default::default()
    };
    create_with(command_line, flags, &startup).map(|client| (client, false))
}

fn create_with(
    command_line: &[u16],
    flags: PROCESS_CREATION_FLAGS,
    startup: &STARTUPINFOW,
) -> Result<Client, u32> {
    // CreateProcessW may write into the command line, so each try gets its
    // own copy.
    let mut buffer: Vec<u16> = command_line.iter().copied().chain([0]).collect();
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: a NUL-terminated, writable command line; `startup` is the
    // structure `flags` says it is, and outlives the call.
    let created = unsafe {
        CreateProcessW(
            ptr::null(),
            buffer.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            FALSE,
            flags,
            ptr::null(),
            ptr::null(),
            startup,
            &mut info,
        )
    };
    if created == 0 {
        return Err(last_error());
    }
    // SAFETY: handles just returned to us, each closed once, on drop.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
        )
    };
    Ok(Client {
        process,
        thread,
        id: info.dwProcessId,
        suspended: true,
    })
}

/// An attribute list naming a process as a new process's parent. It holds
/// a pointer to the handle, not its value, so it borrows the handle.
struct ParentAttribute<'a> {
    /// The list's storage, aligned for the pointers in it.
    list: Vec<u64>,
    parent: PhantomData<&'a HANDLE>,
}

impl<'a> ParentAttribute<'a> {
    fn new(parent: &'a HANDLE) -> Option<Self> {
        let mut size = 0;
        // SAFETY: asks only for the size, with no list.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size) };
        let mut list = vec![0u64; size.div_ceil(mem::size_of::<u64>())];
        // SAFETY: `list` holds `size` bytes, aligned for the list.
        if unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut size) }
            == 0
        {
            return None;
        }
        // Moving the vector moves no element, so the list stays where it was
        // initialized; from here, dropping it deletes it.
        let mut attribute = ParentAttribute {
            list,
            parent: PhantomData,
        };
        // SAFETY: an initialized list with room for one attribute, and a
        // handle that outlives it.
        let updated = unsafe {
            UpdateProcThreadAttribute(
                attribute.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                ptr::from_ref(parent).cast(),
                mem::size_of::<HANDLE>(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        (updated != 0).then_some(attribute)
    }

    fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.list.as_mut_ptr().cast()
    }
}

impl Drop for ParentAttribute<'_> {
    fn drop(&mut self) {
        // SAFETY: a list initialized in `new`, deleted once.
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

/// ntdll's `NtRemoveProcessDebug`, which no header declares, so it is
/// resolved when used.
type NtRemoveProcessDebug = unsafe extern "system" fn(HANDLE, HANDLE) -> NTSTATUS;

/// Detach this thread's debugger from the client. It was attached only so
/// that IFEO would leave the client alone; left attached, the client would
/// stop at its first debug event and wait for a debugger that never answers.
fn detach_debugger(client: &Client) -> bool {
    let process = client.process();
    let mut debug_object: HANDLE = ptr::null_mut();
    // SAFETY: queries a handle into `debug_object`, of the size given.
    let queried = unsafe {
        NtQueryInformationProcess(
            process,
            ProcessDebugObjectHandle,
            (&raw mut debug_object).cast(),
            size_of_u32::<HANDLE>(),
            ptr::null_mut(),
        )
    };
    if queried >= 0 {
        let removed = nt_remove_process_debug()
            // SAFETY: the client and the debug object attached to it.
            .map(|remove| unsafe { remove(process, debug_object) });
        // SAFETY: the handle the query opened.
        unsafe { NtClose(debug_object) };
        if removed.is_some_and(|status| status >= 0) {
            return true;
        }
    }
    // The documented way to the same end, from the thread that started the
    // debuggee, which this is.
    // SAFETY: takes a process id.
    let stopped = unsafe { DebugActiveProcessStop(client.id) } != 0;
    if !stopped {
        log_error!(
            "bootstrap: the debugger stayed attached, error={}",
            last_error()
        );
    }
    stopped
}

fn nt_remove_process_debug() -> Option<NtRemoveProcessDebug> {
    let ntdll = wide::nul_terminated("ntdll.dll");
    // SAFETY: NUL-terminated names; ntdll is in every process.
    let export = unsafe {
        GetProcAddress(
            GetModuleHandleW(ntdll.as_ptr()),
            c"NtRemoveProcessDebug".as_ptr().cast(),
        )
    }?;
    // SAFETY: ntdll's export of that name, with that signature.
    Some(unsafe {
        mem::transmute::<unsafe extern "system" fn() -> isize, NtRemoveProcessDebug>(export)
    })
}

/// The process that started this one, normally LeagueClient.exe, opened to
/// be the client's parent. Discord follows the client through that
/// ancestry, and loses it when the bootstrap sits in between.
pub(crate) fn inherited_parent() -> Option<OwnedHandle> {
    // SAFETY: no arguments.
    let parent_id = parent_process_id(unsafe { GetCurrentProcessId() })?;
    // SAFETY: opens a process by id; a null result is checked.
    let handle = unsafe {
        OpenProcess(
            PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION,
            FALSE,
            parent_id,
        )
    };
    if handle.is_null() {
        return None;
    }
    // SAFETY: a handle just returned to us, closed once, on drop.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    plausible_parent(&handle).then_some(handle)
}

fn parent_process_id(id: u32) -> Option<u32> {
    // SAFETY: takes a snapshot of every process; checked below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: a handle just returned to us, closed once, on drop.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of_u32::<PROCESSENTRY32W>(),
        ..Default::default()
    };
    // SAFETY: a snapshot handle and an entry whose size is set.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
    while more {
        if entry.th32ProcessID == id {
            return Some(entry.th32ParentProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    None
}

/// Whether `parent` can be this process's parent. Between the snapshot and
/// the open, the parent may have exited and its id gone to a new process;
/// a process created after this one cannot be its parent.
fn plausible_parent(parent: &OwnedHandle) -> bool {
    // SAFETY: returns a pseudo-handle to this process.
    let this = unsafe { GetCurrentProcess() };
    match (created_at(parent.as_raw_handle()), created_at(this)) {
        (Some(parent), Some(this)) => parent <= this,
        _ => false,
    }
}

fn created_at(process: HANDLE) -> Option<u64> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: four out-parameters, each a FILETIME.
    let read =
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    read.then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Load this DLL into the client.
fn load_core(process: HANDLE) -> bool {
    let Some(path) = module::this_path() else {
        log_error!("bootstrap: the client runs without the core, its own path is unknown");
        return false;
    };
    match inject::inject(process, path, inject::TIMEOUT) {
        Ok(()) => true,
        Err(error) => {
            log_error!("bootstrap: the client runs without the core, error={error}");
            false
        }
    }
}

fn size_of_u32<T>() -> u32 {
    u32::try_from(mem::size_of::<T>()).unwrap_or(u32::MAX)
}

fn last_error() -> u32 {
    // SAFETY: reads this thread's last error.
    unsafe { GetLastError() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use crate::wide::nul_terminated;
    use std::ffi::c_void;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::Threading::GetProcessId;

    /// cmd.exe, exiting with `code`: a client that needs no League.
    fn stand_in(code: u32) -> Vec<u16> {
        format!("\"{}\" /d /c exit {code}", testing::shell())
            .encode_utf16()
            .collect()
    }

    fn this_process(access: u32) -> OwnedHandle {
        // SAFETY: opens this process; checked below.
        let handle = unsafe { OpenProcess(access, FALSE, GetCurrentProcessId()) };
        assert!(!handle.is_null());
        // SAFETY: a handle just returned to us.
        unsafe { OwnedHandle::from_raw_handle(handle) }
    }

    fn exited(code: u32, reparented: bool, injected: bool) -> Outcome {
        Outcome::Exited {
            code,
            reparented,
            detached: true,
            injected,
        }
    }

    /// `start`, on a thread of its own with a deadline: a client left
    /// waiting on a debugger fails the test rather than hanging it. The
    /// thread that starts a debuggee is its debugger, and when that thread's
    /// process exits, so does the debuggee.
    fn start_within(
        command_line: Vec<u16>,
        parent: impl FnOnce() -> Option<OwnedHandle> + Send + 'static,
        inject: impl FnOnce(HANDLE) -> bool + Send + 'static,
    ) -> Outcome {
        let _alone = testing::processes();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || sender.send(start(&command_line, parent, inject)));
        receiver
            .recv_timeout(Duration::from_secs(60))
            .expect("the client ran to its exit within a minute")
    }

    #[test]
    fn the_client_runs_to_its_exit_code() {
        assert_eq!(
            start_within(stand_in(7), || None, |_| true),
            exited(7, false, true)
        );
    }

    #[test]
    fn the_client_is_reparented_when_the_parent_allows_it() {
        let parent = this_process(PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION);
        assert_eq!(
            start_within(stand_in(7), move || Some(parent), |_| true),
            exited(7, true, true)
        );
    }

    #[test]
    fn a_refused_reparent_is_retried_without_it() {
        // Allowed to query the process, not to create children under it.
        let parent = this_process(PROCESS_QUERY_LIMITED_INFORMATION);
        assert_eq!(
            start_within(stand_in(7), move || Some(parent), |_| true),
            exited(7, false, true)
        );
    }

    #[test]
    fn a_core_that_fails_to_load_still_leaves_the_client_running() {
        let missing = nul_terminated(r"C:\pengu-rust\no such folder\core.dll");
        let outcome = start_within(
            stand_in(7),
            || None,
            move |process| {
                let result = inject::inject(process, &missing, inject::TIMEOUT);
                assert_eq!(result, Err(inject::Error::NotLoaded));
                result.is_ok()
            },
        );
        assert_eq!(outcome, exited(7, false, false));
    }

    #[test]
    fn a_core_that_takes_too_long_to_load_still_leaves_the_client_running() {
        let sleep = inject::kernel32_export(c"Sleep");
        let started = Instant::now();
        let outcome = start_within(
            stand_in(7),
            || None,
            move |process| {
                // A load that would take a minute: kernel32's Sleep, given 60000.
                // SAFETY: Sleep takes one argument, its milliseconds.
                let result = unsafe {
                    inject::run(
                        process,
                        sleep,
                        60_000 as *const c_void,
                        Duration::from_millis(300),
                    )
                };
                assert_eq!(result, Err(inject::Error::Timeout));
                result.is_ok()
            },
        );
        assert_eq!(outcome, exited(7, false, false));
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_panic_while_loading_the_core_still_leaves_the_client_running() {
        let outcome = start_within(
            stand_in(7),
            || None,
            |_| panic!("on purpose, while loading the core"),
        );
        assert_eq!(outcome, exited(7, false, false));
    }

    #[test]
    fn a_panic_while_finding_the_parent_still_leaves_the_client_running() {
        let outcome = start_within(
            stand_in(7),
            || panic!("on purpose, while finding the parent"),
            |_| true,
        );
        assert_eq!(outcome, exited(7, false, true));
    }

    #[test]
    fn a_command_line_naming_nothing_is_not_created() {
        let missing: Vec<u16> = r"C:\pengu-rust\no such folder\LeagueClientUx.exe"
            .encode_utf16()
            .collect();
        assert!(matches!(
            start_within(missing, || None, |_| true),
            Outcome::NotCreated { error: 2 | 3 }
        ));
    }

    #[test]
    fn the_inherited_parent_is_the_process_that_started_this_one() {
        let parent = inherited_parent().unwrap();
        // SAFETY: a live process handle.
        let id = unsafe { GetProcessId(parent.as_raw_handle()) };
        // SAFETY: no arguments.
        let this = unsafe { GetCurrentProcessId() };
        assert_eq!(Some(id), parent_process_id(this));
    }
}
