//! A function made to return at once, for when nothing needs what it does:
//! no stub, since the original is never called.

use crate::Error;
use crate::memory;

/// `xor eax, eax; ret`. The function returns to its own caller, as CET's
/// shadow stack expects of every return.
const RETURN_ZERO: [u8; 3] = [0x31, 0xC0, 0xC3];

/// Make the function at `target` return zero at once.
///
/// # Safety
///
/// `target` is a function's entry, which no thread runs while it is
/// written, and whose callers read a result of 32 bits or none.
pub unsafe fn return_zero(target: *mut u8) -> Result<(), Error> {
    // SAFETY: only read here, and the caller keeps the function loaded.
    let code = unsafe { memory::read_code(target) }?;
    if code.len() < RETURN_ZERO.len() {
        return Err(Error::TooShort { len: code.len() });
    }
    // SAFETY: by the caller's contract, and at least that many bytes of code.
    unsafe { memory::write_code(target, &RETURN_ZERO) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `mov eax, 7; ret`, in a page of its own.
    fn seven() -> *mut u8 {
        let page = memory::allocate_near(seven as *const () as usize).unwrap();
        // SAFETY: a page from `allocate_near` that nothing runs yet.
        unsafe { memory::write_stub(page, &[0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3]) }.unwrap();
        page
    }

    fn call(function: *mut u8) -> u32 {
        // SAFETY: a function of this type, written above.
        let function = unsafe { std::mem::transmute::<*mut u8, extern "C" fn() -> u32>(function) };
        function()
    }

    #[test]
    fn a_patched_function_returns_zero() {
        let function = seven();
        assert_eq!(call(function), 7);
        // SAFETY: the function above, which nothing else runs.
        unsafe { return_zero(function) }.unwrap();
        assert_eq!(call(function), 0);
        memory::release(function);
    }

    #[test]
    fn memory_that_is_not_code_is_refused() {
        let data = Box::new([0u8; 16]);
        let target = Box::into_raw(data).cast::<u8>();
        // SAFETY: readable memory that is not code, which the call refuses.
        let result = unsafe { return_zero(target) };
        // SAFETY: the box from above.
        drop(unsafe { Box::from_raw(target.cast::<[u8; 16]>()) });
        assert_eq!(result, Err(Error::Unreadable));
    }
}
