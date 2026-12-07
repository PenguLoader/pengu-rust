//! A member of a C struct of function pointers, swapped for a hook that
//! keeps the member's value as its original.

use std::mem;
use std::sync::OnceLock;

use crate::Error;

/// What a hooked member returns when it has no original to call: zero, as a
/// caller reads a member it was never given.
pub trait Zero: Copy {
    /// The zero value.
    const ZERO: Self;
}

macro_rules! zero {
    ($($ty:ty),*) => {
        $(impl Zero for $ty { const ZERO: Self = 0; })*
    };
}
zero!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl Zero for () {
    const ZERO: Self = ();
}

impl<T> Zero for *const T {
    const ZERO: Self = std::ptr::null();
}

impl<T> Zero for *mut T {
    const ZERO: Self = std::ptr::null_mut();
}

impl<T: Copy> Zero for Option<T> {
    const ZERO: Self = None;
}

/// A hook on a member, `F` being the member's function pointer type.
/// Declared through [`member_hook!`](crate::member_hook), which routes every
/// call through the guard.
#[derive(Debug)]
pub struct MemberHook<F> {
    name: &'static str,
    /// The member's value when first hooked. `Some(None)` when the member
    /// was empty: the hook then has no original to call.
    original: OnceLock<Option<F>>,
}

impl<F: Copy> MemberHook<F> {
    /// A hook not yet installed, named `name` in the log.
    pub const fn new(name: &'static str) -> Self {
        const {
            assert!(
                mem::size_of::<Option<F>>() == mem::size_of::<usize>(),
                "a member hook's type is a function pointer"
            );
        }
        Self {
            name,
            original: OnceLock::new(),
        }
    }

    /// The name the log uses.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Put `detour` in `slot`, keeping what it held as the original.
    ///
    /// A slot that already holds `detour` is left alone. The hook keeps one
    /// original, so a slot holding a value other than that original is
    /// refused: its own original would be lost.
    pub fn install(&self, slot: &mut Option<F>, detour: F) -> Result<(), Error> {
        let current = *slot;
        if bits(current) == bits(Some(detour)) {
            return Ok(());
        }
        let original = *self.original.get_or_init(|| current);
        if bits(original) != bits(current) {
            return Err(Error::OtherOriginal);
        }
        *slot = Some(detour);
        Ok(())
    }

    /// The original, `None` when not installed or when the member was empty.
    pub fn original(&self) -> Option<F> {
        self.original.get().copied().flatten()
    }
}

/// A member's value as an address, so values compare by address rather than
/// through function pointer equality.
fn bits<F: Copy>(value: Option<F>) -> usize {
    // SAFETY: `Option<F>` is a nullable function pointer, as
    // `MemberHook::new` asserts.
    unsafe { mem::transmute_copy::<Option<F>, usize>(&value) }
}

/// Declare a hook on a member: a module with `install`, `original`, and the
/// hook itself, whose body runs inside the guard.
///
/// ```ignore
/// member_hook! {
///     /// Logs each event.
///     pub(crate) unsafe extern "C" fn on_event(this: *mut Handler, event: i32) -> i32
///     |original| {
///         original(this, event)
///     }
/// }
///
/// on_event::install(&mut handler.on_event)?;
/// ```
///
/// The body sees the arguments by name, and `original`, which calls the
/// member's original value, or returns zero where the member was empty. If
/// the body panics, the panic is logged and the hook returns what the
/// original returned when the body had called it, or else calls it now.
#[macro_export]
macro_rules! member_hook {
    (
        $(#[$meta:meta])*
        $vis:vis unsafe extern $abi:literal fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?
        |$original:ident| $body:block
    ) => {
        $(#[$meta])*
        #[allow(unreachable_pub)]
        $vis mod $name {
            #[allow(unused_imports)]
            use super::*;

            /// The member's function type.
            pub type Fn = unsafe extern $abi fn($($ty),*) $(-> $ret)?;

            static HOOK: $crate::MemberHook<Fn> =
                $crate::MemberHook::new(::core::module_path!());

            /// Put this hook in `slot`, keeping what it held as the original.
            #[allow(dead_code)]
            pub fn install(
                slot: &mut ::core::option::Option<Fn>,
            ) -> ::core::result::Result<(), $crate::Error> {
                HOOK.install(slot, hook)
            }

            /// The original, `None` when not installed or the member was empty.
            #[allow(dead_code)]
            pub fn original() -> ::core::option::Option<Fn> {
                HOOK.original()
            }

            #[allow(clippy::too_many_arguments)]
            unsafe extern $abi fn hook($($arg: $ty),*) $(-> $ret)? {
                let returned = $crate::__private::Cell::new(::core::option::Option::None);
                $crate::__private::guard(
                    HOOK.name(),
                    || match returned.get() {
                        ::core::option::Option::Some(value) => value,
                        ::core::option::Option::None => match HOOK.original() {
                            // SAFETY: the member's own value, given what the
                            // member was given.
                            ::core::option::Option::Some(original) => unsafe { original($($arg),*) },
                            ::core::option::Option::None => $crate::Zero::ZERO,
                        },
                    },
                    || {
                        #[allow(unused_variables)]
                        let $original = |$($arg: $ty),*| {
                            let value = match HOOK.original() {
                                // SAFETY: the member's own value, and the
                                // body answers for the arguments it passes.
                                ::core::option::Option::Some(original) => unsafe { original($($arg),*) },
                                ::core::option::Option::None => $crate::Zero::ZERO,
                            };
                            returned.set(::core::option::Option::Some(value));
                            value
                        };
                        $body
                    },
                )
            }
        }
    };
}
