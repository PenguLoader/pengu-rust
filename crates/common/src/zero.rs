//! What an entry from C returns when it has nothing better.

/// Zero: what a C caller reads from a member it was never given, and what a
/// hook or a callback returns after a panic when it has no original to ask.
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
