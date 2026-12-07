//! The engine run on functions with known prologues, assembled by hand into
//! pages of their own.

use std::ffi::c_void;
use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};

use crate::relocate::{INT3, has_return};
use crate::{Error, Patched};

type Binary = unsafe extern "system" fn(i64, i64) -> i64;

/// `push rbx; sub rsp, 20h; mov rax, rcx; add rax, rax; add rax, rdx;
/// add rsp, 20h; pop rbx; ret`: 2a + b, with a prologue the patch cuts.
const TWICE_PLUS: &[u8] = &[
    0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xC8, 0x48, 0x01, 0xC0, 0x48, 0x01, 0xD0, 0x48, 0x83,
    0xC4, 0x20, 0x5B, 0xC3,
];

/// The constant `RIP_RELATIVE` reads, at offset 40h.
const K: i64 = 0x1234_5678_9ABC;

/// `mov rax, [rip+39h]; add rax, rcx; add rax, rdx; ret`: K + a + b.
const RIP_RELATIVE: &[u8] = &[
    0x48, 0x8B, 0x05, 0x39, 0x00, 0x00, 0x00, 0x48, 0x01, 0xC8, 0x48, 0x01, 0xD0, 0xC3,
];

/// `test rcx, rcx; je short 16; mov rax, rcx; add rax, rdx; add rax, 0;
/// ret; 16: mov eax, 100; ret`: 100 when a is 0, else a + b.
const SHORT_BRANCH: &[u8] = &[
    0x48, 0x85, 0xC9, 0x74, 0x0B, 0x48, 0x89, 0xC8, 0x48, 0x01, 0xD0, 0x48, 0x83, 0xC0, 0x00, 0xC3,
    0xB8, 0x64, 0x00, 0x00, 0x00, 0xC3,
];

/// `jmp [rip+3Ah]`, then `int3` to 16 bytes: an import thunk, through the
/// pointer at offset 40h.
const THUNK: &[u8] = &[0xFF, 0x25, 0x3A, 0x00, 0x00, 0x00];

/// `push rbx; sub rsp, 20h; xor eax, eax; test rcx, rcx; je short 20;
/// dec rcx; call rdx; inc rax; 20: add rsp, 20h; pop rbx; ret`:
/// f(n, callback) is 0 when n is 0, else callback(n - 1, callback) + 1.
const RECURSIVE: &[u8] = &[
    0x53, 0x48, 0x83, 0xEC, 0x20, 0x31, 0xC0, 0x48, 0x85, 0xC9, 0x74, 0x08, 0x48, 0xFF, 0xC9, 0xFF,
    0xD2, 0x48, 0xFF, 0xC0, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3,
];

/// A page of code at an address the system picks. Never freed: a stub may
/// still point into it.
struct Code(*mut u8);

