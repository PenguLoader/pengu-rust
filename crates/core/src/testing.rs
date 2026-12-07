//! What the tests share.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Held by every test that starts a process, and by the one that hooks
/// `CreateProcessW`, so that no thread is inside `CreateProcessW` while it
/// is patched.
pub(crate) fn processes() -> MutexGuard<'static, ()> {
    static PROCESSES: Mutex<()> = Mutex::new(());
    PROCESSES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// cmd.exe, which the tests run as a stand-in for the client.
pub(crate) fn shell() -> String {
    std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into())
}
