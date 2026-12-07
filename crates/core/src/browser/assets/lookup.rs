//! What a request to `https://plugins/` names, and the file that answers
//! it. Nothing here touches CEF, so all of it is tested.

use std::path::{Path, PathBuf};

use crate::paths;

/// The scheme and host every request here starts with.
const PREFIX: &str = "https://plugins";

/// The decoded path and the query of a URL to the plugins host, the query
/// starting at the first `?` and the fragment, if any, dropped (RFC 3986).
/// `None` for any other URL.
pub(crate) fn split(url: &str) -> Option<(String, &str)> {
    let rest = url.strip_prefix(PREFIX)?;
    // The path follows the host at once: `https://plugins.example/` and
    // `https://plugins:8080/` are other hosts.
    if !(rest.is_empty() || rest.starts_with(['/', '?', '#'])) {
        return None;
    }
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some((decode(path), query))
}

/// `path` with its `%XX` escapes decoded, except those that would change
/// which file it names: the separators `/` and `\`, and control
/// characters, stay escaped. A path whose escapes do not decode to UTF-8 is
/// left as it came.
pub(crate) fn decode(path: &str) -> String {
    let mut decoded = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            if let Some(escaped) = tail.get(..2).and_then(hex) {
                if !(escaped == b'/' || escaped == b'\\' || escaped < 0x20 || escaped == 0x7F) {
                    decoded.push(escaped);
                    rest = tail.get(2..).unwrap_or_default();
                    continue;
                }
            }
        }
        decoded.push(byte);
        rest = tail;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| path.to_owned())
}

fn hex(pair: &[u8]) -> Option<u8> {
    let text = std::str::from_utf8(pair).ok()?;
    u8::from_str_radix(text, 16).ok()
}

/// What `resolve` asks of the file system.
pub(crate) trait Probe {
    fn is_file(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
}

/// The file system itself.
pub(crate) struct Disk;

impl Probe for Disk {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
}

/// The file `path` names under `root`, and whether that resolution makes it
/// JavaScript:
///
/// - a trailing slash names the folder's `index.js`
/// - a last name without an extension is `<name>.js` where that is a file,
///   else `<name>/index.js` where the name is a folder
/// - anything else names itself
///
/// `None` when the path leaves `root` or names a device. The check runs
/// before the file system is asked anything, and again on the result.
pub(crate) fn resolve(root: &Path, path: &str, probe: &impl Probe) -> Option<(PathBuf, bool)> {
    let allowed =
        |candidate: &Path| paths::is_inside(root, candidate) && !paths::names_device(candidate);
    // Joined as text, as the C++ core did: `Path::join` would let an
    // absolute path replace the root rather than fail the check.
    let mut joined = root.as_os_str().to_owned();
    joined.push(path);
    let mut file = PathBuf::from(joined);
    if !allowed(&file) {
        return None;
    }

    let mut javascript = false;
    if path.is_empty() || path.ends_with(['/', '\\']) {
        file.push("index.js");
        javascript = true;
    } else {
        let leaf = path.rsplit(['/', '\\']).next().unwrap_or(path);
        if !leaf.contains('.') {
            let mut with_js = file.clone().into_os_string();
            with_js.push(".js");
            let with_js = PathBuf::from(with_js);
            if probe.is_file(&with_js) {
                file = with_js;
                javascript = true;
            } else if probe.is_dir(&file) {
                file.push("index.js");
                javascript = true;
            }
        }
    }
    allowed(&file).then_some((file, javascript))
}

/// The modules a script import gets in place of a file, as the C++ core
/// served them. Each takes its file's URL from its own, query aside.
pub(crate) const IMPORT_CSS: &str = r#"
(async function () {
    if (document.readyState !== 'complete')
        await new Promise(res => document.addEventListener('DOMContentLoaded', res));

    const url = import.meta.url.replace(/\?.*$/, '');
    const link = document.createElement('link');
    link.setAttribute('rel', 'stylesheet');
    link.setAttribute('href', url);

    document.body.appendChild(link);
})();
"#;

pub(crate) const IMPORT_JSON: &str = r#"
const url = import.meta.url.replace(/\?.*$/, '');
const content = await fetch(url).then(r => r.text());
export default JSON.parse(content);
"#;

pub(crate) const IMPORT_RAW: &str = r#"
const url = import.meta.url.replace(/\?.*$/, '');
const content = await fetch(url).then(r => r.text());
export default content;
"#;

pub(crate) const IMPORT_URL: &str = r#"
const url = import.meta.url.replace(/\?.*$/, '');
export default url;
"#;

/// The extensions a script imports as its file's URL.
const ASSETS: [&str; 24] = [
    "bmp", "png", "jpg", "jpeg", "jfif", "pjpeg", "pjp", "gif", "svg", "ico", "webp", "avif",
    "mp4", "webm", "ogg", "mp3", "wav", "flac", "aac", "woff", "woff2", "eot", "ttf", "otf",
];

/// The module a script import of `file` gets in place of the file: by its
/// query, `?url` or `?raw`, else by its extension, case aside.
pub(crate) fn shim(query: &str, file: &Path) -> Option<&'static str> {
    match query {
        "url" => return Some(IMPORT_URL),
        "raw" => return Some(IMPORT_RAW),
        _ => {}
    }
    let extension = file.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "css" => Some(IMPORT_CSS),
        "json" => Some(IMPORT_JSON),
        other if ASSETS.contains(&other) => Some(IMPORT_URL),
        _ => None,
    }
}

