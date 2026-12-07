//! CEF's strings: UTF-16 units, a length, and the destructor that frees
//! them.
//!
//! - [`cef_str!`](crate::cef_str) is a literal, encoded at compile time.
//! - [`CefStr`] borrows a string: what a member is given, or what a string
//!   of the kinds below holds.
//! - [`CefString`] owns one this side allocated. [`CefString::into_raw`]
//!   hands it to CEF, which frees it through its destructor.
//! - [`UserFreeString`] owns one CEF allocated and handed over.

use std::alloc::{self, Layout};
use std::fmt;
use std::mem::{self, ManuallyDrop};

use pengu_cef_sys::{cef_string_t, cef_string_userfree_t, char16};

/// A borrowed CEF string. Its comparisons take `&str` and allocate nothing.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct CefStr<'a> {
    units: &'a [u16],
}

impl<'a> CefStr<'a> {
    /// The string at `string`: empty for a null pointer, or a null `str_`.
    ///
    /// # Safety
    ///
    /// `string` is null or points to a `cef_string_t` whose units stay alive
    /// and unchanged for `'a`.
    pub unsafe fn from_raw(string: *const cef_string_t) -> Self {
        // SAFETY: null or live, by the caller's contract.
        let Some(string) = (unsafe { string.as_ref() }) else {
            return Self::default();
        };
        if string.str_.is_null() || string.length == 0 {
            return Self::default();
        }
        // SAFETY: `length` units at `str_`, alive for 'a by the contract.
        let units = unsafe { std::slice::from_raw_parts(string.str_, string.length) };
        Self { units }
    }

    /// A string of `units`.
    pub const fn from_units(units: &'a [u16]) -> Self {
        Self { units }
    }

    /// The string's UTF-16 units.
    pub const fn units(&self) -> &'a [u16] {
        self.units
    }

    pub const fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    pub fn starts_with(&self, prefix: &str) -> bool {
        let len = prefix.encode_utf16().count();
        self.units.get(..len).is_some_and(|head| same(head, prefix))
    }

    pub fn ends_with(&self, suffix: &str) -> bool {
        let len = suffix.encode_utf16().count();
        self.units
            .len()
            .checked_sub(len)
            .and_then(|start| self.units.get(start..))
            .is_some_and(|tail| same(tail, suffix))
    }

    pub fn contains(&self, needle: &str) -> bool {
        let len = needle.encode_utf16().count();
        len == 0 || self.units.windows(len).any(|window| same(window, needle))
    }

    /// The string in UTF-8, with any lone surrogate replaced.
    pub fn to_string_lossy(&self) -> String {
        String::from_utf16_lossy(self.units)
    }

    /// The string as a path, as Windows reads it.
    #[cfg(windows)]
    pub fn to_path(&self) -> std::path::PathBuf {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(self.units).into()
    }
}

/// Whether `units` are `text`'s, unit for unit.
fn same(units: &[u16], text: &str) -> bool {
    units.iter().copied().eq(text.encode_utf16())
}

impl PartialEq<str> for CefStr<'_> {
    fn eq(&self, other: &str) -> bool {
        same(self.units, other)
    }
}

impl PartialEq<&str> for CefStr<'_> {
    fn eq(&self, other: &&str) -> bool {
        same(self.units, other)
    }
}

impl fmt::Display for CefStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_lossy())
    }
}

impl fmt::Debug for CefStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string_lossy(), f)
    }
}

/// A CEF string this side allocated, freed on drop.
///
/// Its destructor is one of this crate's, which frees the units from their
/// pointer alone, as CEF calls it: the allocation starts with a header that
/// holds the number of units. So CEF can own one, and a test without libcef
/// can make one.
pub struct CefString {
    raw: cef_string_t,
}

/// The allocation's header: its number of units, NUL excluded.
const HEADER: usize = mem::size_of::<usize>();

impl CefString {
    /// `text` in UTF-16.
    pub fn new(text: &str) -> Self {
        let len = text.encode_utf16().count();
        Self::filled(len, text.encode_utf16())
    }

    /// A string of `units`.
    pub fn from_units(units: &[u16]) -> Self {
        Self::filled(units.len(), units.iter().copied())
    }

    /// The path as Windows spells it.
    #[cfg(windows)]
    pub fn from_path(path: &std::path::Path) -> Self {
        use std::os::windows::ffi::OsStrExt;
        let len = path.as_os_str().encode_wide().count();
        Self::filled(len, path.as_os_str().encode_wide())
    }

