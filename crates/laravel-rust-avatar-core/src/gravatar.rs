//! Gravatar URL generation matching `Avatar::toGravatar` with safe RFC 3986 query encoding.

use std::cmp::Ordering;
use std::fmt::Write as _;

use crate::config::RenderLimits;
use crate::error::{Error, Limit};
use crate::font::sha256_hex;

/// PHP's default `trim()` character set: space, tab, LF, CR, NUL, vertical tab.
const PHP_TRIM_CHARS: &[char] = &[' ', '\t', '\n', '\r', '\0', '\x0B'];
/// The characters PHP's numeric strings may start or end with.
const PHP_HORIZONTAL_WHITESPACE: &[char] = &[' ', '\t', '\n', '\r', '\x0B', '\x0C'];

/// Builds the Gravatar URL of `name` with `params`, as PHP's `Avatar::toGravatar($param)` does.
///
/// The parameters are sorted as PHP's `ksort()` sorts them and percent-encoded. They stay within
/// `limits`: sorting is work that grows with the square of the count, so there are at most
/// [`RenderLimits::max_gravatar_params`] of them, together at most
/// [`RenderLimits::max_gravatar_bytes`] bytes long.
///
/// # Errors
///
/// Returns [`Error::LimitExceeded`] when the parameters exceed either limit. Nothing is
/// materialized beyond the limit first.
pub(crate) fn gravatar_url<I, K, V>(
    name: &str,
    width: u32,
    limits: &RenderLimits,
    params: I,
) -> Result<String, Error>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    // One entry per key, like a PHP array: a parameter replaces the width's `s`, and a later
    // value replaces an earlier one for the same key.
    let mut attributes: Vec<(String, String)> = Vec::new();
    let mut bytes = 0usize;
    if width > 0 {
        let value = width.to_string();
        bytes = 1 + value.len();
        attributes.push(("s".to_owned(), value));
    }
    for (key, value) in params {
        let (key, value) = (key.as_ref(), value.as_ref());
        let replaced = attributes.iter().position(|(k, _)| k == key);
        if replaced.is_none() && attributes.len() >= limits.max_gravatar_params {
            return Err(Error::LimitExceeded {
                limit: Limit::GravatarParams,
                actual: attributes.len() as u64 + 1,
                max: limits.max_gravatar_params as u64,
            });
        }
        let previous = replaced.map_or(0, |at| attributes[at].1.len());
        let total = bytes - previous + key.len() + value.len();
        if total > limits.max_gravatar_bytes {
            return Err(Error::LimitExceeded {
                limit: Limit::GravatarBytes,
                actual: total as u64,
                max: limits.max_gravatar_bytes as u64,
            });
        }
        bytes = total;
        let entry = (key.to_owned(), value.to_owned());
        match replaced {
            Some(at) => attributes[at].1 = entry.1,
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

    Ok(render(name, attributes))
}

/// The URL of `name`'s Gravatar with no parameters but the width's `s`.
pub(crate) fn plain_gravatar_url(name: &str, width: u32) -> String {
    let attributes = if width > 0 {
        vec![("s".to_owned(), width.to_string())]
    } else {
        Vec::new()
    };
    render(name, attributes)
}

/// The URL for the sorted `attributes`, with the hash of the trimmed, ASCII-lowercased name.
fn render(name: &str, attributes: Vec<(String, String)>) -> String {
    let normalized = name.trim_matches(PHP_TRIM_CHARS).to_ascii_lowercase();
    let hash = sha256_hex(normalized.as_bytes());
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

/// One comparison of PHP's `ksort()`: two numeric keys compare as numbers, integers exactly
/// (those beyond `i64` by their digits), and any other pair as strings. Two numbers too large
/// for a float compare as strings when they have the same sign, and as numbers otherwise.
///
/// These comparisons can contradict each other (a numeric key, a non-numeric one and a third
/// key), and PHP's answer for such a set then depends on its sort algorithm. The port keeps the
/// order a stable insertion sort gives, so its URL can differ from PHP's for those key sets.
fn compare_keys(a: &str, b: &str) -> Ordering {
    match (php_number(a), php_number(b)) {
        (Some(x), Some(y)) => x.compare(&y).unwrap_or_else(|| a.as_bytes().cmp(b.as_bytes())),
        _ => a.as_bytes().cmp(b.as_bytes()),
    }
}

#[derive(Clone, Copy)]
enum PhpNumber<'a> {
    Int(i64),
    /// An integer too large for `i64`: its sign and digits without leading zeros.
    BigInt {
        negative: bool,
        digits: &'a str,
    },
    Float(f64),
}

impl PhpNumber<'_> {
    fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Int(x), Self::Int(y)) => Some(x.cmp(y)),
            (Self::BigInt { .. }, _) | (_, Self::BigInt { .. }) => {
                // PHP compares integers exactly, however long, and an integer with a fraction or
                // exponent as a float.
                match (self.big_int(), other.big_int()) {
                    (Some(x), Some(y)) => Some(compare_integers(x, y)),
                    _ => self.as_f64().partial_cmp(&other.as_f64()),
                }
            }
            (Self::Float(x), Self::Float(y)) if x.is_infinite() && y.is_infinite() => {
                if x.is_sign_negative() == y.is_sign_negative() {
                    None
                } else {
                    x.partial_cmp(y)
                }
            }
            _ => self.as_f64().partial_cmp(&other.as_f64()),
        }
    }

    fn big_int(&self) -> Option<(bool, String)> {
        match *self {
            Self::Int(value) => Some((value < 0, value.unsigned_abs().to_string())),
            Self::BigInt { negative, digits } => Some((negative, digits.to_owned())),
            Self::Float(_) => None,
        }
    }

    fn as_f64(&self) -> f64 {
        match *self {
            Self::Int(value) => value as f64,
            Self::BigInt { negative, digits } => {
                let magnitude = digits
                    .bytes()
                    .fold(0.0f64, |value, digit| value * 10.0 + f64::from(digit - b'0'));
                if negative { -magnitude } else { magnitude }
            }
            Self::Float(value) => value,
        }
    }
}

