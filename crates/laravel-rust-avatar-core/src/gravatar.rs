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
    let mut from_caller = false;
    for (key, value) in params {
        from_caller = true;
        let (key, value) = (key.as_ref(), value.as_ref());
        let replaced = attributes.iter().position(|(k, _)| k == key);
        // An entry that is replaced gives back the bytes of its value; its key stays counted.
        let total = bytes - replaced.map_or(0, |at| attributes[at].1.len())
            + value.len()
            + if replaced.is_some() { 0 } else { key.len() };
        within_limits(limits, attributes.len() + usize::from(replaced.is_none()), total)?;
        bytes = total;
        let entry = (key.to_owned(), value.to_owned());
        match replaced {
            Some(at) => attributes[at].1 = entry.1,
            None => attributes.push(entry),
        }
    }
    // With nothing from the caller, the width's `s` is the whole set.
    if !from_caller {
        within_limits(limits, attributes.len(), bytes)?;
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

/// `Err` when `count` parameters of `bytes` together are past either Gravatar limit.
fn within_limits(limits: &RenderLimits, count: usize, bytes: usize) -> Result<(), Error> {
    if count > limits.max_gravatar_params {
        return Err(Error::LimitExceeded {
            limit: Limit::GravatarParams,
            actual: count as u64,
            max: limits.max_gravatar_params as u64,
        });
    }
    if bytes > limits.max_gravatar_bytes {
        return Err(Error::LimitExceeded {
            limit: Limit::GravatarBytes,
            actual: bytes as u64,
            max: limits.max_gravatar_bytes as u64,
        });
    }
    Ok(())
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

/// One comparison of PHP's `ksort()`. PHP reads a key as an integer array key (a canonical
/// integer within `i64`) or as a numeric string: whitespace, a sign, digits with an optional
/// fraction or exponent, and whitespace. Any other key is a plain string.
///
/// - Two integer array keys compare exactly.
/// - An integer array key and a numeric string compare as numbers: exactly when the string is
///   an integer that fits `i64` (`05`, ` 5`), as floats otherwise, because an integer too large
///   for `i64` is a double there.
/// - Two numeric strings compare as numbers, and an integer that overflows `i64` is beyond
///   every integer that fits.
/// - PHP compares the strings themselves for a plain string and anything else, for two
///   integers that overflowed `i64` to the same side and are equal as floats, and for two
///   numbers that are equal as floats and infinite. Other numbers that are equal as floats
///   keep their order.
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
enum PhpNumber {
    /// An integer array key: a canonical integer within `i64`.
    Int(i64),
    /// A numeric string.
    Text(Number),
}

/// A number read from a string key, as PHP's `is_numeric_string` reports it.
#[derive(Clone, Copy)]
enum Number {
    /// An integer that fits `i64`.
    Long(i64),
    /// An integer too large for `i64`, with the double PHP converts it to.
    Overflow { negative: bool, value: f64 },
    /// A number written with a fraction or an exponent.
    Double(f64),
}

impl PhpNumber {
    /// The order PHP gives, or `None` when PHP compares the strings.
    fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Int(x), Self::Int(y)) => Some(x.cmp(y)),
            (Self::Int(x), Self::Text(y)) => y.compare_long(*x).map(Ordering::reverse),
            (Self::Text(x), Self::Int(y)) => x.compare_long(*y),
            (Self::Text(x), Self::Text(y)) => x.compare_to(*y),
        }
    }
}

