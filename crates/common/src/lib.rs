//! What every crate of the core shares: the log, the guard that stops a
//! panic where C calls in, and the zero an entry falls back on.

mod guard;
pub mod log;
mod zero;

pub use guard::guard;
pub use zero::Zero;
