//! Owning references to CEF's objects, and calls through their members.
//!
//! CEF's rule: a function's return value is a reference the caller owns, a
//! callback's arguments are references the callee owns, and `self` is
//! borrowed. [`Ref`] owns one reference: dropping it releases, cloning adds
//! one, and [`Ref::into_raw`] hands it over.

use std::fmt;
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::ptr::NonNull;

use pengu_cef_sys::cef_base_ref_counted_t;

/// A CEF structure that is reference counted: its first field is `base`,
/// a `cef_base_ref_counted_t` or a structure that starts with one.
///
/// # Safety
///
/// The implementor is `#[repr(C)]` and starts with a
/// `cef_base_ref_counted_t`, through its first field `base`.
pub unsafe trait RefCounted {}

/// Every reference-counted structure the bindings declare. Each is checked
/// at compile time to hold `base` first, so bindings that move it fail the
/// build.
macro_rules! ref_counted {
    ($($ty:ident,)*) => {
        $(
            // SAFETY: `base` is the first field, as the assertions hold.
            unsafe impl RefCounted for pengu_cef_sys::$ty {}
            const _: () = assert!(core::mem::offset_of!(pengu_cef_sys::$ty, base) == 0);
            const _: for<'a> fn(&'a pengu_cef_sys::$ty) -> &'a cef_base_ref_counted_t =
                |object| &object.base;
        )*
    };
}

ref_counted! {
    _cef_accessibility_handler_t,
    _cef_app_t,
    _cef_audio_handler_t,
    _cef_auth_callback_t,
    _cef_before_download_callback_t,
    _cef_binary_value_t,
    _cef_browser_host_t,
    _cef_browser_process_handler_t,
    _cef_browser_t,
    _cef_callback_t,
    _cef_client_t,
    _cef_command_handler_t,
    _cef_command_line_t,
    _cef_completion_callback_t,
    _cef_context_menu_handler_t,
    _cef_context_menu_params_t,
    _cef_cookie_access_filter_t,
    _cef_cookie_manager_t,
    _cef_cookie_visitor_t,
    _cef_delete_cookies_callback_t,
    _cef_dev_tools_message_observer_t,
    _cef_dialog_handler_t,
    _cef_dictionary_value_t,
    _cef_display_handler_t,
    _cef_domdocument_t,
    _cef_domnode_t,
    _cef_domvisitor_t,
    _cef_download_handler_t,
    _cef_download_image_callback_t,
    _cef_download_item_callback_t,
    _cef_download_item_t,
    _cef_drag_data_t,
    _cef_drag_handler_t,
    _cef_end_tracing_callback_t,
    _cef_extension_handler_t,
    _cef_extension_t,
    _cef_file_dialog_callback_t,
    _cef_find_handler_t,
    _cef_focus_handler_t,
    _cef_frame_handler_t,
    _cef_frame_t,
    _cef_get_extension_resource_callback_t,
    _cef_image_t,
    _cef_jsdialog_callback_t,
    _cef_jsdialog_handler_t,
    _cef_keyboard_handler_t,
    _cef_life_span_handler_t,
    _cef_list_value_t,
    _cef_load_handler_t,
    _cef_media_access_callback_t,
    _cef_media_observer_t,
    _cef_media_route_create_callback_t,
    _cef_media_route_t,
    _cef_media_router_t,
    _cef_media_sink_device_info_callback_t,
    _cef_media_sink_t,
    _cef_media_source_t,
    _cef_menu_model_delegate_t,
    _cef_menu_model_t,
    _cef_navigation_entry_t,
    _cef_navigation_entry_visitor_t,
    _cef_pdf_print_callback_t,
    _cef_permission_handler_t,
    _cef_permission_prompt_callback_t,
    _cef_post_data_element_t,
    _cef_post_data_t,
    _cef_preference_manager_t,
    _cef_print_dialog_callback_t,
    _cef_print_handler_t,
    _cef_print_job_callback_t,
    _cef_print_settings_t,
    _cef_process_message_t,
    _cef_read_handler_t,
    _cef_registration_t,
    _cef_render_handler_t,
    _cef_render_process_handler_t,
    _cef_request_context_handler_t,
    _cef_request_handler_t,
    _cef_request_t,
    _cef_resolve_callback_t,
    _cef_resource_bundle_handler_t,
    _cef_resource_bundle_t,
    _cef_resource_handler_t,
    _cef_resource_read_callback_t,
    _cef_resource_request_handler_t,
    _cef_resource_skip_callback_t,
    _cef_response_filter_t,
    _cef_response_t,
    _cef_run_context_menu_callback_t,
    _cef_run_file_dialog_callback_t,
    _cef_run_quick_menu_callback_t,
    _cef_scheme_handler_factory_t,
    _cef_select_client_certificate_callback_t,
    _cef_server_handler_t,
    _cef_server_t,
    _cef_set_cookie_callback_t,
    _cef_shared_memory_region_t,
    _cef_shared_process_message_builder_t,
    _cef_sslinfo_t,
    _cef_sslstatus_t,
    _cef_stream_reader_t,
    _cef_stream_writer_t,
    _cef_string_visitor_t,
    _cef_task_runner_t,
    _cef_task_t,
    _cef_thread_t,
    _cef_urlrequest_client_t,
    _cef_urlrequest_t,
    _cef_v8accessor_t,
    _cef_v8array_buffer_release_callback_t,
    _cef_v8context_t,
    _cef_v8exception_t,
    _cef_v8handler_t,
    _cef_v8interceptor_t,
    _cef_v8stack_frame_t,
    _cef_v8stack_trace_t,
    _cef_v8value_t,
    _cef_value_t,
    _cef_waitable_event_t,
    _cef_write_handler_t,
    _cef_x509cert_principal_t,
    _cef_x509certificate_t,
    _cef_xml_reader_t,
    _cef_zip_reader_t,
}