impl Code {
    /// `code` at offset 0, `int3` after it, and `data` at offset 40h.
    fn new(code: &[u8], data: u64) -> Self {
        // SAFETY: a fresh page of our own, written before it is executable.
        unsafe {
            let page: *mut u8 = VirtualAlloc(
                ptr::null(),
                0x1000,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
            .cast();
            assert!(!page.is_null());
            ptr::write_bytes(page, INT3, 0x1000);
            ptr::copy_nonoverlapping(code.as_ptr(), page, code.len());
            ptr::write_unaligned(page.add(0x40).cast::<u64>(), data);
            let mut old = 0;
            assert_ne!(
                VirtualProtect(page.cast(), 0x1000, PAGE_EXECUTE_READ, &mut old),
                0
            );
            Code(page)
        }
    }

    fn function<F: Copy>(&self) -> F {
        // SAFETY: callers name the type the code was written for.
        unsafe { mem::transmute_copy::<*mut u8, F>(&self.0) }
    }

    fn bytes(&self, len: usize) -> Vec<u8> {
        // SAFETY: inside the page.
        unsafe { std::slice::from_raw_parts(self.0, len) }.to_vec()
    }
}

/// The patch is `movabs rax; jmp rax` then `int3`, and neither it nor the
/// stub holds a `ret`.
fn assert_jumps_only(patched: Patched) {
    // SAFETY: both ranges were written by the install.
    let (patch, stub) = unsafe {
        (
            std::slice::from_raw_parts(patched.target as *const u8, patched.covered),
            std::slice::from_raw_parts(patched.stub as *const u8, patched.stub_len),
        )
    };
    assert_eq!(&patch[..2], &[0x48, 0xB8]);
    assert_eq!(&patch[10..12], &[0xFF, 0xE0]);
    assert!(patch[12..].iter().all(|&byte| byte == INT3));
    assert!(!has_return(patch, patched.target as u64));
    assert!(!has_return(stub, patched.stub as u64));
    assert!(patched.stub.abs_diff(patched.target) < 0x8000_0000);
}

crate::export_hook! {
    unsafe extern "system" fn plus_thousand(a: i64, b: i64) -> i64
    |original| {
        original(a, b) + 1000
    }
}

#[test]
fn the_hook_runs_and_calls_the_original() {
    let code = Code::new(TWICE_PLUS, 0);
    let f: Binary = code.function();
    // SAFETY: calls through code written for `Binary`.
    unsafe {
        assert_eq!(f(3, 4), 10);
        let patched = plus_thousand::install(f).unwrap();
        assert_eq!(patched.covered, 14);
        assert_jumps_only(patched);

        assert_eq!(f(3, 4), 1010);
        assert_eq!(plus_thousand::original().unwrap()(3, 4), 10);
    }
}

crate::export_hook! {
    unsafe extern "system" fn plus_one(a: i64, b: i64) -> i64
    |original| {
        original(a, b) + 1
    }
}

#[test]
fn a_rip_relative_load_reads_the_same_constant_from_the_stub() {
    let code = Code::new(RIP_RELATIVE, K as u64);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe {
        assert_eq!(f(1, 2), K + 3);
        assert_jumps_only(plus_one::install(f).unwrap());
        assert_eq!(f(1, 2), K + 4);
    }
}

crate::export_hook! {
    unsafe extern "system" fn negated(a: i64, b: i64) -> i64
    |original| {
        -original(a, b)
    }
}

#[test]
fn a_short_branch_in_the_prologue_still_reaches_its_target() {
    let code = Code::new(SHORT_BRANCH, 0);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe {
        assert_jumps_only(negated::install(f).unwrap());
        assert_eq!(f(0, 5), -100);
        assert_eq!(f(3, 4), -7);
    }
}

static SUBTRACTIONS: AtomicUsize = AtomicUsize::new(0);

extern "system" fn subtract(a: i64, b: i64) -> i64 {
    SUBTRACTIONS.fetch_add(1, Ordering::SeqCst);
    a - b
}

crate::export_hook! {
    unsafe extern "system" fn times_ten(a: i64, b: i64) -> i64
    |original| {
        original(a, b) * 10
    }
}

#[test]
fn an_import_thunk_is_hooked_through_its_padding() {
    let code = Code::new(THUNK, subtract as *const () as u64);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe {
        let patched = times_ten::install(f).unwrap();
        assert_eq!(patched.covered, 12);
        assert_jumps_only(patched);

        let before = SUBTRACTIONS.load(Ordering::SeqCst);
        assert_eq!(f(9, 4), 50);
        assert_eq!(SUBTRACTIONS.load(Ordering::SeqCst), before + 1);
    }
}

type Recursive = unsafe extern "system" fn(i64, *const c_void) -> i64;

static NESTED: AtomicUsize = AtomicUsize::new(0);

crate::export_hook! {
    unsafe extern "system" fn counted(n: i64, callback: *const c_void) -> i64
    |original| {
        NESTED.fetch_add(1, Ordering::SeqCst);
        original(n, callback)
    }
}

#[test]
fn calls_made_while_the_original_runs_reach_the_hook() {
    let code = Code::new(RECURSIVE, 0);
    let f: Recursive = code.function();
    // SAFETY: as above; the callback is the function itself.
    unsafe {
        assert_eq!(f(5, code.0 as *const c_void), 5);
        assert_jumps_only(counted::install(f).unwrap());

        // The original calls the patched entry again, five levels deep.
        assert_eq!(f(5, code.0 as *const c_void), 5);
        assert_eq!(NESTED.load(Ordering::SeqCst), 6);
    }
}

static CONCURRENT: AtomicUsize = AtomicUsize::new(0);

crate::export_hook! {
    unsafe extern "system" fn counted_concurrently(a: i64, b: i64) -> i64
    |original| {
        CONCURRENT.fetch_add(1, Ordering::Relaxed);
        original(a, b)
    }
}

#[test]
fn calls_from_many_threads_all_reach_the_hook() {
    let code = Code::new(TWICE_PLUS, 0);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe { counted_concurrently::install(f) }.unwrap();
    let before = code.bytes(14);

    std::thread::scope(|scope| {
        for thread in 0..8 {
            scope.spawn(move || {
                for i in 0..10_000 {
                    // SAFETY: as above.
                    assert_eq!(unsafe { f(i, thread) }, 2 * i + thread);
                }
            });
        }
    });

    assert_eq!(CONCURRENT.load(Ordering::Relaxed), 80_000);
    // The patch was written once and stayed.
    assert_eq!(code.bytes(14), before);
}

crate::export_hook! {
    unsafe extern "system" fn installed_twice(a: i64, b: i64) -> i64
    |original| {
        original(a, b)
    }
}

#[test]
fn a_hook_installs_once() {
    let first = Code::new(TWICE_PLUS, 0);
    let second = Code::new(TWICE_PLUS, 0);
    // SAFETY: as above.
    unsafe {
        installed_twice::install(first.function()).unwrap();
        assert_eq!(
            installed_twice::install(second.function()).unwrap_err(),
            Error::AlreadyInstalled
        );
    }
}

crate::export_hook! {
    unsafe extern "system" fn chained_inner(a: i64, b: i64) -> i64
    |original| {
        original(a, b) + 1000
    }
}

crate::export_hook! {
    unsafe extern "system" fn chained_outer(a: i64, b: i64) -> i64
    |original| {
        original(a, b) * 10
    }
}

#[test]
fn a_second_hook_on_a_function_chains_to_the_first() {
    let code = Code::new(TWICE_PLUS, 0);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe {
        chained_inner::install(f).unwrap();
        let outer = chained_outer::install(f).unwrap();
        assert_eq!(outer.covered, 12);
        assert_eq!(f(3, 4), (10 + 1000) * 10);
    }
}

static BEFORE_PANIC: AtomicUsize = AtomicUsize::new(0);

extern "system" fn subtract_before_panic(a: i64, b: i64) -> i64 {
    BEFORE_PANIC.fetch_add(1, Ordering::SeqCst);
    a - b
}

crate::export_hook! {
    unsafe extern "system" fn panics_first(a: i64, b: i64) -> i64
    |original| {
        if a == 13 {
            panic!("on purpose, before the original");
        }
        original(a, b) * 10
    }
}

#[test]
fn a_panic_before_the_original_is_answered_by_the_original() {
    let code = Code::new(THUNK, subtract_before_panic as *const () as u64);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe {
        panics_first::install(f).unwrap();
        assert_eq!(f(13, 1), 12);
        assert_eq!(BEFORE_PANIC.load(Ordering::SeqCst), 1);
        assert_eq!(f(5, 1), 40);
    }
}

static AFTER_PANIC: AtomicUsize = AtomicUsize::new(0);

extern "system" fn subtract_after_panic(a: i64, b: i64) -> i64 {
    AFTER_PANIC.fetch_add(1, Ordering::SeqCst);
    a - b
}

crate::export_hook! {
    unsafe extern "system" fn panics_after(a: i64, b: i64) -> i64
    |original| {
        let value = original(a, b);
        if a == 14 {
            panic!("on purpose, after the original");
        }
        value * 10
    }
}

#[test]
fn a_panic_after_the_original_returns_what_it_returned_without_a_second_call() {
    let code = Code::new(THUNK, subtract_after_panic as *const () as u64);
    let f: Binary = code.function();
    // SAFETY: as above.
    unsafe {
        panics_after::install(f).unwrap();
        assert_eq!(f(14, 1), 13);
        assert_eq!(AFTER_PANIC.load(Ordering::SeqCst), 1);
    }
}

/// A C struct of function pointers, as CEF's are.
#[repr(C)]
struct Handler {
    on_event: Option<unsafe extern "C" fn(*mut Handler, i32) -> i32>,
    base: i32,
}

unsafe extern "C" fn handler_on_event(this: *mut Handler, event: i32) -> i32 {
    // SAFETY: called with a live handler.
    unsafe { (*this).base + event }
}

unsafe extern "C" fn other_on_event(_this: *mut Handler, _event: i32) -> i32 {
    -1
}

fn handler(on_event: Option<unsafe extern "C" fn(*mut Handler, i32) -> i32>) -> Handler {
    Handler {
        on_event,
        base: 100,
    }
}

fn fire(handler: &mut Handler, event: i32) -> i32 {
    let on_event = handler.on_event.unwrap();
    // SAFETY: the handler's own member, given the handler.
    unsafe { on_event(handler, event) }
}

crate::member_hook! {
    unsafe extern "C" fn doubled(this: *mut Handler, event: i32) -> i32
    |original| {
        original(this, event) * 2
    }
}

#[test]
fn a_member_hook_wraps_the_member_and_keeps_its_original() {
    let mut first = handler(Some(handler_on_event));
    doubled::install(&mut first.on_event).unwrap();
    assert_eq!(fire(&mut first, 5), 210);

    // Installing on the same slot again changes nothing.
    doubled::install(&mut first.on_event).unwrap();
    assert_eq!(fire(&mut first, 5), 210);

    // Another instance with the same original shares the hook.
    let mut second = handler(Some(handler_on_event));
    doubled::install(&mut second.on_event).unwrap();
    assert_eq!(fire(&mut second, 1), 202);

    // One with another original is refused and left alone.
    let mut other = handler(Some(other_on_event));
    assert_eq!(
        doubled::install(&mut other.on_event).unwrap_err(),
        Error::OtherOriginal
    );
    assert_eq!(fire(&mut other, 1), -1);
}

crate::member_hook! {
    unsafe extern "C" fn filled_in(this: *mut Handler, event: i32) -> i32
    |original| {
        original(this, event) + event
    }
}

#[test]
fn a_member_hook_over_an_empty_member_has_zero_for_an_original() {
    let mut empty = handler(None);
    filled_in::install(&mut empty.on_event).unwrap();
    assert!(filled_in::original().is_none());
    assert_eq!(fire(&mut empty, 7), 7);
}

crate::member_hook! {
    unsafe extern "C" fn panicking_member(this: *mut Handler, event: i32) -> i32
    |original| {
        if event == 13 {
            panic!("on purpose, in a member");
        }
        original(this, event)
    }
}

#[test]
fn a_panicking_member_hook_is_answered_by_the_original() {
    let mut first = handler(Some(handler_on_event));
    panicking_member::install(&mut first.on_event).unwrap();
    assert_eq!(fire(&mut first, 13), 113);
}
