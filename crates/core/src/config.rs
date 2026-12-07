//! The `config` file: an ini of `key = value` lines that the user edits.
//!
//! It is read from the data root, `%LOCALAPPDATA%\.pengu`, when that holds a
//! `config`, and otherwise from the folder of `core.dll`, where an install
//! of v1.1.6 kept its data. It is read once, at the first option asked for,
//! and a value it lacks or cannot parse takes its default.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What the core reads from the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    /// Where plugins are, `plugins` in the data root unless set.
    pub(crate) plugins_dir: PathBuf,
    /// The plugins turned off: hex-hashed paths, split by commas.
    pub(crate) disabled_plugins: String,
    pub(crate) options: Options,
}

/// The switches, each with its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) use_hotkeys: bool,
    pub(crate) optimized_client: bool,
    pub(crate) super_potato: bool,
    pub(crate) silent_mode: bool,
    pub(crate) insecure_mode: bool,
    pub(crate) use_devtools: bool,
    pub(crate) use_proxy: bool,
    pub(crate) auto_update_check: bool,
    pub(crate) use_transparency: bool,
    pub(crate) use_decorations: bool,
    /// Off by default: Pengu leaves the client's own debug.log alone.
    pub(crate) no_logging: bool,
    /// The port of CEF's remote debugging, off at 0. Undocumented.
    pub(crate) debug_port: i32,
}

impl Config {
    /// The configuration `text` holds, for a data root at `root`. A key
    /// given twice takes its last value. A byte-order mark, which Notepad
    /// may save, is not part of the first key.
    pub(crate) fn parse(text: &str, root: &Path) -> Self {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let values: HashMap<&str, &str> = text.lines().filter_map(parse::ini_line).collect();
        let flag = |key: &str, fallback: bool| {
            values
                .get(key)
                .map_or(fallback, |value| parse::as_bool(value, fallback))
        };
        let options = Options {
            use_hotkeys: flag("use_hotkeys", true),
            optimized_client: flag("optimized_client", true),
            super_potato: flag("super_potato", false),
            silent_mode: flag("silent_mode", false),
            insecure_mode: flag("insecure_mode", false),
            use_devtools: flag("use_devtools", false),
            use_proxy: flag("use_proxy", false),
            auto_update_check: flag("auto_update_check", true),
            use_transparency: flag("use_transparency", true),
            use_decorations: flag("use_decorations", true),
            no_logging: flag("no_logging", false),
            debug_port: values
                .get("debug_port")
                .map_or(0, |value| parse::as_int(value, 0)),
        };
        let plugins_dir = match values.get("plugins_dir") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => root.join("plugins"),
        };
        Self {
            plugins_dir,
            disabled_plugins: values
                .get("disabled_plugins")
                .copied()
                .unwrap_or_default()
                .to_owned(),
            options,
        }
    }
}

/// The configuration, read from the data root once.
#[cfg(windows)]
pub(crate) fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let root = data_root();
        let file = root.join("config");
        // A missing file is the defaults; one that cannot be read is too,
        // and says so.
        let text = match std::fs::read(&file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                pengu_common::log_warn!(
                    "config: unreadable, the defaults apply, path={}, error={error}",
                    file.display()
                );
                String::new()
            }
        };
        Config::parse(&text, root)
    })
}

/// Where Pengu's data is: `%LOCALAPPDATA%\.pengu` when it holds a `config`,
/// else the folder of `core.dll`. Resolved once.
#[cfg(windows)]
pub(crate) fn data_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let known = std::env::var_os("LOCALAPPDATA")
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join(".pengu"));
        let module = crate::module::this_path()
            .map(|path| path.strip_suffix(&[0]).unwrap_or(path))
            .and_then(|path| {
                use std::os::windows::ffi::OsStringExt;
                PathBuf::from(std::ffi::OsString::from_wide(path))
                    .parent()
                    .map(Path::to_path_buf)
            });
        choose_root(known, module, |dir| dir.join("config").exists())
    })
}