    /// `len` units from `units`, then a NUL that the length leaves out.
    fn filled(len: usize, units: impl Iterator<Item = u16>) -> Self {
        let layout = layout(len);
        // SAFETY: a layout of nonzero size, the header's at least.
        let base = unsafe { alloc::alloc(layout) };
        if base.is_null() {
            alloc::handle_alloc_error(layout);
        }
        // SAFETY: the header and `len + 1` units fit in the layout; HEADER is
        // aligned for both.
        let str_ = unsafe {
            base.cast::<usize>().write(len);
            let str_ = base.add(HEADER).cast::<u16>();
            let mut at = 0;
            for unit in units.take(len) {
                str_.add(at).write(unit);
                at += 1;
            }
            // An iterator that came up short is padded, so every unit the
            // length covers is written.
            while at <= len {
                str_.add(at).write(0);
                at += 1;
            }
            str_
        };
        Self {
            raw: cef_string_t {
                str_,
                length: len,
                dtor: Some(free),
            },
        }
    }

    /// The string, to pass where CEF takes a `const cef_string_t*` and
    /// keeps nothing.
    pub fn as_raw(&self) -> &cef_string_t {
        &self.raw
    }

    pub fn as_str(&self) -> CefStr<'_> {
        // SAFETY: the string this owns, alive as long as the borrow.
        unsafe { CefStr::from_raw(&self.raw) }
    }

    /// Hand the string over to CEF, which frees it through its destructor:
    /// what an out-parameter is filled with, or a field of a structure CEF
    /// takes.
    pub fn into_raw(self) -> cef_string_t {
        ManuallyDrop::new(self).raw
    }

    /// Put the string in `field`, a string of a structure CEF will read and
    /// its owner will clear, and free what the field held. For settings
    /// changed on their way into CEF.
    ///
    /// # Safety
    ///
    /// `field` is a live, writable `cef_string_t` that nothing else uses
    /// meanwhile, and a destructor in it frees that value's units.
    pub unsafe fn store(self, field: *mut cef_string_t) {
        // SAFETY: live and writable, by the caller's contract.
        let old = unsafe { field.replace(self.into_raw()) };
        if let Some(dtor) = old.dtor {
            if !old.str_.is_null() {
                // SAFETY: the old value's own destructor, called once, on
                // the units it owned.
                unsafe { dtor(old.str_) };
            }
        }
    }
}

impl Drop for CefString {
    fn drop(&mut self) {
        if let Some(dtor) = self.raw.dtor {
            // SAFETY: this crate's destructor, given the units it made.
            unsafe { dtor(self.raw.str_) };
        }
    }
}

impl fmt::Debug for CefString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.as_str(), f)
    }
}

/// The layout of a string of `len` units: the header, the units, a NUL.
fn layout(len: usize) -> Layout {
    len.checked_add(1)
        .and_then(|units| units.checked_mul(mem::size_of::<u16>()))
        .and_then(|bytes| bytes.checked_add(HEADER))
        .and_then(|size| Layout::from_size_align(size, mem::align_of::<usize>()).ok())
        .unwrap_or_else(|| panic!("cef: a string of {len} units is too long"))
}

/// The destructor of every `CefString`: CEF calls it with the units alone.
unsafe extern "C" fn free(str_: *mut char16) {
    pengu_common::guard(
        "cef: string destructor",
        || (),
        || {
            if str_.is_null() {
                return;
            }
            // SAFETY: `str_` is a CefString's units, which follow its header
            // in the allocation `filled` made with `layout(len)`.
            unsafe {
                let base = str_.cast::<u8>().sub(HEADER);
                let len = base.cast::<usize>().read();
                alloc::dealloc(base, layout(len));
            }
        },
    );
}

/// A string CEF allocated and handed over (`cef_string_userfree_t`),
/// freed on drop through libcef.
pub struct UserFreeString {
    raw: cef_string_userfree_t,
}

impl UserFreeString {
    /// Take ownership of `raw`. A null one is the empty string.
    ///
    /// # Safety
    ///
    /// `raw` is null, or a userfree string CEF handed over, owned by the
    /// result alone.
    pub unsafe fn from_raw(raw: cef_string_userfree_t) -> Self {
        Self { raw }
    }

    pub fn as_str(&self) -> CefStr<'_> {
        // SAFETY: null, or the string this owns, alive as long as the borrow.
        unsafe { CefStr::from_raw(self.raw) }
    }
}