// The one structure whose `base` is another reference-counted structure, a
// preference manager, which holds the count first in turn.
// SAFETY: the count is at offset 0, as the assertions hold.
unsafe impl RefCounted for pengu_cef_sys::_cef_request_context_t {}
const _: () = assert!(core::mem::offset_of!(pengu_cef_sys::_cef_request_context_t, base) == 0);
const _: () = assert!(core::mem::offset_of!(pengu_cef_sys::_cef_preference_manager_t, base) == 0);
const _: for<'a> fn(&'a pengu_cef_sys::_cef_request_context_t) -> &'a cef_base_ref_counted_t =
    |object| &object.base.base;

/// One reference to a CEF object, released on drop. Not `Send`: CEF's
/// objects may be bound to the thread they came from, as V8's are.
pub struct Ref<T: RefCounted> {
    object: NonNull<T>,
}

impl<T: RefCounted> Ref<T> {
    /// Own the reference `object` carries: a value a CEF function returned,
    /// or an argument CEF passed to a callback. `None` for null.
    ///
    /// # Safety
    ///
    /// `object` is null, or a live object of type `T` whose reference the
    /// result now owns.
    pub unsafe fn from_raw(object: *mut T) -> Option<Self> {
        NonNull::new(object).map(|object| Self { object })
    }

    /// A new reference to `object`, leaving the caller's own: for `self`,
    /// which a member only borrows. `None` for null.
    ///
    /// # Safety
    ///
    /// `object` is null, or a live object of type `T`.
    pub unsafe fn from_borrowed(object: *mut T) -> Option<Self> {
        // SAFETY: live, by the caller's contract. The clone's reference is
        // the new one; the borrowed one is left with the caller.
        let borrowed = ManuallyDrop::new(unsafe { Self::from_raw(object) }?);
        Some(Self::clone(&borrowed))
    }

    /// The object, to pass as `self` or as an argument CEF only borrows.
    pub fn as_ptr(&self) -> *mut T {
        self.object.as_ptr()
    }

    /// Hand the reference over: as an argument CEF takes, or a value a
    /// callback returns.
    pub fn into_raw(self) -> *mut T {
        ManuallyDrop::new(self).object.as_ptr()
    }

    fn base(&self) -> *mut cef_base_ref_counted_t {
        self.object.as_ptr().cast()
    }
}

impl<T: RefCounted> Clone for Ref<T> {
    fn clone(&self) -> Self {
        let base = self.base();
        // SAFETY: a live object, `base` first; the reference added is the
        // clone's.
        unsafe {
            if let Some(add_ref) = (*base).add_ref {
                add_ref(base);
            }
        }
        Self {
            object: self.object,
        }
    }
}

impl<T: RefCounted> Drop for Ref<T> {
    fn drop(&mut self) {
        let base = self.base();
        // SAFETY: a live object, `base` first, whose reference this held.
        unsafe {
            if let Some(release) = (*base).release {
                release(base);
            }
        }
    }
}

impl<T: RefCounted> Deref for Ref<T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: live while this reference is held.
        unsafe { self.object.as_ref() }
    }
}

impl<T: RefCounted> fmt::Debug for Ref<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ref({:p})", self.object)
    }
}

/// What [`call!`](crate::call) passes as a member's `self`.
pub trait AsSelf {
    type Target;
    fn as_self(&self) -> *mut Self::Target;
}

