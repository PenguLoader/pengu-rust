//! Leveled logging.
//!
//! Every line goes to the debugger's output, where a debugger or DebugView
//! reads it from any process, the client's included, without a console. A
//! debug build also writes it to the console `open_console` gives the
//! process, or else to standard error.

use std::fmt;
use std::io::Write as _;
use std::sync::OnceLock;

/// Severity, ordered from most to least severe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    /// Fixed-width tag, so lines align.
    pub const fn tag(self) -> &'static str {
        match self {
            Level::Error => "ERR ",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DBG ",
        }
    }
}

/// Receives each formatted line. It may be called from any thread, and must
/// not log.
pub type Sink = fn(Level, &str);

static SINK: OnceLock<Sink> = OnceLock::new();

/// Replace the default sink. Once only: a later call is refused and returns
/// false.
pub fn set_sink(sink: Sink) -> bool {
    SINK.set(sink).is_ok()
}

/// What the macros call.
#[doc(hidden)]
pub fn write(level: Level, args: fmt::Arguments<'_>) {
    let line = format!("[pengu] {} {args}", level.tag());
    SINK.get().copied().unwrap_or(default_sink)(level, &line);
}

/// The screen buffer of the console `open_console` gave this process.
#[cfg(all(windows, debug_assertions))]
static CONSOLE: OnceLock<usize> = OnceLock::new();

fn default_sink(_level: Level, line: &str) {
    #[cfg(windows)]
    {
        let wide: Vec<u16> = line.encode_utf16().chain("\n\0".encode_utf16()).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW(wide.as_ptr())
        };
        #[cfg(debug_assertions)]
        if let Some(&console) = CONSOLE.get() {
            let len = u32::try_from(wide.len().saturating_sub(1)).unwrap_or(0);
            // SAFETY: a screen buffer this process opened and never closes,
            // and `len` units of `wide`.
            unsafe {
                windows_sys::Win32::System::Console::WriteConsoleW(
                    console as windows_sys::Win32::Foundation::HANDLE,
                    wide.as_ptr(),
                    len,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            return;
        }
    }
    if cfg!(debug_assertions) {
        // A process without a valid standard error drops the line; nothing
        // here may panic, since the guard logs from its fallback path.
        let _ = writeln!(std::io::stderr(), "{line}");
    }
}

/// Give this process a console titled `title`, which the log then writes
/// to. Debug builds only, as the C++ core did; a release build logs to the
/// debugger's output alone.
pub fn open_console(title: &str) {
    #[cfg(all(windows, debug_assertions))]
    {
        use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        use windows_sys::Win32::System::Console::{AllocConsole, SetConsoleTitleW};

        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let conout: Vec<u16> = "CONOUT$".encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: the calls take no pointers but `wide` and `conout`, which
        // are NUL-terminated and outlive them. A process that already has a
        // console keeps it: AllocConsole fails and the title still applies.
        unsafe {
            AllocConsole();
            SetConsoleTitleW(wide.as_ptr());
            // The console's own screen buffer, as the C++ core reopened its
            // standard output on it: a GUI process's standard handles may
            // lead somewhere else.
            let console = CreateFileW(
                conout.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if console != INVALID_HANDLE_VALUE {
                let _ = CONSOLE.set(console as usize);
            }
        }
    }
    #[cfg(not(all(windows, debug_assertions)))]
    let _ = title;
}

/// Log at error level: a feature that failed, or a panic stopped at an entry.
#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::log::write($crate::log::Level::Error, ::std::format_args!($($arg)*))
    };
}

/// Log at warning level: something recovered from.
#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::log::write($crate::log::Level::Warn, ::std::format_args!($($arg)*))
    };
}

/// Log at info level: lifecycle.
#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::log::write($crate::log::Level::Info, ::std::format_args!($($arg)*))
    };
}

/// Log at debug level: detail, compiled out of release builds.
#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => {
        if ::std::cfg!(debug_assertions) {
            $crate::log::write($crate::log::Level::Debug, ::std::format_args!($($arg)*))
        }
    };
}
