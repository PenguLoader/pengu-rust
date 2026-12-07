//! Keeping a path that a plugin or a page names inside the root it belongs
//! to: the plugins folder for `https://plugins/`, a plugin's own folder for
//! what it opens.
//!
//! Lexical: `.` and `..` are resolved on the path alone, without the file
//! system, so the check costs nothing per request, and links inside the path
//! are not followed. On Windows names compare without regard to ASCII case,
//! as NTFS does by default.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// `path` with each `.` dropped and each `..` taking the name before it.
/// A `..` at a root stays at the root; in a relative path with no name
/// before it, it stays.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                Some(Component::ParentDir | Component::CurDir) | None => parts.push(component),
            },
            other => parts.push(other),
        }
    }
    parts.iter().collect()
}

/// Whether `candidate` is `root` or inside it, both normalized. An empty
/// root holds nothing.
pub(crate) fn is_inside(root: &Path, candidate: &Path) -> bool {
    let root = normalize(root);
    let candidate = normalize(candidate);
    if root.as_os_str().is_empty() {
        return false;
    }
    let mut parts = candidate.components();
    root.components()
        .all(|part| parts.next().is_some_and(|other| same(part, other)))
}

fn same(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// Whether any name in `path` is one Windows reads as a device in every
/// folder, with or without an extension: `CON`, `PRN`, `AUX`, `NUL`,
/// `COM0` to `COM9`, `LPT0` to `LPT9`, and `CONIN$` and `CONOUT$`. Such a
/// path opens the device, not a file inside the root.
pub(crate) fn names_device(path: &Path) -> bool {
    path.components().any(|component| match component {
        Component::Normal(name) => is_device(name),
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
            false
        }
    })
}

fn is_device(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    // The device is the part before the first dot, trailing spaces aside.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut chars = upper.chars();
    let base: String = chars.by_ref().take(3).collect();
    let digit = chars.next();
    (base == "COM" || base == "LPT")
        && chars.next().is_none()
        && digit.is_some_and(|digit| digit.is_ascii_digit() || matches!(digit, '¹' | '²' | '³'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r"C:\data\.pengu\plugins";

    fn inside(candidate: &str) -> bool {
        is_inside(Path::new(ROOT), Path::new(candidate))
    }

    #[test]
    fn paths_inside_the_root_are_accepted() {
        assert!(inside(ROOT));
        assert!(inside(r"C:\data\.pengu\plugins\a.js"));
        assert!(inside(r"C:\data\.pengu\plugins\deep\nested\a.js"));
        // A `..` that stays within the root once resolved.
        assert!(inside(r"C:\data\.pengu\plugins\x\..\y.js"));
    }

    #[test]
    fn traversal_out_of_the_root_is_rejected() {
        assert!(!inside(r"C:\data\.pengu\plugins\..\datastore"));
        assert!(!inside(r"C:\data\.pengu\plugins\a\..\..\config"));
        assert!(!inside(r"C:\data\.pengu\plugins/../../../Windows/win.ini"));
    }

    #[test]
    fn a_sibling_whose_name_starts_with_the_root_is_rejected() {
        assert!(!inside(r"C:\data\.pengu\plugins-evil\a.js"));
        assert!(!inside(r"C:\data\.pengu\pluginsx"));
    }

    #[test]
    fn an_unrelated_path_is_rejected() {
        assert!(!inside(r"C:\Windows\System32\drivers\etc\hosts"));
        assert!(!inside(r"D:\data\.pengu\plugins\a.js"));
        assert!(!inside(r"plugins\a.js"));
    }

    #[test]
    fn the_roots_parent_is_not_inside_it() {
        assert!(!inside(r"C:\data\.pengu"));
        assert!(!inside(r"C:\data\.pengu\plugins\.."));
    }

    #[cfg(windows)]
    #[test]
    fn windows_compares_without_case_and_takes_either_separator() {
        assert!(inside(r"C:\DATA\.PENGU\PLUGINS\a.js"));
        assert!(inside("c:/data/.pengu/plugins/a.js"));
        assert!(!inside("C:/data/.pengu/other/a.js"));
    }

    #[test]
    fn an_empty_root_holds_nothing() {
        assert!(!is_inside(Path::new(""), Path::new("a.js")));
        assert!(!is_inside(Path::new("."), Path::new("a.js")));
    }

    #[test]
    fn a_dotdot_at_the_root_stays_there() {
        assert_eq!(normalize(Path::new(r"C:\..\a")), Path::new(r"C:\a"));
        assert_eq!(normalize(Path::new(r"..\a\.\b\..")), Path::new(r"..\a"));
    }

    #[test]
    fn device_names_are_found_in_any_folder_with_any_extension() {
        for path in [
            r"C:\p\con",
            r"C:\p\CON.js",
            r"C:\p\nul.txt",
            r"C:\p\theme\aux",
            r"C:\p\com1",
            r"C:\p\LPT9.css",
            r"C:\p\com¹",
            r"C:\p\conout$",
            r"C:\p\con .txt",
            r"C:\p\prn\index.js",
        ] {
            assert!(names_device(Path::new(path)), "{path}");
        }
        for path in [
            r"C:\p\console.js",
            r"C:\p\com10",
            r"C:\p\com",
            r"C:\p\icon.png",
            r"C:\p\nullable\index.js",
            r"C:\p\a.con",
        ] {
            assert!(!names_device(Path::new(path)), "{path}");
        }
    }
}
