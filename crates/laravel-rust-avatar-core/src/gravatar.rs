//! Gravatar URL generation matching `Avatar::toGravatar` with safe RFC 3986 query encoding.

use std::cmp::Ordering;
use std::fmt::Write as _;

use crate::font::sha256_hex;

/// PHP's default `trim()` character set: space, tab, LF, CR, NUL, vertical tab.
const PHP_TRIM_CHARS: &[char] = &[' ', '\t', '\n', '\r', '\0', '\x0B'];
/// The characters PHP's numeric strings may start or end with.
const PHP_HORIZONTAL_WHITESPACE: &[char] = &[' ', '\t', '\n', '\r', '\x0B', '\x0C'];

pub(crate) fn gravatar_url<I, K, V>(name: &str, width: u32, params: I) -> String
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let normalized = name.trim_matches(PHP_TRIM_CHARS).to_ascii_lowercase();
    let hash = sha256_hex(normalized.as_bytes());

    // One entry per key, like a PHP array: a parameter replaces the width's `s`, and a later
    // value replaces an earlier one for the same key.
    let mut attributes: Vec<(String, String)> = Vec::new();
    if width > 0 {
        attributes.push(("s".to_owned(), width.to_string()));
    }
    for (key, value) in params {
        let entry = (key.as_ref().to_owned(), value.as_ref().to_owned());
        match attributes.iter_mut().find(|(k, _)| *k == entry.0) {
            Some((_, slot)) => *slot = entry.1,
            None => attributes.push(entry),
        }
    }
    // A stable insertion sort gives PHP's `ksort()` order. Its comparisons can contradict each
    // other (a numeric key, a non-numeric one and a third key), and the standard sort panics on
    // that, where this one still gives a stable order.
    for i in 1..attributes.len() {
        let mut j = i;
        while j > 0 && compare_keys(&attributes[j - 1].0, &attributes[j].0) == Ordering::Greater {
            attributes.swap(j - 1, j);
            j -= 1;
        }
    }

    let mut url = format!("https://www.gravatar.com/avatar/{hash}");
    if !attributes.is_empty() {
        url.push('?');
        let mut first = true;
        for (key, value) in attributes {
            if !first {
                url.push('&');
            }
            first = false;
            percent_encode_rfc3986(&key, &mut url);
            url.push('=');
            percent_encode_rfc3986(&value, &mut url);
        }
    }
    url
}

/// One comparison of PHP's `ksort()`: two numeric keys compare as numbers (integers up to
/// `i64::MAX` exactly), two numbers too large for a float compare as strings, and any other pair
/// as strings.
///
/// These comparisons can contradict each other (a numeric key, a non-numeric one and a third
/// key), and PHP's answer for such a set then depends on its sort algorithm. The port keeps the
/// order a stable insertion sort gives, so its URL can differ from PHP's for those key sets.
fn compare_keys(a: &str, b: &str) -> Ordering {
    match (php_number(a), php_number(b)) {
        (Some(PhpNumber::Int(x)), Some(PhpNumber::Int(y))) => x.cmp(&y),
        (Some(x), Some(y)) if x.as_f64().is_infinite() && y.as_f64().is_infinite() => {
            a.as_bytes().cmp(b.as_bytes())
        }
        (Some(x), Some(y)) => x.as_f64().partial_cmp(&y.as_f64()).unwrap_or(Ordering::Equal),
        _ => a.as_bytes().cmp(b.as_bytes()),
    }
}

enum PhpNumber {
    Int(i64),
    Float(f64),
}

impl PhpNumber {
    fn as_f64(&self) -> f64 {
        match self {
            Self::Int(value) => *value as f64,
            Self::Float(value) => *value,
        }
    }
}

/// Parses a PHP numeric string: optional whitespace, a sign, digits with an optional fraction
/// and exponent, and optional whitespace.
fn php_number(input: &str) -> Option<PhpNumber> {
    let text = input.trim_matches(PHP_HORIZONTAL_WHITESPACE);
    if text.is_empty()
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte))
    {
        return None;
    }
    if let Ok(int) = text.parse::<i64>() {
        return Some(PhpNumber::Int(int));
    }
    text.parse::<f64>().ok().map(PhpNumber::Float)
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
