//! Memory for stubs within reach of their targets, and writing code.

use std::ffi::c_void;
use std::mem::{self, MaybeUninit};
use std::ptr;
use std::sync::atomic::{AtomicU16, Ordering};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_FREE, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READWRITE, VirtualAlloc,
    VirtualFree, VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::Error;
use crate::relocate::{INT3, PATCH_LEN, READ_LEN};

/// One page per stub. A stub is a few dozen bytes; a page of its own means
/// no stub's page is ever made writable while another runs from it.
pub(crate) const STUB_SIZE: usize = 0x1000;

/// How far from its target a stub may sit: a rel32 reaches 2 GiB either way,
/// and the stub's own page is kept inside that.
const REACH: usize = 0x7FFF_0000;

/// The first bytes of the function at `target`: `READ_LEN` of them, or fewer
/// where its memory region ends sooner.
///
/// # Safety
///
/// Nothing may unmap the target's memory while the slice is used.
pub(crate) unsafe fn read_code<'a>(target: *const u8) -> Result<&'a [u8], Error> {
    let region = query(target as usize).ok_or(Error::Unreadable)?;
    let readable_code = PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    if region.State != MEM_COMMIT
        || region.Protect & PAGE_GUARD != 0
        || region.Protect & readable_code == 0
    {
        return Err(Error::Unreadable);
    }
    let end = region.BaseAddress as usize + region.RegionSize;
    let len = READ_LEN.min(end - target as usize);
    // SAFETY: `target..target + len` lies inside one committed region whose
    // protection allows reading, and the caller keeps it mapped.
    Ok(unsafe { std::slice::from_raw_parts(target, len) })
}