/// The data root, given the known one, the module's folder, and how to tell
/// whether a folder holds a `config`.
fn choose_root(
    known: Option<PathBuf>,
    module: Option<PathBuf>,
    has_config: impl Fn(&Path) -> bool,
) -> PathBuf {
    match known {
        Some(known) if has_config(&known) => known,
        _ => module.unwrap_or_default(),
    }
}

/// The datastore's file, in the data root.
#[cfg(windows)]
pub(crate) fn datastore_path() -> PathBuf {
    data_root().join("datastore")
}

/// Parsing the file, with nothing to read or cache: ported from the C++
/// core's `config_parse.h`, whose tests come with it.
pub(crate) mod parse {
    /// `text` without the spaces, tabs, CRs and LFs around it. Only those:
    /// a CR is what a CRLF line keeps after the split.
    pub(crate) fn trim(text: &str) -> &str {
        text.trim_matches([' ', '\t', '\r', '\n'])
    }

    /// The key and value of one line, both trimmed. `None` for a line that
    /// assigns nothing: blank, a `;` or `#` comment, a `[section]`, or no
    /// `=`. Sections are only for the reader; keys are unique across them.
    pub(crate) fn ini_line(line: &str) -> Option<(&str, &str)> {
        let line = trim(line);
        if line.is_empty() || line.starts_with([';', '#']) {
            return None;
        }
        if line.starts_with('[') && line.ends_with(']') {
            return None;
        }
        let (key, value) = line.split_once('=')?;
        let key = trim(key);
        (!key.is_empty()).then(|| (key, trim(value)))
    }

    /// A switch: 1, true or yes, 0, false or no, case aside. Anything else
    /// takes the fallback rather than a guess.
    pub(crate) fn as_bool(value: &str, fallback: bool) -> bool {
        let is = |word: &str| value.eq_ignore_ascii_case(word);
        if value == "1" || is("true") || is("yes") {
            true
        } else if value == "0" || is("false") || is("no") {
            false
        } else {
            fallback
        }
    }