/// Where an integer too large for `i64` lies: beyond every integer that fits.
fn beyond(negative: bool) -> Ordering {
    if negative {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

impl Number {
    /// The order of a numeric string against an integer array key.
    fn compare_long(self, int: i64) -> Option<Ordering> {
        match self {
            Self::Long(value) => Some(value.cmp(&int)),
            _ => self.value().partial_cmp(&(int as f64)),
        }
    }

    /// The order of two numeric strings (`zendi_smart_strcmp`), or `None` when PHP compares
    /// the strings.
    fn compare_to(self, other: Self) -> Option<Ordering> {
        use Number::*;
        match (self, other) {
            (Long(x), Long(y)) => Some(x.cmp(&y)),
            (Overflow { negative, .. }, Long(_)) => Some(beyond(negative)),
            (Long(_), Overflow { negative, .. }) => Some(beyond(negative).reverse()),
            (Long(x), Double(y)) => (x as f64).partial_cmp(&y),
            (Double(x), Long(y)) => x.partial_cmp(&(y as f64)),
            // Two integers that overflowed to the same side and are equal as floats: the
            // comparison may have lost the difference.
            (
                Overflow {
                    negative: a,
                    value: x,
                },
                Overflow {
                    negative: b,
                    value: y,
                },
            ) => {
                if a == b && x == y {
                    None
                } else {
                    x.partial_cmp(&y)
                }
            }
            // Two numbers with a fraction or an exponent, or too many digits, that are equal
            // as floats and infinite.
            _ if self.value() == other.value() && self.value().is_infinite() => None,
            _ => self.value().partial_cmp(&other.value()),
        }
    }

    fn value(self) -> f64 {
        match self {
            Self::Long(value) => value as f64,
            Self::Overflow { value, .. } | Self::Double(value) => value,
        }
    }
}

/// Reads a key as PHP does: an integer array key, or a numeric string with the number in it.
/// `None` for a string that is no number.
fn php_number(input: &str) -> Option<PhpNumber> {
    let text = input.trim_matches(PHP_HORIZONTAL_WHITESPACE);
    if text.is_empty()
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte))
    {
        return None;
    }
    // PHP makes an integer array key of an integer with no whitespace around it, no `+` and
    // no leading zero.
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let canonical =
        text.len() == input.len() && !text.starts_with('+') && (digits == "0" || !digits.starts_with('0'));
    if let Some(int) = canonical.then(|| text.parse::<i64>().ok()).flatten() {
        return Some(PhpNumber::Int(int));
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let negative = text.starts_with('-');
    let integer = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    let significant = unsigned[..integer].trim_start_matches('0');
    let fraction_or_exponent = unsigned[integer..].starts_with(['.', 'e', 'E']);
    // PHP stops after 20 digits, or at 19 digits from `9223372036854775808` on, before it
    // looks at what follows, and calls the integer overflowed. It compares the 19 digits as a
    // C string, so whitespace after `-9223372036854775808` makes that overflow as well.
    let smallest = significant == "9223372036854775808";
    let trailing_whitespace = input.len() != input.trim_end_matches(PHP_HORIZONTAL_WHITESPACE).len();
    let overflows = significant.len() >= 20
        || (significant.len() == 19
            && !fraction_or_exponent
            && (significant > "9223372036854775808" || (smallest && (!negative || trailing_whitespace))));
    if !overflows && !fraction_or_exponent {
        return text
            .parse::<i64>()
            .ok()
            .map(|value| PhpNumber::Text(Number::Long(value)));
    }
    let value = text.parse::<f64>().ok()?;
    Some(PhpNumber::Text(if overflows {
        Number::Overflow { negative, value }
    } else {
        Number::Double(value)
    }))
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
        let cases: [(&str, &str, Ordering); 25] = [
            ("10", "9", Ordering::Greater),
            ("08", "9", Ordering::Less),
            // An integer key and a numeric string compare as numbers.
            (" 5", "5", Ordering::Equal),
            ("+5", "05", Ordering::Equal),
            ("1.5", "2", Ordering::Less),
            // Two numbers that are equal as floats and infinite: as strings.
            ("1e9999", "2e9999", Ordering::Less),
            ("10e9999", "2e9999", Ordering::Less),
            ("+1e9999", "-1e9999", Ordering::Greater),
            ("-1e9999", "1e9999", Ordering::Less),
            // Two integers that overflowed `i64` to the same side and are equal as floats:
            // as strings.
            ("9223372036854775808", "9223372036854775809", Ordering::Less),
            ("99999999999999999999", "100000000000000000000", Ordering::Greater),
            ("99999999999999999999", "99999999999999999999.0", Ordering::Less),
            ("10000000000000000000.0", "10000000000000000000e0", Ordering::Less),
            // An overflowed integer and one in exponent notation, an integer key and an
            // overflowed integer, and numbers equal as floats otherwise: they keep their order.
            ("1e20", "99999999999999999999", Ordering::Equal),
            ("-9223372036854775809", "-9223372036854775808", Ordering::Equal),
            ("9223372036854775807", "9223372036854775808", Ordering::Equal),
            ("-9223372036854775808", "-9223372036854775808 ", Ordering::Equal),
            ("9999999999999999999.0", "9999999999999999999", Ordering::Equal),
            ("1.0", "1.00", Ordering::Equal),
            ("-0", "0", Ordering::Equal),
            ("0.0", "-0.0", Ordering::Equal),
            // An integer string and an overflowed integer: the overflowed one is beyond.
            (" 9223372036854775807", "9223372036854775808", Ordering::Less),
            ("+9223372036854775808", " 9223372036854775807", Ordering::Greater),
            ("-9223372036854775809", " -9223372036854775808", Ordering::Less),
            ("-9223372036854775808 ", "-9223372036854775809", Ordering::Less),
        ];
        for (a, b, expected) in cases {
            assert_eq!(compare_keys(a, b), expected, "{a} <=> {b}");
            assert_eq!(compare_keys(b, a), expected.reverse(), "{b} <=> {a}");
        }
        // An overflowed integer and a number in exponent notation that are equal as floats
        // and infinite: as strings.
        let long = "9".repeat(310);
        assert_eq!(compare_keys(&long, "1e309"), Ordering::Greater);
        assert!(matches!(
            php_number("1e5"),
            Some(super::PhpNumber::Text(super::Number::Double(_)))
        ));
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

    #[test]
    fn the_widths_s_is_a_parameter() {
        const URL: &str = "https://www.gravatar.com/avatar/2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
        // With nothing from the caller, the width's `s` is the whole set.
        let none: [(&str, &str); 0] = [];
        let few = RenderLimits {
            max_gravatar_params: 0,
            ..RenderLimits::default()
        };
        let error = gravatar_url("x", 100, &few, none).unwrap_err();
        assert!(
            matches!(
                error,
                Error::LimitExceeded {
                    limit: Limit::GravatarParams,
                    actual: 1,
                    max: 0
                }
            ),
            "{error}"
        );
        let three = RenderLimits {
            max_gravatar_bytes: 3,
            ..RenderLimits::default()
        };
        let error = gravatar_url("x", 100, &three, none).unwrap_err();
        assert!(
            matches!(
                error,
                Error::LimitExceeded {
                    limit: Limit::GravatarBytes,
                    actual: 4,
                    max: 3
                }
            ),
            "{error}"
        );
        let four = RenderLimits {
            max_gravatar_bytes: 4,
            ..RenderLimits::default()
        };
        assert_eq!(
            gravatar_url("x", 100, &four, none).unwrap(),
            format!("{URL}?s=100")
        );
        // A caller's value that replaces it is charged for itself: `s` and `100` are four
        // bytes, and a shorter value fits where the width's didn't.
        assert_eq!(
            gravatar_url("x", 100, &four, [("s", "100")]).unwrap(),
            format!("{URL}?s=100")
        );
        let error = gravatar_url("x", 100, &three, [("s", "100")]).unwrap_err();
        assert!(
            matches!(
                error,
                Error::LimitExceeded {
                    limit: Limit::GravatarBytes,
                    actual: 4,
                    max: 3
                }
            ),
            "{error}"
        );
        assert_eq!(
            gravatar_url("x", 100, &three, [("s", "50")]).unwrap(),
            format!("{URL}?s=50")
        );
    }
}
