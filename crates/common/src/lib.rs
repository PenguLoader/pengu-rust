//! What every crate of the core shares: the log, and the guard that stops a
//! panic where C calls in.

mod guard;
pub mod log;

pub use guard::guard;
