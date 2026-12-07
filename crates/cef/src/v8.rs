//! V8 values made through libcef: what the core puts on a page's `window`.
//!
//! Each is made and used on the renderer thread whose context is entered,
//! as V8 requires. Without libcef, as in a test, each gives `None`.

use std::ffi::c_int;
use std::ptr;

use pengu_cef_sys::{
    _cef_v8context_t, _cef_v8exception_t, _cef_v8handler_t, _cef_v8value_t,
    cef_v8_propertyattribute_t,
};

use crate::{CefString, Ref, UserFreeString, call};

/// A V8 value.
pub type Value = Ref<_cef_v8value_t>;

/// A V8 context: a page's global scope, in which its values live.
pub type Context = Ref<_cef_v8context_t>;

/// The context V8 is running on this thread, if any.
pub fn current_context() -> Option<Context> {
    let current = pengu_cef_sys::libcef()?
        .cef_v8context_get_current_context
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function; the context comes back owned, or null.
    unsafe { Ref::from_raw(current()) }
}

/// Run `body` with `context` entered, as V8 asks of a context kept past the
/// call that gave it. Leaving the outermost entry runs the page's pending
/// promise reactions. `None` where the context is gone, as a page's is once
/// it navigates, or is not entered.
pub fn within<T>(context: &Context, body: impl FnOnce() -> T) -> Option<T> {
    /// Leaves the context, even when `body` unwinds.
    struct Entered<'a>(&'a Context);

    impl Drop for Entered<'_> {
        fn drop(&mut self) {
            // SAFETY: the context entered below, left once.
            unsafe { call!((self.0).exit()) };
        }
    }

    // SAFETY: a live context.
    let entered = unsafe { call!(context.is_valid()) != 0 && call!(context.enter()) != 0 };
    if !entered {
        return None;
    }
    let _entered = Entered(context);
    Some(body())
}

/// A string.
pub fn string(value: &CefString) -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_string
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function, given a string it copies; the value comes
    // back owned.
    unsafe { Ref::from_raw(create(value.as_raw())) }
}

/// A boolean.
pub fn boolean(value: bool) -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_bool
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function; the value comes back owned.
    unsafe { Ref::from_raw(create(c_int::from(value))) }
}

/// What a script threw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thrown {
    pub message: String,
    pub line: c_int,
}

/// Run `code` in `context` now, before this call returns, and give back what
/// it evaluates to or what it threw. `url` names the script, as DevTools
/// lists it. On the context's thread.
pub fn eval(
    context: &Context,
    code: &CefString,
    url: Option<&CefString>,
    line: c_int,
) -> Result<Option<Value>, Thrown> {
    let mut value = ptr::null_mut();
    let mut exception: *mut _cef_v8exception_t = ptr::null_mut();
    let url = url.map_or(ptr::null(), |url| ptr::from_ref(url.as_raw()));
    // SAFETY: a live context, given strings it copies and two places it
    // stores an owned reference in, or leaves null.
    let ran = unsafe {
        call!(context.eval(code.as_raw(), url, line, &raw mut value, &raw mut exception))
    } != 0;
    // SAFETY: what eval stored, each owned or null.
    let (value, exception) = unsafe { (Ref::from_raw(value), Ref::from_raw(exception)) };
    match exception {
        None if ran => Ok(value),
        None => Err(Thrown {
            message: "the context did not run it".to_owned(),
            line,
        }),
        // SAFETY: a live exception; its message comes back owned.
        Some(exception) => Err(unsafe {
            Thrown {
                message: UserFreeString::from_raw(call!(exception.get_message()))
                    .as_str()
                    .to_string_lossy(),
                line: call!(exception.get_line_number()),
            }
        }),
    }
}

/// `undefined`.
pub fn undefined() -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_undefined
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function; the value comes back owned.
    unsafe { Ref::from_raw(create()) }
}

/// A number.
pub fn number(value: f64) -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_double
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function; the value comes back owned.
    unsafe { Ref::from_raw(create(value)) }
}

/// A pending promise, for the context entered.
pub fn promise() -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_promise
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function; the promise comes back owned.
    unsafe { Ref::from_raw(create()) }
}

/// Resolve `promise` with `value`, `undefined` for `None`. Whether it was,
/// a promise being settled once. In its context, entered.
pub fn resolve(promise: &Value, value: Option<Value>) -> bool {
    let value = value.map_or(ptr::null_mut(), Ref::into_raw);
    // SAFETY: a live promise, given a value whose reference it takes, or
    // null, which CEF takes for `undefined`.
    unsafe { call!(promise.resolve_promise(value)) != 0 }
}

/// Reject `promise` with an `Error` whose message is `message`. Whether it
/// was. In its context, entered.
pub fn reject(promise: &Value, message: &str) -> bool {
    let message = CefString::new(message);
    // SAFETY: a live promise, given a message it copies.
    unsafe { call!(promise.reject_promise(message.as_raw())) != 0 }
}

/// An empty object.
pub fn object() -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_object
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function, given no accessor and no interceptor; the
    // object comes back owned.
    unsafe { Ref::from_raw(create(ptr::null_mut(), ptr::null_mut())) }
}

/// An array of `values`, in order.
pub fn array(values: Vec<Value>) -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_array
        .as_ref()
        .ok()?;
    let length = c_int::try_from(values.len()).ok()?;
    // SAFETY: libcef's function; the array comes back owned.
    let array = unsafe { Ref::from_raw(create(length)) }?;
    for (index, value) in (0..length).zip(values) {
        // SAFETY: a live array, given an index inside it and a value whose
        // reference it takes.
        unsafe { call!(array.set_value_byindex(index, value.into_raw())) };
    }
    Some(array)
}

/// A function named `name`, whose calls go to `handler`'s `execute`.
pub fn function(name: &CefString, handler: Ref<_cef_v8handler_t>) -> Option<Value> {
    let create = pengu_cef_sys::libcef()?
        .cef_v8value_create_function
        .as_ref()
        .ok()?;
    // SAFETY: libcef's function, given a name it copies and the handler's
    // reference, which the function keeps; the function comes back owned.
    unsafe { Ref::from_raw(create(name.as_raw(), handler.into_raw())) }
}

/// Set `object`'s property `key` to `value`, whose reference V8 takes.
/// Whether V8 took it.
pub fn set(object: &Value, key: &str, value: Value, attribute: cef_v8_propertyattribute_t) -> bool {
    let key = CefString::new(key);
    // SAFETY: a live object, given a key it copies and a value whose
    // reference it takes.
    unsafe { call!(object.set_value_bykey(key.as_raw(), value.into_raw(), attribute)) != 0 }
}

/// `value`'s string, `None` for a value that is not one.
pub fn as_string(value: &Value) -> Option<String> {
    // SAFETY: a live value; its string comes back owned.
    unsafe {
        if call!(value.is_string()) == 0 {
            return None;
        }
        let string = crate::UserFreeString::from_raw(call!(value.get_string_value()));
        Some(string.as_str().to_string_lossy())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test process has no libcef: nothing is made, and nothing panics.
    #[test]
    fn without_libcef_nothing_is_made() {
        assert!(string(&CefString::new("x")).is_none());
        assert!(boolean(true).is_none());
        assert!(number(1.0).is_none());
        assert!(object().is_none());
        assert!(array(Vec::new()).is_none());
        assert!(promise().is_none());
        assert!(current_context().is_none());
    }
}
