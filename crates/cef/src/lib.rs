//! The safe layer over CEF's C API: strings, owning references, objects
//! implemented in Rust, and the macros that call through members and bind
//! them.
//!
//! The C++ core did this by hand: `obj->member(obj, ...)` at each call, an
//! `add_ref` or `release` at each site, a `CefRefCount<T>` for each object
//! it implemented. Here a call is [`call!`], a reference is a [`Ref`] that
//! releases on drop, and an object is a Rust type given its members by
//! [`implement!`].

mod object;
pub mod promise;
mod refs;
mod string;
pub mod v8;

pub use object::Object;
pub use refs::{AsSelf, Ref, RefCounted};
pub use string::{CefStr, CefString, UserFreeString};

/// What the macros expand to, kept out of the public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::refs::missing;
    pub use crate::string::{Literal, utf16, utf16_len};
    pub use pengu_common::{Zero, guard};
}