/// FNV-1a, 32 bits: a file's ETag, from its URL.
pub(crate) fn fnv32_1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(2_166_136_261, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const ROOT: &str = r"C:\data\.pengu\plugins";

    /// A plugins folder holding `files` and `dirs`, under ROOT.
    struct Fake {
        files: HashSet<PathBuf>,
        dirs: HashSet<PathBuf>,
    }

    impl Fake {
        fn new(files: &[&str], dirs: &[&str]) -> Self {
            let under = |names: &[&str]| {
                names
                    .iter()
                    .map(|name| Path::new(ROOT).join(name))
                    .collect()
            };
            Self {
                files: under(files),
                dirs: under(dirs),
            }
        }
    }

    impl Probe for Fake {
        fn is_file(&self, path: &Path) -> bool {
            self.files.contains(&paths::normalize(path))
        }

        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.contains(&paths::normalize(path))
        }
    }

    fn resolved(path: &str, fake: &Fake) -> Option<(PathBuf, bool)> {
        resolve(Path::new(ROOT), path, fake).map(|(file, script)| (paths::normalize(&file), script))
    }

    fn under(name: &str) -> PathBuf {
        Path::new(ROOT).join(name)
    }

    #[test]
    fn a_url_splits_into_its_decoded_path_and_its_query() {
        assert_eq!(
            split("https://plugins/my%20theme/a.css?raw"),
            Some(("/my theme/a.css".to_owned(), "raw"))
        );
        // The query starts at the first `?`.
        assert_eq!(
            split("https://plugins/a.js?x?y"),
            Some(("/a.js".to_owned(), "x?y"))
        );
        assert_eq!(split("https://plugins"), Some((String::new(), "")));
        // The fragment is the page's alone.
        assert_eq!(
            split("https://plugins/a.js?raw#x?y"),
            Some(("/a.js".to_owned(), "raw"))
        );
        assert_eq!(
            split("https://plugins/a%20b.js#x"),
            Some(("/a b.js".to_owned(), ""))
        );
        assert_eq!(split("https://plugins#x"), Some((String::new(), "")));
        assert_eq!(split("https://plugins.example/a.js"), None);
        assert_eq!(split("https://plugins:8080/a.js"), None);
        assert_eq!(split("https://riot:1/a.js"), None);
    }

    #[test]
    fn decoding_keeps_separators_and_controls_escaped() {
        assert_eq!(decode("/a%20b"), "/a b");
        assert_eq!(decode("/%C3%A9t%C3%A9"), "/été");
        assert_eq!(decode("/a%2Fb%2fc%5Cd"), "/a%2Fb%2fc%5Cd");
        assert_eq!(decode("/a%00b%1Fc%7F"), "/a%00b%1Fc%7F");
        assert_eq!(decode("/%41%4"), "/A%4");
        assert_eq!(decode("/%zz%"), "/%zz%");
        // Escapes that are not UTF-8 leave the path as it came.
        assert_eq!(decode("/%FF%41"), "/%FF%41");
    }

    #[test]
    fn a_folder_or_a_bare_name_resolves_to_javascript() {
        let fake = Fake::new(
            &["theme\\index.js", "util.js", "lib\\index.js"],
            &["theme", "lib"],
        );
        assert_eq!(
            resolved("/theme/", &fake),
            Some((under("theme\\index.js"), true))
        );
        assert_eq!(resolved("/util", &fake), Some((under("util.js"), true)));
        assert_eq!(
            resolved("/lib", &fake),
            Some((under("lib\\index.js"), true))
        );
        assert_eq!(resolved("/", &fake), Some((under("index.js"), true)));
        assert_eq!(resolved("", &fake), Some((under("index.js"), true)));
    }

    #[test]
    fn a_name_with_an_extension_names_itself() {
        let fake = Fake::new(&["theme\\a.css"], &["theme"]);
        assert_eq!(
            resolved("/theme/a.css", &fake),
            Some((under("theme\\a.css"), false))
        );
        // Whether it exists is the caller's to find out.
        assert_eq!(
            resolved("/theme/b.png", &fake),
            Some((under("theme\\b.png"), false))
        );
        // A bare name that is neither a file nor a folder stays as it is.
        assert_eq!(resolved("/missing", &fake), Some((under("missing"), false)));
    }

    #[test]
    fn a_path_out_of_the_plugins_folder_is_refused() {
        let fake = Fake::new(&[], &[]);
        for path in [
            "/../datastore",
            "/theme/../../config",
            "/..\\..\\Windows\\win.ini",
            "/../plugins-evil/a.js",
            "/con",
            "/theme/nul.js",
            "/com1/index.js",
        ] {
            assert_eq!(resolved(path, &fake), None, "{path}");
        }
    }

    #[test]
    fn script_imports_get_a_module_by_query_or_extension() {
        let file = |name: &str| PathBuf::from(name);
        assert_eq!(shim("url", &file("a.js")), Some(IMPORT_URL));
        assert_eq!(shim("raw", &file("a.css")), Some(IMPORT_RAW));
        assert_eq!(shim("", &file("a.css")), Some(IMPORT_CSS));
        assert_eq!(shim("", &file("a.JSON")), Some(IMPORT_JSON));
        assert_eq!(shim("", &file("a.png")), Some(IMPORT_URL));
        assert_eq!(shim("", &file("a.woff2")), Some(IMPORT_URL));
        assert_eq!(shim("", &file("a.js")), None);
        assert_eq!(shim("", &file("a.txt")), None);
        assert_eq!(shim("other", &file("README")), None);
    }

    #[test]
    fn fnv32_1a_matches_the_reference_vectors() {
        assert_eq!(fnv32_1a(b""), 2_166_136_261);
        assert_eq!(fnv32_1a(b"a"), 0xe40c_292c);
        assert_eq!(fnv32_1a(b"foobar"), 0xbf9c_f968);
    }
}
