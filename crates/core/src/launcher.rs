//! Renderers get the core the way the client does: the browser's
//! `CreateProcessW` starts each one suspended, loads this DLL into it, then
//! lets it run.

use std::ffi::c_void;
use std::mem;

use pengu_common::{guard, log_debug, log_error, log_info};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, ResumeThread, STARTUPINFOW,
};
use windows_sys::core::{BOOL, PCWSTR, PWSTR};

use crate::{inject, module, role, wide};

pengu_hook::export_hook! {
    /// `CreateProcessW` in the browser.
    unsafe extern "system" fn create_process_w(
        application_name: PCWSTR,
        command_line: PWSTR,
        process_attributes: *const SECURITY_ATTRIBUTES,
        thread_attributes: *const SECURITY_ATTRIBUTES,
        inherit_handles: BOOL,
        creation_flags: PROCESS_CREATION_FLAGS,
        environment: *const c_void,
        current_directory: PCWSTR,
        startup_info: *const STARTUPINFOW,
        process_information: *mut PROCESS_INFORMATION,
    ) -> BOOL
    |original| {
        // SAFETY: CreateProcessW's command line is null or a NUL-terminated
        // string that outlives the call.
        let command = unsafe { wide::from_ptr(command_line) };
        if !command.is_some_and(role::starts_renderer) {
            return original(
                application_name,
                command_line,
                process_attributes,
                thread_attributes,
                inherit_handles,
                creation_flags,
                environment,
                current_directory,
                startup_info,
                process_information,
            );
        }

        // Suspended, so the core is in before the renderer's first
        // instruction. A caller that asked for a suspended process itself
        // gets it back suspended.
        let resume = creation_flags & CREATE_SUSPENDED == 0;
        let created = original(
            application_name,
            command_line,
            process_attributes,
            thread_attributes,
            inherit_handles,
            creation_flags | CREATE_SUSPENDED,
            environment,
            current_directory,
            startup_info,
            process_information,
        );
        if created != 0 {
            // SAFETY: filled in by the call that just succeeded.
            let info = unsafe { &*process_information };
            guard("launcher: load", || (), || load_core(info.hProcess, info.dwProcessId));
            // SAFETY: the renderer's thread handle, as the call returned it.
            if resume && unsafe { ResumeThread(info.hThread) } == u32::MAX {
                log_error!("launcher: a renderer's thread did not resume, pid={}", info.dwProcessId);
            }
        }
        created
    }
}

/// Hook the browser's `CreateProcessW`. In the browser only, at attach,
/// while the client's own threads are still suspended.
pub(crate) fn install() {
    let Some(target) = create_process_w_export() else {
        log_error!("launcher: renderers run without the core, kernel32 has no CreateProcessW");
        return;
    };
    // SAFETY: kernel32's CreateProcessW, of the hook's type. Only the thread
    // in DllMain runs, so nothing is inside it while it is patched.
    match unsafe { create_process_w::install(target) } {
        Ok(patched) => log_debug!(
            "launcher: CreateProcessW hooked, target={:#x}, covered={}, stub={:#x}",
            patched.target,
            patched.covered,
            patched.stub
        ),
        Err(error) => {
            log_error!(
                "launcher: renderers run without the core, CreateProcessW not hooked, error={error}"
            );
        }
    }
}

/// kernel32's own `CreateProcessW`. Not the address of the import in this
/// DLL, which is a stub of its own that only this DLL's calls go through.
fn create_process_w_export() -> Option<create_process_w::Fn> {
    let kernel32 = wide::nul_terminated("kernel32.dll");
    // SAFETY: NUL-terminated names; kernel32 is in every process.
    let export = unsafe {
        GetProcAddress(
            GetModuleHandleW(kernel32.as_ptr()),
            c"CreateProcessW".as_ptr().cast(),
        )
    }?;
    // SAFETY: the export of that name has CreateProcessW's signature.
    Some(unsafe {
        mem::transmute::<unsafe extern "system" fn() -> isize, create_process_w::Fn>(export)
    })
}

fn load_core(process: HANDLE, pid: u32) {
    let Some(path) = module::this_path() else {
        log_error!(
            "launcher: a renderer runs without the core, its own path is unknown, pid={pid}"
        );
        return;
    };
    match inject::inject(process, path, inject::TIMEOUT) {
        Ok(()) => log_info!("launcher: the core is in a renderer, pid={pid}"),
        Err(error) => {
            log_error!("launcher: a renderer runs without the core, pid={pid}, error={error}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    /// The hook on this machine's own kernel32: its prologue moves to a
    /// stub, and a process that is not a renderer starts as it would have.
    #[test]
    fn kernel32_create_process_w_is_hooked_and_passes_other_processes_through() {
        let _alone = testing::processes();
        install();
        assert!(create_process_w::original().is_some());

        let target = create_process_w_export().unwrap();
        // SAFETY: the patched entry, 12 bytes of code.
        let entry = unsafe { std::slice::from_raw_parts(target as *const u8, 12) };
        assert_eq!(entry[..2], [0x48, 0xB8]);
        assert_eq!(entry[10..], [0xFF, 0xE0]);

        let status = std::process::Command::new(testing::shell())
            .args(["/d", "/c", "exit 3"])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(3));
    }
}
