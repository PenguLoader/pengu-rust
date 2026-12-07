//! The core: `core.dll`, loaded into the League client's CEF processes, and
//! the bootstrap that loads it there.
//!
//! Windows runs the bootstrap through IFEO, `rundll32 "<core.dll>", #6000`,
//! in place of LeagueClientUx.exe. It starts the client suspended, loads
//! this DLL into it, and waits for it to exit. In the client, `DllMain`
//! hooks `CreateProcessW`, so each renderer gets the DLL the same way.

#[cfg(windows)]
mod attach;
#[cfg(windows)]
mod bootstrap;
#[cfg(windows)]
mod browser;
mod config;
#[cfg(windows)]
mod dialog;
#[cfg(windows)]
mod entry;
#[cfg(windows)]
mod image;
#[cfg(windows)]
mod inject;
#[cfg(windows)]
mod launcher;
#[cfg(windows)]
mod module;
#[cfg(windows)]
mod os;
mod paths;
#[cfg(windows)]
mod renderer;
mod role;
#[cfg(windows)]
mod shell;
#[cfg(all(test, windows))]
mod testing;
mod userinfo;
mod wide;
#[cfg(windows)]
mod window;
