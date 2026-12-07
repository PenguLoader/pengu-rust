//! UTF-16 strings as Windows passes them.

/// `text` in UTF-16 with a terminating NUL.
pub(crate) fn nul_terminated(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The string at `text`, up to its NUL. `None` for a null pointer.
///
/// # Safety
///
/// `text` is null, or a NUL-terminated string that outlives `'a`.
pub(crate) unsafe fn from_ptr<'a>(text: *const u16) -> Option<&'a [u16]> {
    if text.is_null() {
        return None;
    }
    let mut len = 0;
    // SAFETY: every unit up to the NUL is part of the string.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the `len` units before the NUL, alive for `'a`.
    Some(unsafe { std::slice::from_raw_parts(text, len) })
}

/// The last component of `path`.
pub(crate) fn file_name(path: &[u16]) -> &[u16] {
    let separator = |unit: &u16| *unit == u16::from(b'\\') || *unit == u16::from(b'/');
    path.rsplit(separator).next().unwrap_or(path)
}

/// Whether `a` and `b` match, ignoring ASCII case.
pub(crate) fn eq_ignore_ascii_case(a: &[u16], b: &str) -> bool {
    a.len() == b.encode_utf16().count()
        && a.iter()
            .zip(b.encode_utf16())
            .all(|(&x, y)| fold(x) == fold(y))
}

/// Whether `haystack` holds `needle`, ignoring ASCII case.
pub(crate) fn contains_ignore_ascii_case(haystack: &[u16], needle: &str) -> bool {
    let needle: Vec<u16> = needle.encode_utf16().map(fold).collect();
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.iter().zip(&needle).all(|(&x, &y)| fold(x) == y))
}

fn fold(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        unit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_nul_terminated_string_reads_back_without_its_nul() {
        let text = nul_terminated("LeagueClientUx.exe");
        // SAFETY: NUL-terminated, and alive for the call.
        let read = unsafe { from_ptr(text.as_ptr()) };
        assert_eq!(read, Some(&text[..text.len() - 1]));
        // SAFETY: null.
        assert_eq!(unsafe { from_ptr(std::ptr::null()) }, None);
    }

    #[test]
    fn the_file_name_is_after_the_last_separator() {
        let path = wide(r"E:\Riot Games\League of Legends/LeagueClientUx.exe");
        assert_eq!(file_name(&path), wide("LeagueClientUx.exe"));
        assert_eq!(file_name(&wide("rundll32.exe")), wide("rundll32.exe"));
    }

    #[test]
    fn comparisons_ignore_ascii_case_only() {
        assert!(eq_ignore_ascii_case(
            &wide("LEAGUECLIENTUX.exe"),
            "LeagueClientUx.exe"
        ));
        assert!(!eq_ignore_ascii_case(
            &wide("LeagueClientUx.exe "),
            "LeagueClientUx.exe"
        ));
        assert!(contains_ignore_ascii_case(
            &wide("a --TYPE=Renderer b"),
            "--type=renderer"
        ));
        assert!(!contains_ignore_ascii_case(
            &wide("--type=gpu-process"),
            "--type=renderer"
        ));
        assert!(!eq_ignore_ascii_case(&wide("\u{C0}"), "\u{E0}"));
    }
}