    /// A number, read as the C++ core's `std::stoi` did: a sign and the
    /// digits that lead, the rest ignored. Without digits, or out of range,
    /// it takes the fallback.
    pub(crate) fn as_int(value: &str, fallback: i32) -> i32 {
        let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
        let digits = unsigned
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(unsigned.len());
        let sign = value.len() - unsigned.len();
        value
            .get(..sign + digits)
            .filter(|_| digits > 0)
            .and_then(|number| number.parse().ok())
            .unwrap_or(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::parse::*;
    use super::*;

    #[test]
    fn trim_removes_surrounding_whitespace_including_cr() {
        assert_eq!(trim("  value  "), "value");
        assert_eq!(trim("\tvalue\t"), "value");
        assert_eq!(trim(""), "");
        assert_eq!(trim("   "), "");
        assert_eq!(trim("a b"), "a b");
        assert_eq!(trim("true\r"), "true");
        assert_eq!(trim("\r\ntrue\r\n"), "true");
        // Only those four: a no-break space is part of the value.
        assert_eq!(trim("\u{A0}x"), "\u{A0}x");
    }

    #[test]
    fn ini_lines_split_into_key_and_value() {
        assert_eq!(
            ini_line("use_devtools = true"),
            Some(("use_devtools", "true"))
        );
        assert_eq!(ini_line("debug_port=8888"), Some(("debug_port", "8888")));
        assert_eq!(
            ini_line("use_hotkeys = true\r"),
            Some(("use_hotkeys", "true"))
        );
        // An empty value is legal: plugins_dir uses it.
        assert_eq!(ini_line("plugins_dir ="), Some(("plugins_dir", "")));
        // Only the first = splits; later ones belong to the value.
        assert_eq!(
            ini_line(r"plugins_dir = C:\a=b\c"),
            Some(("plugins_dir", r"C:\a=b\c"))
        );
    }

    #[test]
    fn ini_lines_that_carry_no_assignment_are_skipped() {
        for line in [
            "",
            "   ",
            "; a comment",
            "# another comment",
            "   ; indented comment",
            "[client]",
            "  [app]  ",
            "no_equals_here",
            "= orphan value",
        ] {
            assert_eq!(ini_line(line), None, "{line:?}");
        }
    }

    #[test]
    fn bool_parsing_takes_the_hosts_forms() {
        for value in ["1", "true", "TRUE", "True", "yes", "YES"] {
            assert!(as_bool(value, false), "{value}");
        }
        for value in ["0", "false", "FALSE", "no", "NO"] {
            assert!(!as_bool(value, true), "{value}");
        }
        assert!(as_bool("", true));
        assert!(!as_bool("", false));
        assert!(as_bool("maybe", true));
        assert!(!as_bool("maybe", false));
        assert!(as_bool("2", true));
        assert!(!as_bool("truthy", false));
    }

    #[test]
    fn int_parsing_falls_back_instead_of_failing() {
        assert_eq!(as_int("8888", 0), 8888);
        assert_eq!(as_int("0", 5), 0);
        assert_eq!(as_int("-1", 5), -1);
        assert_eq!(as_int("+7", 5), 7);
        assert_eq!(as_int("123abc", 5), 123);
        assert_eq!(as_int("0x10", 5), 0);
        assert_eq!(as_int("", 7), 7);
        assert_eq!(as_int("abc", 7), 7);
        assert_eq!(as_int("-", 7), 7);
        assert_eq!(as_int("99999999999999999999", 7), 7);
    }

    #[test]
    fn an_empty_file_gives_every_default() {
        let root = Path::new(r"C:\Users\Name\AppData\Local\.pengu");
        let config = Config::parse("", root);
        assert_eq!(config.plugins_dir, root.join("plugins"));
        assert_eq!(config.disabled_plugins, "");
        assert_eq!(
            config.options,
            Options {
                use_hotkeys: true,
                optimized_client: true,
                super_potato: false,
                silent_mode: false,
                insecure_mode: false,
                use_devtools: false,
                use_proxy: false,
                auto_update_check: true,
                use_transparency: true,
                use_decorations: true,
                no_logging: false,
                debug_port: 0,
            }
        );
    }

    #[test]
    fn a_file_sets_what_it_names_and_leaves_the_rest() {
        let text = "\u{FEFF}use_devtools = true\r\n\
                    [core]\r\n\
                    ; silent_mode = true\r\n\
                    debug_port = 8888\r\n\
                    use_hotkeys = no\r\n\
                    use_hotkeys = yes\r\n\
                    super_potato = sometimes\r\n\
                    plugins_dir = D:\\plugins\r\n\
                    disabled_plugins = 1a2b,3c4d\r\n\
                    use_riotclient = true\r\n\
                    OptimizeClient = false\r\n";
        let config = Config::parse(text, Path::new(r"C:\data"));
        assert!(config.options.use_devtools);
        assert!(!config.options.silent_mode);
        assert_eq!(config.options.debug_port, 8888);
        // The last of two takes.
        assert!(config.options.use_hotkeys);
        // A value it cannot read takes the default.
        assert!(!config.options.super_potato);
        assert_eq!(config.plugins_dir, Path::new(r"D:\plugins"));
        assert_eq!(config.disabled_plugins, "1a2b,3c4d");
        // v1.1.6's keys are not read.
        assert!(config.options.optimized_client);
    }

    #[test]
    fn no_logging_is_read_and_use_logging_is_not() {
        let config = |text: &str| Config::parse(text, Path::new(r"C:\data")).options;
        assert!(config("no_logging = true").no_logging);
        // The key's earlier name, which never shipped.
        assert!(!config("use_logging = false").no_logging);
    }

    #[test]
    fn the_data_root_is_the_known_folder_only_when_it_holds_a_config() {
        let known = PathBuf::from(r"C:\Users\Name\AppData\Local\.pengu");
        let module = PathBuf::from(r"C:\Program Files\Pengu Loader");
        assert_eq!(
            choose_root(Some(known.clone()), Some(module.clone()), |_| true),
            known
        );
        assert_eq!(
            choose_root(Some(known.clone()), Some(module.clone()), |_| false),
            module
        );
        assert_eq!(choose_root(None, Some(module.clone()), |_| true), module);
        assert_eq!(choose_root(None, None, |_| true), PathBuf::new());
    }
}