impl<T: RefCounted> AsSelf for Ref<T> {
    type Target = T;
    fn as_self(&self) -> *mut T {
        self.as_ptr()
    }
}

impl<A: AsSelf + ?Sized> AsSelf for &A {
    type Target = A::Target;
    fn as_self(&self) -> *mut A::Target {
        (**self).as_self()
    }
}

impl<T> AsSelf for *mut T {
    type Target = T;
    fn as_self(&self) -> *mut T {
        *self
    }
}

impl<T> AsSelf for *const T {
    type Target = T;
    fn as_self(&self) -> *mut T {
        self.cast_mut()
    }
}

/// Call a member of a CEF object, passing the object as its `self`:
/// `call!(frame.get_url())`, or `call!((self.frame).get_url())` for an
/// expression. The C++ core wrote `frame->get_url(frame)`.
///
/// Only in an `unsafe` block: the object is live, and the arguments are
/// what the member's C contract asks. A member the object lacks panics with
/// its name, which the guard at the entry stops.
#[macro_export]
macro_rules! call {
    ($object:ident . $member:ident ( $($argument:expr),* $(,)? )) => {
        $crate::call!(($object).$member($($argument),*))
    };
    (( $object:expr ) . $member:ident ( $($argument:expr),* $(,)? )) => {{
        let this = $crate::AsSelf::as_self(&$object);
        match (*this).$member {
            ::core::option::Option::Some(member) => member(this, $($argument),*),
            ::core::option::Option::None => $crate::__private::missing(::core::stringify!($member)),
        }
    }};
}

/// What `call!` does for a member the object lacks.
#[doc(hidden)]
#[track_caller]
pub fn missing(member: &str) -> ! {
    panic!("cef: the object has no {member}")
}

#[cfg(test)]
mod tests {
    use std::ffi::c_int;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A CEF-shaped object whose base only counts what is asked of it.
    #[repr(C)]
    struct Counted {
        base: cef_base_ref_counted_t,
        adds: AtomicUsize,
        releases: AtomicUsize,
    }

    // SAFETY: `#[repr(C)]` with `base` first.
    unsafe impl RefCounted for Counted {}

    unsafe extern "C" fn count_add(base: *mut cef_base_ref_counted_t) {
        // SAFETY: the base of a live Counted.
        unsafe {
            (*base.cast::<Counted>())
                .adds
                .fetch_add(1, Ordering::SeqCst)
        };
    }

    unsafe extern "C" fn count_release(base: *mut cef_base_ref_counted_t) -> c_int {
        // SAFETY: the base of a live Counted.
        unsafe {
            (*base.cast::<Counted>())
                .releases
                .fetch_add(1, Ordering::SeqCst)
        };
        0
    }

    #[test]
    fn add_ref_and_release_balance_across_clone_drop_and_into_raw() {
        let raw = Box::into_raw(Box::new(Counted {
            base: cef_base_ref_counted_t {
                size: std::mem::size_of::<Counted>(),
                add_ref: Some(count_add),
                release: Some(count_release),
                ..Default::default()
            },
            adds: AtomicUsize::new(0),
            releases: AtomicUsize::new(0),
        }));

        // As a CEF function returns it: with the one reference it started with.
        // SAFETY: a live object whose reference the Ref now owns.
        let first = unsafe { Ref::from_raw(raw) }.unwrap();
        let second = first.clone();
        let third = second.clone();
        drop(second);

        // Handed to CEF, then handed back as a callback's argument.
        let handed = third.into_raw();
        assert_eq!(handed, raw);
        // SAFETY: the reference CEF held, now owned again.
        let back = unsafe { Ref::from_raw(handed) }.unwrap();
        drop(back);
        drop(first);

        // A member's `self` is borrowed: a Ref of it adds its own.
        // SAFETY: a live object (the mock frees nothing).
        let borrowed = unsafe { Ref::from_borrowed(raw) }.unwrap();
        drop(borrowed);

        // SAFETY: the mock, read, then freed after the last Ref.
        let counted = unsafe { Box::from_raw(raw) };
        let adds = counted.adds.load(Ordering::SeqCst);
        let releases = counted.releases.load(Ordering::SeqCst);
        assert_eq!((adds, releases), (3, 4));
        // The reference it started with, plus each added, was released once.
        assert_eq!(1 + adds, releases);
    }

    #[test]
    fn null_is_no_reference() {
        // SAFETY: null owns nothing.
        assert!(unsafe { Ref::<Counted>::from_raw(std::ptr::null_mut()) }.is_none());
        // SAFETY: as above.
        assert!(unsafe { Ref::<Counted>::from_borrowed(std::ptr::null_mut()) }.is_none());
    }
}
