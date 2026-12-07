//! Which plugins the preload loads: `name.js`, `name\index.js` and
//! `@author\name\index.js` in the plugins folder, and nothing deeper.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

/// The plugins in `root`, each relative to it and written with Windows's
/// separator, in the order the folder lists them. A name that starts with
/// `_` or `.` is skipped, and `.js` is matched with its case, as the C++
/// core did.
pub(super) fn discover(root: &Path) -> Vec<PathBuf> {
    let mut entries = Vec::new();
    for name in names(root) {
        let path = root.join(&name);
        if path.is_file() {
            if name.as_encoded_bytes().ends_with(b".js") {
                entries.push(PathBuf::from(name));
            }
        } else if path.is_dir() {
            if name.as_encoded_bytes().starts_with(b"@") {
                for inner in names(&path) {
                    if path.join(&inner).join("index.js").is_file() {
                        entries.push(Path::new(&name).join(inner).join("index.js"));
                    }
                }
            } else if path.join("index.js").is_file() {
                entries.push(Path::new(&name).join("index.js"));
            }
        }
    }
    entries
}

/// The names in `folder` not hidden by a leading `_` or `.`, in the order
/// it lists them. None where it cannot be read.
fn names(folder: &Path) -> Vec<OsString> {
    let Ok(listing) = fs::read_dir(folder) else {
        return Vec::new();
    };
    listing
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .filter(|name| !hidden(name))
        .collect()
}

fn hidden(name: &OsStr) -> bool {
    matches!(name.as_encoded_bytes().first(), Some(b'_' | b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugins folder of its own, removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("pengu-plugins-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, path: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "export {}").unwrap();
        }

        fn folder(&self, path: &str) {
            fs::create_dir_all(self.0.join(path)).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn found(folder: &Folder) -> Vec<String> {
        let mut entries: Vec<String> = discover(&folder.0)
            .iter()
            .map(|entry| entry.to_string_lossy().into_owned())
            .collect();
        // The order is the file system's; the set is what is checked.
        entries.sort();
        entries
    }

    #[test]
    fn the_three_layouts_are_found() {
        let folder = Folder::new("layouts");
        folder.file("top.js");
        folder.file(r"theme\index.js");
        folder.file(r"@author\plugin\index.js");
        assert_eq!(
            found(&folder),
            [r"@author\plugin\index.js", r"theme\index.js", "top.js"]
        );
    }

    #[test]
    fn hidden_names_other_files_and_folders_without_an_index_are_skipped() {
        let folder = Folder::new("skipped");
        folder.file("_draft.js");
        folder.file(".hidden.js");
        folder.file("notes.txt");
        folder.file("UPPER.JS");
        folder.folder("empty");
        folder.file(r"_off\index.js");
        folder.file(r"@author\_off\index.js");
        folder.file(r"@author\loose.js");
        folder.folder(r"@author\empty");
        folder.folder(r"@empty");
        assert!(found(&folder).is_empty(), "{:?}", found(&folder));
    }

    #[test]
    fn nothing_deeper_than_the_layouts_is_looked_at() {
        let folder = Folder::new("deep");
        folder.file(r"theme\src\index.js");
        folder.file(r"theme\nested\deeper\index.js");
        folder.file(r"@author\plugin\src\index.js");
        folder.file(r"@author\@other\plugin\index.js");
        assert!(found(&folder).is_empty(), "{:?}", found(&folder));
    }

    #[test]
    fn a_missing_plugins_folder_has_no_plugins() {
        let folder = Folder::new("missing");
        assert!(discover(&folder.0.join("absent")).is_empty());
    }
}
