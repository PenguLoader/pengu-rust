//! Userinfo out of text. The main page's URL carries the password of the
//! client's own API, `https://riot:<password>@127.0.0.1:<port>/`, which no
//! title the core shows and no line it logs may hold.

/// `text` with the user and password left out of each URL in it: whatever
/// stands before an `@` between `://` and the end of the host.
pub(crate) fn without_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let end = after
            .find(|c: char| matches!(c, '/' | '?' | '#' | '"' | '\'') || c.is_whitespace())
            .unwrap_or(after.len());
        let (authority, tail) = after.split_at(end);
        out.push_str(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        rest = tail;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_shows_no_password() {
        assert_eq!(
            without_userinfo("https://riot:s3cret@127.0.0.1:51234/index.html"),
            "https://127.0.0.1:51234/index.html"
        );
        assert_eq!(
            without_userinfo("https://user@host/?q=@a#b@c"),
            "https://host/?q=@a#b@c"
        );
        assert_eq!(
            without_userinfo("https://plugins/a@b.js"),
            "https://plugins/a@b.js"
        );
        assert_eq!(without_userinfo("about:blank"), "about:blank");
    }

    #[test]
    fn each_url_in_a_text_shows_none() {
        assert_eq!(
            without_userinfo(
                "TypeError: at https://riot:pw@127.0.0.1:1/a.js and 'wss://u:p@h' then https://riot:x@h"
            ),
            "TypeError: at https://127.0.0.1:1/a.js and 'wss://h' then https://h"
        );
        // Side by side, as in a list printed in an error: a quote ends each.
        assert_eq!(
            without_userinfo("['wss://u:p@h','https://a:b@c']"),
            "['wss://h','https://c']"
        );
        assert_eq!(without_userinfo("no URL @ all"), "no URL @ all");
    }
}
