//! RFC 7233 `Range` headers: what a media element asks of a plugin's file.
//! One byte range, or the whole entity; a set of several would need a
//! multipart body, which nothing in the client asks for.

use std::ffi::c_int;
use std::ops::Range;

/// What a response serves of an entity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    /// 200, 206 or 416.
    pub(crate) status: c_int,
    /// The bytes served.
    pub(crate) body: Range<u64>,
    /// `Content-Range`, for a 206 or a 416.
    pub(crate) content_range: Option<String>,
}

/// What to serve of an entity of `total` bytes, for a request whose `Range`
/// header is `header`.
pub(crate) fn answer(header: Option<&str>, total: u64) -> Answer {
    match header.map_or(ByteRange::Ignore, |header| parse(header, total)) {
        ByteRange::Ignore => Answer {
            status: 200,
            body: 0..total,
            content_range: None,
        },
        // The length, so the client learns what it can ask (RFC 7233 4.4).
        ByteRange::Unsatisfiable => Answer {
            status: 416,
            body: 0..0,
            content_range: Some(format!("bytes */{total}")),
        },
        ByteRange::Satisfiable { start, end } => Answer {
            status: 206,
            body: start..end + 1,
            content_range: Some(format!("bytes {start}-{end}/{total}")),
        },
    }
}

/// What a `Range` header asks of an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ByteRange {
    /// Nothing to act on: another unit, a malformed range, or a set of
    /// several. The whole entity is served, as RFC 7233 3.1 allows.
    Ignore,
    /// Well formed, but nothing in it overlaps the entity: a 416.
    Unsatisfiable,
    /// Bytes `start` to `end`, both inclusive and inside the entity.
    Satisfiable { start: u64, end: u64 },
}

/// What `header` asks of an entity of `total` bytes.
///
/// Read as Chromium reads it, whitespace around the unit and empty list
/// elements allowed: CEF parses the header too, and skips to the start of
/// the range it finds before it asks for the response.
fn parse(header: &str, total: u64) -> ByteRange {
    let Some((unit, set)) = header.split_once('=') else {
        return ByteRange::Ignore;
    };
    if !ows(unit).eq_ignore_ascii_case("bytes") {
        return ByteRange::Ignore;
    }
    let mut specs = set.split(',').map(ows).filter(|spec| !spec.is_empty());
    let (Some(spec), None) = (specs.next(), specs.next()) else {
        return ByteRange::Ignore;
    };
    let Some((first, last)) = spec.split_once('-') else {
        return ByteRange::Ignore;
    };
    let (first, last) = (ows(first), ows(last));

    if first.is_empty() {
        // `bytes=-N`: the final N bytes.
        let Some(count) = number(last) else {
            return ByteRange::Ignore;
        };
        if count == 0 || total == 0 {
            return ByteRange::Unsatisfiable;
        }
        return ByteRange::Satisfiable {
            start: total.saturating_sub(count),
            end: total - 1,
        };
    }

    let Some(start) = number(first) else {
        return ByteRange::Ignore;
    };
    // `bytes=N-` runs to the end; an end before the start makes the range
    // invalid rather than unsatisfiable (RFC 7233 2.1).
    let end = if last.is_empty() {
        None
    } else {
        match number(last) {
            Some(end) if end >= start => Some(end),
            _ => return ByteRange::Ignore,
        }
    };
    if total == 0 || start >= total {
        return ByteRange::Unsatisfiable;
    }
    let last_byte = total - 1;
    ByteRange::Satisfiable {
        start,
        end: end.map_or(last_byte, |end| end.min(last_byte)),
    }
}

/// A run of decimal digits short enough never to overflow.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || text.len() > 18 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `text` without the optional whitespace (RFC 7230 OWS) around it.
fn ows(text: &str) -> &str {
    text.trim_matches([' ', '\t'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(start: u64, end: u64) -> ByteRange {
        ByteRange::Satisfiable { start, end }
    }

    #[test]
    fn byte_ranges_that_resolve_to_a_window() {
        assert_eq!(parse("bytes=0-99", 1000), window(0, 99));
        assert_eq!(parse("bytes=500-", 1000), window(500, 999));
        // The first byte, not the whole entity.
        assert_eq!(parse("bytes=0-0", 1000), window(0, 0));
        assert_eq!(parse("bytes=999-999", 1000), window(999, 999));
        assert_eq!(parse("bytes=-500", 1000), window(500, 999));
        assert_eq!(parse("bytes=-2000", 1000), window(0, 999));
        assert_eq!(parse("bytes=500-99999", 1000), window(500, 999));
        assert_eq!(parse("BYTES=0-9", 1000), window(0, 9));
        assert_eq!(parse("bytes= 0 - 99 ", 1000), window(0, 99));
        // As Chromium reads them.
        assert_eq!(parse(" Bytes =0-99", 1000), window(0, 99));
        assert_eq!(parse("bytes=0-99, ,", 1000), window(0, 99));
    }

    #[test]
    fn byte_ranges_that_are_well_formed_but_unsatisfiable() {
        assert_eq!(parse("bytes=1000-", 1000), ByteRange::Unsatisfiable);
        assert_eq!(parse("bytes=5000-6000", 1000), ByteRange::Unsatisfiable);
        assert_eq!(parse("bytes=-0", 1000), ByteRange::Unsatisfiable);
        assert_eq!(parse("bytes=0-", 0), ByteRange::Unsatisfiable);
        assert_eq!(parse("bytes=-1", 0), ByteRange::Unsatisfiable);
    }

    #[test]
    fn headers_that_are_ignored_in_favour_of_the_whole_entity() {
        for header in [
            "ab",
            "x",
            "",
            "bytes=",
            "bytes=,",
            "items=0-99",
            "bytes 0-99",
            "bytes=0-99,200-299",
            "bytes=99-0",
            "bytes=abc-1",
            "bytes=0-xyz",
            "bytes=--1",
            "bytes=12",
            "bytes=99999999999999999999-",
            "bytes=0-99999999999999999999",
            "bytes=é-1",
        ] {
            assert_eq!(parse(header, 1000), ByteRange::Ignore, "{header:?}");
        }
        // An invalid range is ignored even where the entity is empty.
        assert_eq!(parse("bytes=99-0", 0), ByteRange::Ignore);
    }

    #[test]
    fn each_kind_of_range_answers_with_its_status_body_and_content_range() {
        assert_eq!(
            answer(None, 1000),
            Answer {
                status: 200,
                body: 0..1000,
                content_range: None
            }
        );
        assert_eq!(
            answer(Some("bytes=0-99"), 1000),
            Answer {
                status: 206,
                body: 0..100,
                content_range: Some("bytes 0-99/1000".to_owned())
            }
        );
        assert_eq!(
            answer(Some("bytes=-1"), 1000),
            Answer {
                status: 206,
                body: 999..1000,
                content_range: Some("bytes 999-999/1000".to_owned())
            }
        );
        assert_eq!(
            answer(Some("bytes=5000-"), 1000),
            Answer {
                status: 416,
                body: 0..0,
                content_range: Some("bytes */1000".to_owned())
            }
        );
        assert_eq!(answer(Some("bytes=0-1,5-6"), 1000).status, 200);
    }
}
