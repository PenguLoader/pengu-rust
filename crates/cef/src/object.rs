//! Objects implemented in Rust that CEF holds references to: a resource
//! handler, a V8 handler, a task.
//!
//! An [`Object`] is the CEF structure, then the reference count, then the
//! Rust state. CEF sees a pointer to the structure, and its members find the
//! state behind it. Declared through [`implement!`](crate::implement).

use std::ffi::c_int;
use std::mem;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicUsize, Ordering, fence};

use pengu_cef_sys::cef_base_ref_counted_t;
use pengu_common::guard;

use crate::{Ref, RefCounted};

/// A CEF structure `T`, its reference count, and the Rust state `S` its
/// members run against.
#[repr(C)]
pub struct Object<T, S> {
    cef: T,
    count: AtomicUsize,
    state: S,
}

impl<T: RefCounted, S: Send + Sync> Object<T, S> {
    /// Make `cef`, its members set, into an object holding `state`, with one
    /// reference: the returned one's. The object is freed, and `state`
    /// dropped, when the last reference is released, on whichever thread
    /// releases it.
    pub fn create(mut cef: T, state: S) -> Ref<T> {
        // SAFETY: `T` is reference counted, so `base` is its first field.
        let base = unsafe { &mut *ptr::from_mut(&mut cef).cast::<cef_base_ref_counted_t>() };
        base.size = mem::size_of::<T>();
        base.add_ref = Some(add_ref::<T, S>);
        base.release = Some(release::<T, S>);
        base.has_one_ref = Some(has_one_ref::<T, S>);
        base.has_at_least_one_ref = Some(has_at_least_one_ref::<T, S>);

        let object = NonNull::from(Box::leak(Box::new(Self {
            cef,
            count: AtomicUsize::new(1),
            state,
        })));
        // SAFETY: a live object of type `T`, `cef` being its first field;
        // its one reference goes to the result.
        match unsafe { Ref::from_raw(object.as_ptr().cast::<T>()) } {
            Some(object) => object,
            None => unreachable!("a box is never null"),
        }
    }

    /// The state of the object a member is called on.
    ///
    /// # Safety
    ///
    /// `this` is an object `create` made with these types, and alive: what CEF
    /// passes a member as its `self`.
    pub unsafe fn state<'a>(this: *mut T) -> &'a S {
        // SAFETY: by the caller's contract, `this` begins an Object<T, S>.
        unsafe { &(*this.cast::<Self>()).state }
    }
}