/// Orders two integers given as a sign and digits without leading zeros.
fn compare_integers(x: (bool, String), y: (bool, String)) -> Ordering {
    let magnitude = x.1.len().cmp(&y.1.len()).then_with(|| x.1.cmp(&y.1));
    match (x.0, y.0) {
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
        (negative, _) => {
            if negative {
                magnitude.reverse()
            } else {
                magnitude
            }
        }
    }
}

/// Parses a PHP numeric string: optional whitespace, a sign, digits with an optional fraction
/// and exponent, and optional whitespace.
fn php_number(input: &str) -> Option<PhpNumber<'_>> {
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
    if !text.contains(['.', 'e', 'E']) {
        let (negative, digits) = match text.as_bytes()[0] {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let digits = digits.trim_start_matches('0');
        // Only digits make an integer; `9-` passes the character filter and is no number.
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(PhpNumber::BigInt { negative, digits });
        }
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

#[cfg(test)]
mod tests {
    use super::{compare_keys, gravatar_url, php_number};
    use crate::config::RenderLimits;
    use crate::error::{Error, Limit};
    use std::cmp::Ordering;

    fn url(params: &[(&str, &str)]) -> String {
        gravatar_url("x", 100, &RenderLimits::default(), params.iter().copied()).unwrap()
    }

    #[test]
    fn parameters_beyond_the_budget_are_refused() {
        let few = RenderLimits {
            max_gravatar_params: 2,
            ..RenderLimits::default()
        };
        let error = gravatar_url("x", 100, &few, [("d", "a"), ("r", "b"), ("f", "c")]).unwrap_err();
        assert!(
            matches!(
                error,
                Error::LimitExceeded {
                    limit: Limit::GravatarParams,
                    actual: 3,
                    max: 2
                }
            ),
            "{error}"
        );
        // The width's `s` counts, and a repeated key doesn't.
        assert!(gravatar_url("x", 100, &few, [("d", "a"), ("d", "b")]).is_ok());
        assert!(gravatar_url("x", 100, &few, [("d", "a"), ("r", "b")]).is_err());

        // `s`, its value, `d` and `abcdef` are eleven bytes together.
        let small = RenderLimits {
            max_gravatar_bytes: 8,
            ..RenderLimits::default()
        };
        let error = gravatar_url("x", 100, &small, [("d", "abcdef"), ("r", "z")]).unwrap_err();
        assert!(
            matches!(
                error,
                Error::LimitExceeded {
                    limit: Limit::GravatarBytes,
                    actual: 11,
                    max: 8
                }
            ),
            "{error}"
        );
        // A value that replaces a longer one frees its bytes.
        let small = RenderLimits {
            max_gravatar_bytes: 9,
            ..RenderLimits::default()
        };
        assert!(gravatar_url("x", 100, &small, [("d", "abcd"), ("d", "y"), ("r", "z")]).is_ok());
        assert!(gravatar_url("x", 100, &small, [("d", "abcd"), ("r", "z")]).is_err());
    }

    #[test]
    fn keys_compare_like_ksort() {
        let cases: [(&str, &str, Ordering); 9] = [
            ("10", "9", Ordering::Greater),
            ("08", "9", Ordering::Less),
            ("1e9999", "2e9999", Ordering::Less),
            ("10e9999", "2e9999", Ordering::Less),
            ("+1e9999", "-1e9999", Ordering::Greater),
            ("-1e9999", "1e9999", Ordering::Less),
            ("9223372036854775808", "9223372036854775809", Ordering::Less),
            ("-9223372036854775809", "-9223372036854775808", Ordering::Less),
            ("9223372036854775807", "9223372036854775808", Ordering::Less),
        ];
        for (a, b, expected) in cases {
            assert_eq!(compare_keys(a, b), expected, "{a} <=> {b}");
            assert_eq!(compare_keys(b, a), expected.reverse(), "{b} <=> {a}");
        }
        assert!(matches!(php_number("1e5"), Some(super::PhpNumber::Float(_))));
        assert!(php_number("1e").is_none());
        assert!(php_number("0x1A").is_none());
        for not_a_number in ["9-", "1-2", "-", "+", "9+"] {
            assert!(php_number(not_a_number).is_none(), "{not_a_number}");
            // What is no number compares as a string.
            assert_eq!(
                compare_keys(not_a_number, "9"),
                not_a_number.as_bytes().cmp(b"9"),
                "{not_a_number}"
            );
        }
    }

    #[test]
    fn values_are_percent_encoded() {
        assert_eq!(
            url(&[("d", "https://example.com/fallback.png?a=1&b=2")]),
            "https://www.gravatar.com/avatar/2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881?d=https%3A%2F%2Fexample.com%2Ffallback.png%3Fa%3D1%26b%3D2&s=100"
        );
    }
}