impl Drop for UserFreeString {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // Only libcef makes these, so it is loaded wherever one exists.
        let free = pengu_cef_sys::libcef()
            .and_then(|libcef| libcef.cef_string_userfree_utf16_free.as_ref().ok());
        if let Some(free) = free {
            // SAFETY: the userfree string this owns, freed once.
            unsafe { free(self.raw) };
        }
    }
}

impl fmt::Debug for UserFreeString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.as_str(), f)
    }
}

/// A literal as a CEF string, made by `cef_str!`.
#[doc(hidden)]
#[repr(transparent)]
pub struct Literal(cef_string_t);

// SAFETY: it points to a constant, which nothing writes, and has no
// destructor.
unsafe impl Sync for Literal {}

impl fmt::Debug for Literal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // SAFETY: a literal, alive for the program.
        fmt::Debug::fmt(&unsafe { CefStr::from_raw(&self.0) }, f)
    }
}

impl Literal {
    /// `units`, which end with the NUL the length leaves out.
    pub const fn new(units: &'static [u16]) -> Self {
        Self(cef_string_t {
            str_: units.as_ptr().cast_mut(),
            length: units.len() - 1,
            dtor: None,
        })
    }

    pub const fn get(&'static self) -> &'static cef_string_t {
        &self.0
    }
}

/// How many UTF-16 units `text` takes.
#[doc(hidden)]
pub const fn utf16_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let (mut at, mut len) = (0, 0);
    while at < bytes.len() {
        let lead = bytes[at];
        let (width, units) = match lead {
            0x00..=0x7F => (1, 1),
            0xC0..=0xDF => (2, 1),
            0xE0..=0xEF => (3, 1),
            _ => (4, 2),
        };
        at += width;
        len += units;
    }
    len
}

/// `text` in UTF-16, followed by NULs up to `N`.
#[doc(hidden)]
#[allow(clippy::cast_possible_truncation)] // each value is masked to fit
pub const fn utf16<const N: usize>(text: &str) -> [u16; N] {
    let bytes = text.as_bytes();
    let mut units = [0u16; N];
    let (mut at, mut out) = (0, 0);
    while at < bytes.len() {
        let lead = bytes[at] as u32;
        let (scalar, width) = match lead {
            0x00..=0x7F => (lead, 1),
            0xC0..=0xDF => (((lead & 0x1F) << 6) | (bytes[at + 1] as u32 & 0x3F), 2),
            0xE0..=0xEF => (
                ((lead & 0x0F) << 12)
                    | ((bytes[at + 1] as u32 & 0x3F) << 6)
                    | (bytes[at + 2] as u32 & 0x3F),
                3,
            ),
            _ => (
                ((lead & 0x07) << 18)
                    | ((bytes[at + 1] as u32 & 0x3F) << 12)
                    | ((bytes[at + 2] as u32 & 0x3F) << 6)
                    | (bytes[at + 3] as u32 & 0x3F),
                4,
            ),
        };
        if scalar >= 0x1_0000 {
            let offset = scalar - 0x1_0000;
            units[out] = (0xD800 | (offset >> 10)) as u16;
            units[out + 1] = (0xDC00 | (offset & 0x3FF)) as u16;
            out += 2;
        } else {
            units[out] = scalar as u16;
            out += 1;
        }
        at += width;
    }
    units
}

