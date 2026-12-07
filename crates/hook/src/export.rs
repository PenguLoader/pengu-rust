//! A function patched to jump to its hook, and the trampoline that runs the
//! original.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::Error;

/// Installs run one at a time, so two hooks on one function chain rather
/// than race: the second moves the first's patch into its own stub.
static INSTALLING: Mutex<()> = Mutex::new(());

/// A hook on a function, `F` being its pointer type. Declared through
/// [`export_hook!`](crate::export_hook), which routes every call through
/// the guard.
#[derive(Debug)]
pub struct Hook<F> {
    name: &'static str,
    /// The trampoline, stored before the patch is written. Null until then.
    original: AtomicPtr<c_void>,
    function: PhantomData<F>,
}

/// What an install changed, for the log and the tests.
#[derive(Clone, Copy, Debug)]
pub struct Patched {
    /// The patched function.
    pub target: usize,
    /// How many of its bytes the patch replaced.
    pub covered: usize,
    /// The trampoline: the moved instructions and the jump back.
    pub stub: usize,
    /// The trampoline's length in bytes.
    pub stub_len: usize,
}

impl<F: Copy> Hook<F> {
    /// A hook not yet installed, named `name` in the log.
    pub const fn new(name: &'static str) -> Self {
        const {
            assert!(
                mem::size_of::<F>() == mem::size_of::<*const c_void>(),
                "a hook's type is a function pointer"
            );
        }
        Self {
            name,
            original: AtomicPtr::new(ptr::null_mut()),
            function: PhantomData,
        }
    }

    /// The name the log uses.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Patch `target` to jump to `detour`, keeping a trampoline that runs
    /// the original.
    ///
    /// The patch is written once and never removed. Calls that arrive while
    /// the original runs, nested or from other threads, reach `detour` too.
    ///
    /// # Safety
    ///
    /// `target` is the entry of a function of type `F`, and nothing jumps
    /// into the bytes the patch replaces, which are the instructions in its
    /// first 12 bytes. While other threads run, those bytes should be one
    /// instruction, as an import thunk's are.
    #[cfg(windows)]
    pub unsafe fn install(&self, target: F, detour: F) -> Result<Patched, Error> {
        let target = address(target).cast::<u8>().cast_mut();
        let _one_at_a_time = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.original.load(Ordering::Acquire).is_null() {
            return Err(Error::AlreadyInstalled);
        }

        // SAFETY: the caller vouches for `target`, and installs are serial.
        let code = unsafe { crate::memory::read_code(target) }?;
        let stub = crate::memory::allocate_near(target as usize)?;
        let relocated = match crate::relocate::relocate(code, target as u64, stub as u64) {
            Ok(relocated) => relocated,
            Err(error) => {
                crate::memory::release(stub);
                return Err(error);
            }
        };
        // SAFETY: `stub` is fresh from allocate_near.
        if let Err(error) = unsafe { crate::memory::write_stub(stub, &relocated.code) } {
            crate::memory::release(stub);
            return Err(error);
        }

        // The trampoline is reachable before any call can reach the hook.
        self.original.store(stub.cast(), Ordering::Release);
        let patch = crate::relocate::patch(address(detour) as u64);
        // SAFETY: the caller vouches for the covered bytes.
        unsafe { crate::memory::write_patch(target, &patch, relocated.covered) }?;

        Ok(Patched {
            target: target as usize,
            covered: relocated.covered,
            stub: stub as usize,
            stub_len: relocated.code.len(),
        })
    }

    /// The original, through the trampoline. `None` until installed.
    pub fn original(&self) -> Option<F> {
        let stub = self.original.load(Ordering::Acquire);
        // SAFETY: a non-null value is a trampoline built for a function of
        // type `F`, and `F` is a function pointer, as `new` asserts.
        (!stub.is_null()).then(|| unsafe { mem::transmute_copy::<*mut c_void, F>(&stub) })
    }

    /// The original, for the hook's own body.
    ///
    /// # Safety
    ///
    /// Called only from the hook this was installed with, which runs only
    /// through the patch, written after the trampoline was stored.
    #[doc(hidden)]
    pub unsafe fn original_unchecked(&self) -> F {
        let stub = self.original.load(Ordering::Acquire);
        debug_assert!(!stub.is_null(), "{}: called before install", self.name);
        // SAFETY: as in `original`, and non-null by the caller's contract.
        unsafe { mem::transmute_copy::<*mut c_void, F>(&stub) }
    }
}

fn address<F: Copy>(function: F) -> *const c_void {
    // SAFETY: `F` is a function pointer, as `Hook::new` asserts.
    unsafe { mem::transmute_copy::<F, *const c_void>(&function) }
}

/// Declare a hook on a function: a module with `install`, `original`, and
/// the hook itself, whose body runs inside the guard.
///
/// ```ignore
/// export_hook! {
///     /// Doubles what `add` returns.
///     pub(crate) unsafe extern "C" fn add(a: i32, b: i32) -> i32
///     |original| {
///         original(a, b) * 2
///     }
/// }
///
/// // SAFETY: `target` is a function of that type.
/// unsafe { add::install(target) }?;
/// ```
///
/// The body sees the arguments by name, and `original`, which calls through
/// the trampoline. If the body panics, the panic is logged and the hook
/// returns what the original returned when the body had called it, or else
/// calls it now: the client sees the call as if nothing hooked it, and a call
/// with effects is never made twice.
///
/// So the body leaves its arguments as it found them until it calls the
/// original. In particular it never takes over an argument's reference,
/// which the original may yet be given: to keep an object past that call it
/// takes a reference of its own (`Ref::from_borrowed`).
#[macro_export]
macro_rules! export_hook {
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

            /// The hooked function's type.
            pub type Fn = unsafe extern $abi fn($($ty),*) $(-> $ret)?;

            static HOOK: $crate::Hook<Fn> =
                $crate::Hook::new(::core::module_path!());

            /// Patch `target` to jump to this hook.
            ///
            /// # Safety
            ///
            /// As [`Hook::install`]($crate::Hook::install).
            #[allow(dead_code)]
            pub unsafe fn install(target: Fn) -> ::core::result::Result<$crate::Patched, $crate::Error> {
                // SAFETY: the caller's contract is this function's.
                unsafe { HOOK.install(target, hook) }
            }

            /// The original, through the trampoline. `None` until installed.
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
                        // SAFETY: this hook runs only through the patch.
                        ::core::option::Option::None => unsafe { (HOOK.original_unchecked())($($arg),*) },
                    },
                    || {
                        #[allow(unused_variables)]
                        let $original = |$($arg: $ty),*| {
                            // SAFETY: this hook runs only through the patch,
                            // and the body answers for the arguments it passes.
                            let value = unsafe { (HOOK.original_unchecked())($($arg),*) };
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