impl<T, S> std::fmt::Debug for Object<T, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Object")
            .field("count", &self.count.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// The object behind a `base` CEF passes.
///
/// # Safety
///
/// `base` is the first field of a live `Object<T, S>`.
unsafe fn object<'a, T, S>(base: *mut cef_base_ref_counted_t) -> &'a Object<T, S> {
    // SAFETY: by the caller's contract.
    unsafe { &*base.cast::<Object<T, S>>() }
}

unsafe extern "C" fn add_ref<T, S>(base: *mut cef_base_ref_counted_t) {
    guard(
        "cef: add_ref",
        || (),
        || {
            // SAFETY: CEF passes the base of an object `create` made.
            unsafe { object::<T, S>(base) }
                .count
                .fetch_add(1, Ordering::Relaxed);
        },
    );
}

unsafe extern "C" fn release<T, S>(base: *mut cef_base_ref_counted_t) -> c_int {
    guard(
        "cef: release",
        || 0,
        || {
            // SAFETY: CEF passes the base of an object `create` made, and lets
            // go of the reference it held.
            let last = unsafe { object::<T, S>(base) }
                .count
                .fetch_sub(1, Ordering::Release)
                == 1;
            if !last {
                return 0;
            }
            // Every use of the object through other references happens
            // before it is freed.
            fence(Ordering::Acquire);
            // SAFETY: the last reference is gone, and `create` boxed the object.
            drop(unsafe { Box::from_raw(base.cast::<Object<T, S>>()) });
            1
        },
    )
}

unsafe extern "C" fn has_one_ref<T, S>(base: *mut cef_base_ref_counted_t) -> c_int {
    guard(
        "cef: has_one_ref",
        || 0,
        || {
            // SAFETY: CEF passes the base of a live object `create` made.
            let count = unsafe { object::<T, S>(base) }
                .count
                .load(Ordering::Acquire);
            c_int::from(count == 1)
        },
    )
}

unsafe extern "C" fn has_at_least_one_ref<T, S>(base: *mut cef_base_ref_counted_t) -> c_int {
    guard(
        "cef: has_at_least_one_ref",
        || 0,
        || {
            // SAFETY: CEF passes the base of a live object `create` made.
            let count = unsafe { object::<T, S>(base) }
                .count
                .load(Ordering::Acquire);
            c_int::from(count >= 1)
        },
    )
}

/// Implement a CEF structure's members as methods of a Rust type, and give
/// the type an `into_cef` that makes a value of it into the CEF object.
///
/// ```ignore
/// implement! {
///     impl cef_v8handler_t for Natives {
///         fn execute(
///             &self,
///             name: *const cef_string_t,
///             object: *mut cef_v8value_t,
///             arguments_count: usize,
///             arguments: *const *mut cef_v8value_t,
///             retval: *mut *mut cef_v8value_t,
///             exception: *mut cef_string_t,
///         ) -> c_int {
///             ...
///         }
///     }
/// }
///
/// let handler: Ref<cef_v8handler_t> = Natives::new().into_cef();
/// ```
///
/// Each method is the member's signature with `&self` for the structure: a
/// signature that differs from the bindings' fails to compile. The members
/// left out stay empty, as CEF reads a member it was not given. Each call
/// runs inside the guard: after a panic the member returns zero.
#[macro_export]
macro_rules! implement {
    (
        $(#[$meta:meta])*
        impl $cef:ident for $state:ty {
            $(
                $(#[$member_meta:meta])*
                fn $member:ident(&$this:ident $(, $argument:ident: $ty:ty)* $(,)?) $(-> $ret:ty)? $body:block
            )*
        }
    ) => {
        impl $state {
            $(
                $(#[$member_meta])*
                #[allow(clippy::too_many_arguments)]
                fn $member(&$this $(, $argument: $ty)*) $(-> $ret)? $body
            )*

            $(#[$meta])*
            /// This value as the CEF object, with one reference: the
            /// returned one's.
            fn into_cef(self) -> $crate::Ref<$cef> {
                #[allow(unused_mut)]
                let mut cef = <$cef as ::core::default::Default>::default();
                $(
                    cef.$member = ::core::option::Option::Some({
                        #[allow(clippy::too_many_arguments)]
                        unsafe extern "C" fn $member(this: *mut $cef $(, $argument: $ty)*) $(-> $ret)? {
                            $crate::__private::guard(
                                ::core::concat!(::core::stringify!($state), "::", ::core::stringify!($member)),
                                || $crate::__private::Zero::ZERO,
                                || {
                                    // SAFETY: CEF calls a member with its own
                                    // object, which `into_cef` made.
                                    let state = unsafe { $crate::Object::<$cef, $state>::state(this) };
                                    state.$member($($argument),*)
                                },
                            )
                        }
                        $member
                    });
                )*
                $crate::Object::create(cef, self)
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use std::ffi::c_int;
    use std::panic;
    use std::ptr;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use pengu_cef_sys::{cef_base_ref_counted_t, cef_string_t, cef_v8handler_t, cef_v8value_t};

    use crate::{CefStr, CefString, call};

    /// A V8 handler that answers 1 for its own name, and counts its drops.
    struct Native {
        name: &'static str,
        drops: &'static AtomicUsize,
    }

    impl Drop for Native {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    crate::implement! {
        impl cef_v8handler_t for Native {
            fn execute(
                &self,
                name: *const cef_string_t,
                _object: *mut cef_v8value_t,
                _arguments_count: usize,
                _arguments: *const *mut cef_v8value_t,
                _retval: *mut *mut cef_v8value_t,
                _exception: *mut cef_string_t,
            ) -> c_int {
                // SAFETY: CEF passes the function's name, alive for the call.
                let name = unsafe { CefStr::from_raw(name) };
                if name == "panic" {
                    panic!("on purpose, in a member");
                }
                c_int::from(name == self.name)
            }
        }
    }

    /// A V8 handler with no members.
    struct Empty;

    crate::implement! {
        impl cef_v8handler_t for Empty {}
    }

    fn execute(handler: &crate::Ref<cef_v8handler_t>, name: &str) -> c_int {
        let name = CefString::new(name);
        // SAFETY: a live handler, given a live name and null for the rest,
        // which this one ignores.
        unsafe {
            call!(handler.execute(
                name.as_raw(),
                ptr::null_mut(),
                0,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut()
            ))
        }
    }

    fn base_call(
        handler: *mut cef_v8handler_t,
        member: fn(
            &cef_base_ref_counted_t,
        ) -> Option<unsafe extern "C" fn(*mut cef_base_ref_counted_t) -> c_int>,
    ) -> c_int {
        let base = handler.cast::<cef_base_ref_counted_t>();
        // SAFETY: a live object, `base` first, as CEF calls it.
        unsafe { member(&*base).unwrap()(base) }
    }

    #[test]
    fn an_implemented_object_runs_its_members() {
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        let handler = Native {
            name: "LoadDataStore",
            drops: &DROPS,
        }
        .into_cef();
        assert_eq!(execute(&handler, "LoadDataStore"), 1);
        assert_eq!(execute(&handler, "SaveDataStore"), 0);
        assert_eq!(handler.base.size, std::mem::size_of::<cef_v8handler_t>());
    }

    #[test]
    fn an_implemented_object_is_freed_once_when_its_count_reaches_zero() {
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        let handler = Native {
            name: "x",
            drops: &DROPS,
        }
        .into_cef();
        let one = |raw| base_call(raw, |base| base.has_one_ref);
        let alive = |raw| base_call(raw, |base| base.has_at_least_one_ref);

        assert_eq!(one(handler.as_ptr()), 1);
        let held = handler.clone();
        assert_eq!(one(handler.as_ptr()), 0);
        drop(held);
        assert_eq!(one(handler.as_ptr()), 1);

        // Handed to CEF, which takes another reference and lets both go.
        let raw = handler.into_raw();
        // SAFETY: a live object, as CEF calls it.
        unsafe { (*raw).base.add_ref.unwrap()(raw.cast()) };
        assert_eq!(alive(raw), 1);
        assert_eq!(base_call(raw, |base| base.release), 0);
        assert_eq!(DROPS.load(Ordering::SeqCst), 0);
        assert_eq!(base_call(raw, |base| base.release), 1);
        assert_eq!(DROPS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_panicking_member_answers_zero() {
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        let handler = Native {
            name: "panic",
            drops: &DROPS,
        }
        .into_cef();
        assert_eq!(execute(&handler, "panic"), 0);
    }

    #[test]
    fn a_member_the_object_lacks_panics_with_its_name() {
        let handler = Empty.into_cef();
        let panicked = panic::catch_unwind(panic::AssertUnwindSafe(|| execute(&handler, "x")));
        let payload = panicked.unwrap_err();
        let message = payload.downcast_ref::<String>().unwrap();
        assert_eq!(message, "cef: the object has no execute");
    }
}