/// A string literal as a `&'static cef_string_t`, encoded in UTF-16 at
/// compile time, with no destructor: what the C++ core wrote `u"..."_s`.
///
/// ```ignore
/// call!(command_line.has_switch(cef_str!("disable-gpu")))
/// ```
#[macro_export]
macro_rules! cef_str {
    ($text:literal) => {{
        const UNITS: &[u16] =
            &$crate::__private::utf16::<{ $crate::__private::utf16_len($text) + 1 }>($text);
        static STRING: $crate::__private::Literal = $crate::__private::Literal::new(UNITS);
        STRING.get()
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_literal_is_its_text_in_utf16_with_a_nul_past_its_length() {
        let literal = crate::cef_str!("riotclient-app-port");
        assert_eq!(literal.length, 19);
        assert!(literal.dtor.is_none());
        // SAFETY: a literal, alive for the program.
        let string = unsafe { CefStr::from_raw(literal) };
        assert_eq!(string.units(), units("riotclient-app-port"));
        // SAFETY: the literal's NUL, one past its length.
        assert_eq!(unsafe { *literal.str_.add(literal.length) }, 0);
    }

    #[test]
    fn a_literal_encodes_every_width_of_utf8() {
        let text = "Pengu: é, ✓, 🐧";
        // SAFETY: a literal, alive for the program.
        let string = unsafe { CefStr::from_raw(crate::cef_str!("Pengu: é, ✓, 🐧")) };
        assert_eq!(string.units(), units(text));
        assert_eq!(string, text);
        assert_eq!(utf16_len(text), text.encode_utf16().count());
    }

    #[test]
    fn comparisons_take_utf8_and_compare_units() {
        let owned = units("https://riot:1234/index.html");
        let url = CefStr::from_units(&owned);
        assert!(url == "https://riot:1234/index.html");
        assert!(url != "https://riot:1234/index.htm");
        assert!(url.starts_with("https://riot:"));
        assert!(url.ends_with("/index.html"));
        assert!(url.contains(":1234/"));
        assert!(!url.starts_with("https://riot:1234/index.html/"));
        assert!(!url.ends_with("x/index.html/"));
        assert!(!url.contains("plugins"));

        let accented = units("été 🐧");
        let accented = CefStr::from_units(&accented);
        assert!(
            accented.starts_with("été") && accented.ends_with("🐧") && accented.contains("é 🐧")
        );
        assert!(!accented.contains("ete"));
    }

    #[test]
    fn the_empty_string_matches_only_empty_needles() {
        // SAFETY: null is the empty string.
        let empty = unsafe { CefStr::from_raw(ptr::null()) };
        assert!(empty.is_empty());
        assert_eq!(empty, "");
        assert!(empty.starts_with("") && empty.ends_with("") && empty.contains(""));
        assert!(!empty.starts_with("a") && !empty.ends_with("a") && !empty.contains("a"));

        let no_units = cef_string_t {
            str_: ptr::null_mut(),
            length: 3,
            dtor: None,
        };
        // SAFETY: a null `str_` is the empty string, whatever the length.
        assert!(unsafe { CefStr::from_raw(&no_units) }.is_empty());
    }

    #[test]
    fn an_owned_string_reads_back_and_is_freed_by_its_destructor() {
        let string = CefString::new("plugins/@author/name/index.js");
        assert_eq!(string.as_str(), "plugins/@author/name/index.js");
        assert_eq!(string.as_raw().length, 29);
        // SAFETY: one past the length, inside the allocation.
        assert_eq!(unsafe { *string.as_raw().str_.add(29) }, 0);

        // Handed over, it is CEF's to free, as CEF does: through its dtor.
        let raw = string.into_raw();
        let dtor = raw.dtor.unwrap();
        // SAFETY: the string's own destructor, called once.
        unsafe { dtor(raw.str_) };
    }

    #[test]
    fn a_stored_string_frees_what_the_field_held() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static FREED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn counted(_units: *mut char16) {
            FREED.fetch_add(1, Ordering::SeqCst);
        }

        let mut units = [0x61u16, 0x62];
        let mut field = cef_string_t {
            str_: units.as_mut_ptr(),
            length: 2,
            dtor: Some(counted),
        };
        // SAFETY: a live local field whose destructor only counts.
        unsafe { CefString::new("cache").store(&mut field) };
        assert_eq!(FREED.load(Ordering::SeqCst), 1);
        // SAFETY: the field now holds the stored string.
        assert_eq!(unsafe { CefStr::from_raw(&field) }, "cache");

        // As the structure's owner clears it, through its destructor.
        // SAFETY: the stored string's own destructor, called once.
        unsafe { field.dtor.unwrap()(field.str_) };
    }

    #[test]
    fn an_owned_string_may_be_empty() {
        let string = CefString::new("");
        assert!(string.as_str().is_empty());
        assert!(!string.as_raw().str_.is_null());
    }

    #[test]
    fn an_owned_string_takes_units_as_they_are() {
        let lone_surrogate = [0x0041, 0xD800, 0x0042];
        let string = CefString::from_units(&lone_surrogate);
        assert_eq!(string.as_str().units(), lone_surrogate);
        assert_eq!(string.as_str().to_string_lossy(), "A\u{FFFD}B");
    }

    #[cfg(windows)]
    #[test]
    fn a_path_round_trips_through_an_owned_string() {
        let path = std::path::Path::new(r"C:\Users\Name\AppData\Local\.pengu\plugins");
        let string = CefString::from_path(path);
        assert_eq!(string.as_str().to_path(), path);
    }

    #[test]
    fn a_null_userfree_string_is_empty_and_frees_nothing() {
        // SAFETY: null owns nothing.
        let string = unsafe { UserFreeString::from_raw(ptr::null_mut()) };
        assert!(string.as_str().is_empty());
    }
}
