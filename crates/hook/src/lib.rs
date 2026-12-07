//! Hooks: a trampoline engine that patches a function once, and the macros
//! that hook an export or swap a member of a CEF struct.
//!
//! An export hook overwrites the function's first instructions with
//! `movabs rax, hook; jmp rax`, and moves them to a stub within 2 GB of the
//! function, followed by a jump back to the rest of it. The original runs
//! through that stub, so the patch stays in place while it runs: calls made
//! meanwhile, nested or from other threads, reach the hook as well. Control
//! moves by `jmp` only, never by `ret`, which CET's shadow stack would end
//! the process for.
//!
//! A member hook swaps a function pointer in a struct and keeps the old one.
//!
//! Every hook's body runs inside `pengu_common::guard`: a panic is logged,
//! and the caller gets what the original returns.
//!
//! A function whose work is not wanted at all is made to return zero at
//! once ([`return_zero`]), with no stub.

mod error;
mod export;
mod member;
#[cfg(windows)]
mod memory;
#[cfg(windows)]
mod patch;
mod relocate;
#[cfg(all(test, windows))]
mod tests;

pub use error::Error;
pub use export::{Hook, Patched};
pub use member::MemberHook;
#[cfg(windows)]
pub use patch::return_zero;
/// What a member hook returns when its member had no original.
pub use pengu_common::Zero;

/// What the macros expand to, kept out of the public API.
#[doc(hidden)]
pub mod __private {
    pub use core::cell::Cell;
    pub use pengu_common::guard;
}