/// A page of writable memory within reach of `near`, nearest first.
pub(crate) fn allocate_near(near: usize) -> Result<*mut u8, Error> {
    let info = system_info();
    let granularity = info.dwAllocationGranularity as usize;
    let lowest = (info.lpMinimumApplicationAddress as usize).max(near.saturating_sub(REACH));
    let highest = (info.lpMaximumApplicationAddress as usize).min(near.saturating_add(REACH));

    // Another thread may take a page between the search that found it free
    // and the allocation here. The search then goes on outward from that
    // page, on its side, so callers racing for the same pages each get one.
    let mut below = free_below(near, lowest, granularity);
    let mut above = free_above(
        align_down(near, granularity) + granularity,
        highest,
        granularity,
    );
    loop {
        let nearest = [below, above]
            .into_iter()
            .flatten()
            .min_by_key(|at| at.abs_diff(near));
        let Some(at) = nearest else {
            return Err(Error::NoNearMemory);
        };
        // SAFETY: allocating at an address that was free a moment ago.
        // Another thread may have taken it since, which only fails the call.
        let page = unsafe {
            VirtualAlloc(
                at as *const c_void,
                STUB_SIZE,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        };
        if !page.is_null() {
            return Ok(page.cast());
        }
        if below == Some(at) {
            below = at
                .checked_sub(granularity)
                .and_then(|next| free_below(next, lowest, granularity));
        } else {
            above = free_above(at + granularity, highest, granularity);
        }
    }
}

/// Return a page from `allocate_near` that never ran.
pub(crate) fn release(page: *mut u8) {
    // SAFETY: `page` came from `allocate_near` and nothing jumps to it.
    unsafe { VirtualFree(page.cast(), 0, MEM_RELEASE) };
}

/// Copy `code` into `page` from `allocate_near`, then make it executable.
///
/// # Safety
///
/// `page` came from `allocate_near` and nothing runs from it yet.
pub(crate) unsafe fn write_stub(page: *mut u8, code: &[u8]) -> Result<(), Error> {
    if code.len() > STUB_SIZE {
        return Err(Error::Encode(format!(
            "the stub needs {} bytes",
            code.len()
        )));
    }
    // SAFETY: `page` is STUB_SIZE writable bytes, and `code` fits.
    unsafe { ptr::copy_nonoverlapping(code.as_ptr(), page, code.len()) };
    let mut old = 0;
    // SAFETY: `page` is a whole page this process owns.
    if unsafe { VirtualProtect(page.cast(), STUB_SIZE, PAGE_EXECUTE_READ, &mut old) } == 0 {
        return Err(os_error("VirtualProtect"));
    }
    flush(page, code.len());
    Ok(())
}

/// Write `patch` over the start of `target`, and `int3` from its end up to
/// `covered`.
///
/// The first two bytes are written twice. First `jmp $`, so that a thread
/// reaching the entry while the rest is written waits on it; then, once the
/// rest is in place, the patch's own first two bytes. Each of those writes is
/// one aligned 16-bit store where the entry is aligned, which functions'
/// entries are. A thread already past the entry is not covered: this is safe
/// while no other thread runs, or when the patched bytes are one instruction,
/// as an import thunk's are.
///
/// # Safety
///
/// `target..target + covered` is whole instructions of one function, and
/// nothing outside them jumps into them.
pub(crate) unsafe fn write_patch(
    target: *mut u8,
    patch: &[u8; PATCH_LEN],
    covered: usize,
) -> Result<(), Error> {
    let covered = covered.max(PATCH_LEN);
    let mut old = 0;
    // SAFETY: the target's own code; its protection is restored below.
    if unsafe { VirtualProtect(target.cast(), covered, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return Err(os_error("VirtualProtect"));
    }

    let [first, second, rest @ ..] = *patch;
    // SAFETY: `covered` writable bytes from `target`, and covered >= PATCH_LEN.
    unsafe {
        store_entry(target, [0xEB, 0xFE]);
        ptr::copy_nonoverlapping(rest.as_ptr(), target.add(2), rest.len());
        ptr::write_bytes(target.add(PATCH_LEN), INT3, covered - PATCH_LEN);
        store_entry(target, [first, second]);
    }

    let mut ignored = 0;
    // SAFETY: as above.
    unsafe { VirtualProtect(target.cast(), covered, old, &mut ignored) };
    flush(target, covered);
    Ok(())
}

/// Write `code` over `target`, whose protection is restored after.
///
/// # Safety
///
/// `target..target + code.len()` is code that no thread runs while it is
/// written.
pub(crate) unsafe fn write_code(target: *mut u8, code: &[u8]) -> Result<(), Error> {
    let mut old = 0;
    // SAFETY: the target's own code; its protection is restored below.
    if unsafe { VirtualProtect(target.cast(), code.len(), PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return Err(os_error("VirtualProtect"));
    }
    // SAFETY: `code.len()` writable bytes from `target`, by the caller's
    // contract and the protection just set.
    unsafe { ptr::copy_nonoverlapping(code.as_ptr(), target, code.len()) };
    let mut ignored = 0;
    // SAFETY: as above.
    unsafe { VirtualProtect(target.cast(), code.len(), old, &mut ignored) };
    flush(target, code.len());
    Ok(())
}

/// Store two bytes at a function's entry, as one write where it is aligned.
///
/// # Safety
///
/// `target` is two writable bytes.
unsafe fn store_entry(target: *mut u8, bytes: [u8; 2]) {
    if target as usize % mem::align_of::<AtomicU16>() == 0 {
        // SAFETY: aligned and writable, and only ever accessed as code or by
        // this store.
        unsafe { AtomicU16::from_ptr(target.cast()) }
            .store(u16::from_le_bytes(bytes), Ordering::SeqCst);
    } else {
        // SAFETY: two writable bytes.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), target, 2) };
    }
}

fn flush(code: *const u8, len: usize) {
    // SAFETY: flushing a range of this process's own memory.
    unsafe { FlushInstructionCache(GetCurrentProcess(), code.cast(), len) };
}

/// The nearest granularity-aligned free page at or below `from`, not below
/// `lowest`.
fn free_below(from: usize, lowest: usize, granularity: usize) -> Option<usize> {
    let mut at = align_down(from, granularity);
    while at >= lowest {
        let region = query(at)?;
        if region.State == MEM_FREE {
            return Some(at);
        }
        at = align_down(region.BaseAddress as usize, granularity).checked_sub(granularity)?;
    }
    None
}

/// The nearest granularity-aligned free page at or above `from` whose page
/// ends at or below `highest`.
fn free_above(from: usize, highest: usize, granularity: usize) -> Option<usize> {
    let mut at = from.next_multiple_of(granularity);
    while at + STUB_SIZE <= highest {
        let region = query(at)?;
        let end = region.BaseAddress as usize + region.RegionSize;
        if region.State == MEM_FREE && at + STUB_SIZE <= end {
            return Some(at);
        }
        at = end.next_multiple_of(granularity);
    }
    None
}

fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    let mut region = MaybeUninit::<MEMORY_BASIC_INFORMATION>::uninit();
    let size = mem::size_of::<MEMORY_BASIC_INFORMATION>();
    // SAFETY: VirtualQuery fills `region` when it returns nonzero, and reads
    // nothing at `at`.
    let written = unsafe { VirtualQuery(at as *const c_void, region.as_mut_ptr(), size) };
    // SAFETY: filled, as checked.
    (written != 0).then(|| unsafe { region.assume_init() })
}

fn system_info() -> SYSTEM_INFO {
    let mut info = MaybeUninit::<SYSTEM_INFO>::uninit();
    // SAFETY: GetSystemInfo always fills the structure.
    unsafe {
        GetSystemInfo(info.as_mut_ptr());
        info.assume_init()
    }
}

fn align_down(at: usize, granularity: usize) -> usize {
    at - at % granularity
}

fn os_error(call: &'static str) -> Error {
    // SAFETY: reads this thread's last error.
    let code = unsafe { GetLastError() };
    Error::Os { call, code }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::thread;

    use super::*;

    #[test]
    fn a_stub_page_is_found_within_reach() {
        let near = a_stub_page_is_found_within_reach as *const () as usize;
        let page = allocate_near(near).unwrap();
        assert!((page as usize).abs_diff(near) < REACH);
        assert_eq!(
            page as usize % system_info().dwAllocationGranularity as usize,
            0
        );
        release(page);
    }

    #[test]
    fn code_is_not_read_past_its_region() {
        // SAFETY: a page of our own, read back within itself.
        unsafe {
            let page =
                allocate_near(code_is_not_read_past_its_region as *const () as usize).unwrap();
            let mut old = 0;
            VirtualProtect(page.cast(), STUB_SIZE, PAGE_EXECUTE_READ, &mut old);
            let near_end = page.add(STUB_SIZE - 5);
            assert_eq!(read_code(near_end).unwrap().len(), 5);
            assert_eq!(read_code(page).unwrap().len(), READ_LEN);
            release(page);
        }
    }

    #[test]
    fn callers_racing_for_the_same_pages_each_get_one() {
        const CALLERS: usize = 16;
        let near = callers_racing_for_the_same_pages_each_get_one as *const () as usize;
        let start = Barrier::new(CALLERS);
        // Released together, every caller finds the same free pages first.
        let pages: Vec<_> = thread::scope(|scope| {
            let callers: Vec<_> = (0..CALLERS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        allocate_near(near).map(|page| page as usize)
                    })
                })
                .collect();
            callers
                .into_iter()
                .map(|caller| caller.join().unwrap())
                .collect()
        });
        let found: Vec<usize> = pages.iter().filter_map(|page| page.clone().ok()).collect();
        for &page in &found {
            release(page as *mut u8);
        }
        assert_eq!(found.len(), CALLERS, "{pages:?}");
        assert!(found.iter().all(|page| page.abs_diff(near) < REACH));
    }

    #[test]
    fn data_is_not_code() {
        static DATA: [u8; 32] = [0x90; 32];
        // SAFETY: reads nothing it is refused.
        let refused = unsafe { read_code(DATA.as_ptr()) };
        assert_eq!(refused.unwrap_err(), Error::Unreadable);
    }
}
