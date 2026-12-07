//! V8 values made through libcef: what the core puts on a page's `window`.
//!
//! Each is made and used on the renderer thread whose context is entered,
//! as V8 requires. Without libcef, as in a test, each gives `None`.

use std::ffi::c_int;
use std::ptr;

use pengu_cef_sys::{_cef_v8handler_t, _cef_v8value_t, cef_v8_propertyattribute_t};

use crate::{CefString, Ref, call};

/// A V8 value.
pub type Value = Ref<_cef_v8value_t>;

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
        assert!(object().is_none());
        assert!(array(Vec::new()).is_none());
    }
}
