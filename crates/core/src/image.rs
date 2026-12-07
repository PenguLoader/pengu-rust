//! The code of a loaded module: its executable sections, read from its PE
//! headers, and where a byte pattern occurs in them.

use std::mem;
use std::slice;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::Diagnostics::Debug::{
    IMAGE_NT_HEADERS64, IMAGE_SCN_MEM_EXECUTE, IMAGE_SECTION_HEADER,
};
use windows_sys::Win32::System::SystemServices::{
    IMAGE_DOS_HEADER, IMAGE_DOS_SIGNATURE, IMAGE_NT_SIGNATURE,
};

/// The executable sections of `module`, as they are mapped. None where its
/// headers are not a 64-bit image's.
///
/// # Safety
///
/// `module` is loaded, and stays loaded while the slices are used.
pub(crate) unsafe fn code_sections<'a>(module: HMODULE) -> Vec<&'a [u8]> {
    let base = module.cast::<u8>().cast_const();
    // SAFETY: a loaded module begins with its DOS header.
    let dos = unsafe { &*base.cast::<IMAGE_DOS_HEADER>() };
    if dos.e_magic != IMAGE_DOS_SIGNATURE {
        return Vec::new();
    }
    let Ok(at) = usize::try_from(dos.e_lfanew) else {
        return Vec::new();
    };
    // SAFETY: the NT headers, where the DOS header says they are.
    let nt = unsafe { &*base.add(at).cast::<IMAGE_NT_HEADERS64>() };
    if nt.Signature != IMAGE_NT_SIGNATURE {
        return Vec::new();
    }
    let table = at
        + mem::offset_of!(IMAGE_NT_HEADERS64, OptionalHeader)
        + usize::from(nt.FileHeader.SizeOfOptionalHeader);
    // SAFETY: the section table follows the optional header, with the number
    // of entries the file header gives.
    let sections = unsafe {
        slice::from_raw_parts(
            base.add(table).cast::<IMAGE_SECTION_HEADER>(),
            usize::from(nt.FileHeader.NumberOfSections),
        )
    };
    sections
        .iter()
        .filter(|section| section.Characteristics & IMAGE_SCN_MEM_EXECUTE != 0)
        .map(|section| {
            // SAFETY: in a mapped image this member of the union is the
            // section's size in memory.
            let size = unsafe { section.Misc.VirtualSize } as usize;
            // SAFETY: a section of the loaded image, mapped at its address.
            unsafe { slice::from_raw_parts(base.add(section.VirtualAddress as usize), size) }
        })
        .collect()
}

/// Where `pattern` begins in `haystack`, each place it does.
pub(crate) fn find(haystack: &[u8], pattern: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let (Some(&first), Some(last)) = (pattern.first(), haystack.len().checked_sub(pattern.len()))
    else {
        return found;
    };
    let mut from = 0;
    // A scan for the first byte, then a comparison where it matches: the
    // pattern is short and the haystack is a large module's code.
    while let Some(offset) = haystack
        .get(from..=last)
        .and_then(|rest| rest.iter().position(|&byte| byte == first))
    {
        let at = from + offset;
        if haystack.get(at..at + pattern.len()) == Some(pattern) {
            found.push(at);
        }
        from = at + 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    #[test]
    fn a_pattern_is_found_at_each_place() {
        assert_eq!(find(b"abcabcab", b"abc"), [0, 3]);
        assert_eq!(find(b"aaaa", b"aa"), [0, 1, 2]);
        assert_eq!(find(b"xabc", b"abc"), [1]);
        assert!(find(b"ab", b"abc").is_empty());
        assert!(find(b"abc", b"").is_empty());
        assert!(find(b"", b"a").is_empty());
    }

    /// The test's own executable holds this module's functions.
    #[test]
    fn a_module_s_code_sections_hold_its_functions() {
        // SAFETY: null names the process's own executable.
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        // SAFETY: the executable stays loaded for the process's life.
        let sections = unsafe { code_sections(module) };
        let function = find as *const () as usize;
        assert!(!sections.is_empty());
        assert!(sections.iter().any(|section| {
            let start = section.as_ptr() as usize;
            (start..start + section.len()).contains(&function)
        }));
    }
}
