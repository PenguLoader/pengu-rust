//! The DataStore file: one JSON object, in which plugins keep their
//! settings, at `<data root>\datastore`.
//!
//! Its bytes are the JSON's XORed with a fixed key, as the C++ core wrote
//! them, so a v1.1.6 datastore reads as it did. That keeps the text from a
//! casual look and protects nothing.

use std::fs;
use std::io;
use std::path::Path;

use pengu_common::log_error;

/// The key, cycled over the file's bytes.
const KEY: &[u8] = b"A5dgY6lz9fpG9kGNiH1mZ";

/// XOR `data` with the key: the file's bytes from the JSON's, and back.
fn transform(data: &mut [u8]) {
    for (byte, key) in data.iter_mut().zip(KEY.iter().cycle()) {
        *byte ^= key;
    }
}

/// The JSON in the file at `path`: `{}` where there is no file, and empty
/// where it cannot be read, which the preload takes for an empty store too.
pub(super) fn load(path: &Path) -> String {
    if !path.is_file() {
        return "{}".to_owned();
    }
    match fs::read(path) {
        Ok(mut data) => {
            transform(&mut data);
            String::from_utf8_lossy(&data).into_owned()
        }
        Err(error) => {
            log_error!(
                "datastore: not read, file={}, error={error}",
                path.display()
            );
            String::new()
        }
    }
}

/// Replace the file at `path` with `json`. Written beside it first, then
/// moved over it, so a client killed during the write leaves the old file
/// whole.
pub(super) fn save(path: &Path, json: &str) -> io::Result<()> {
    let mut data = json.as_bytes().to_vec();
    transform(&mut data);
    let staged = path.with_extension("tmp");
    fs::write(&staged, &data)?;
    fs::rename(&staged, path).inspect_err(|_| {
        // Nothing to do if this fails too: the next save writes it again.
        let _ = fs::remove_file(&staged);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A folder of its own for each test, removed when it ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("pengu-datastore-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_key_cycles_over_the_bytes() {
        let mut zeros = [0u8; 22];
        transform(&mut zeros);
        assert_eq!(&zeros[..21], KEY);
        assert_eq!(zeros[21], b'A');
    }

    #[test]
    fn a_missing_file_is_an_empty_object() {
        let folder = Folder::new("missing");
        assert_eq!(load(&folder.0.join("datastore")), "{}");
    }

    #[test]
    fn the_file_holds_the_json_xored_with_the_key() {
        let folder = Folder::new("bytes");
        let path = folder.0.join("datastore");
        save(&path, "{}").unwrap();
        // '{' ^ 'A' and '}' ^ '5', as the C++ core wrote them.
        assert_eq!(fs::read(&path).unwrap(), b":H");
        assert_eq!(load(&path), "{}");
    }

    #[test]
    fn a_save_replaces_the_whole_file_and_leaves_nothing_beside_it() {
        let folder = Folder::new("replace");
        let path = folder.0.join("datastore");
        let long = r##"{"theme":{"accent":"#ff0000","blur":true},"plugins":["a","b","c"]}"##;
        save(&path, long).unwrap();
        assert_eq!(load(&path), long);
        save(&path, r#"{"a":1}"#).unwrap();
        assert_eq!(load(&path), r#"{"a":1}"#);
        let names: Vec<_> = fs::read_dir(&folder.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["datastore"]);
    }
}
