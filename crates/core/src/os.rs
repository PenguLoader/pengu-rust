//! Which Windows this is, read as the C++ core read it: from
//! `RtlGetVersion`, which no compatibility shim alters, where
//! `GetVersionEx` reports what the client's manifest asks for.

use std::fmt;
use std::sync::OnceLock;

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

/// A Windows version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) major: u32,
    pub(crate) minor: u32,
    pub(crate) build: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.build)
    }
}

/// This Windows's version, read once. Zeros where it cannot be read.
pub(crate) fn version() -> Version {
    static VERSION: OnceLock<Version> = OnceLock::new();
    *VERSION.get_or_init(|| {
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: u32::try_from(size_of::<OSVERSIONINFOW>()).unwrap_or(0),
            ..OSVERSIONINFOW::default()
        };
        // SAFETY: a structure of the size it states, which the call fills.
        if unsafe { RtlGetVersion(&mut info) } != 0 {
            return Version::default();
        }
        Version {
            major: info.dwMajorVersion,
            minor: info.dwMinorVersion,
            build: info.dwBuildNumber,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_reads_as_major_minor_build() {
        let version = Version {
            major: 10,
            minor: 0,
            build: 26100,
        };
        assert_eq!(version.to_string(), "10.0.26100");
    }

    /// Every Windows the client runs on, and CI's, is 10 or 11, both of
    /// which report major version 10.
    #[test]
    fn this_windows_reports_10_with_a_build() {
        let version = version();
        assert_eq!(version.major, 10);
        assert!(version.build >= 10240, "{version}");
    }
}
