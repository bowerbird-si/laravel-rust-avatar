//! Gravatar URL generation matching `Avatar::toGravatar` with safe RFC 3986 query encoding.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::font::sha256_hex;

/// PHP's default `trim()` character set: space, tab, LF, CR, NUL, vertical tab.
const PHP_TRIM_CHARS: &[char] = &[' ', '\t', '\n', '\r', '\0', '\x0B'];

pub(crate) fn gravatar_url<I, K, V>(name: &str, width: u32, params: I) -> String
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let normalized = name.trim_matches(PHP_TRIM_CHARS).to_ascii_lowercase();
    let hash = sha256_hex(normalized.as_bytes());

    let mut map: BTreeMap<String, String> = BTreeMap::new();
    if width > 0 {
        map.insert("s".to_owned(), width.to_string());
    }
    for (k, v) in params {
        map.insert(k.as_ref().to_owned(), v.as_ref().to_owned());
    }

    let mut url = format!("https://www.gravatar.com/avatar/{hash}");
    if !map.is_empty() {
        url.push('?');
        let mut first = true;
        for (k, v) in map {
            if !first {
                url.push('&');
            }
            first = false;
            percent_encode_rfc3986(&k, &mut url);
            url.push('=');
            percent_encode_rfc3986(&v, &mut url);
        }
    }
    url
}

fn percent_encode_rfc3986(input: &str, out: &mut String) {
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
}
