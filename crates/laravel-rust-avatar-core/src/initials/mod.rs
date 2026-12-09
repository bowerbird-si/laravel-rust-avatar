//! Initials generation matching PHP `Laravolt\Avatar\Generator\DefaultGenerator`.

mod ascii_table;

use std::sync::LazyLock;

use ascii_table::ASCII_EN_MAP;

/// Options passed to [`InitialsGenerator::make`].
///
/// PHP equivalent: the trailing four arguments of
/// `GeneratorInterface::make(?string $name, int $length, bool $uppercase, bool $ascii, bool $rtl)`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitialsOptions {
    /// Maximum number of characters in the generated initials.
    pub length: u32,
    /// Whether to uppercase the resulting initials.
    pub uppercase: bool,
    /// Whether to transliterate non-ASCII characters with the `voku/portable-ascii` English rules.
    pub ascii: bool,
    /// Whether to reverse the resulting Unicode scalar values for RTL display.
    pub rtl: bool,
}

impl InitialsOptions {
    /// Creates options with the given `length` and all boolean flags disabled.
    #[must_use]
    pub const fn new(length: u32) -> Self {
        Self {
            length,
            uppercase: false,
            ascii: false,
            rtl: false,
        }
    }

    /// Sets `uppercase`.
    #[must_use]
    pub const fn uppercase(mut self, value: bool) -> Self {
        self.uppercase = value;
        self
    }

    /// Sets `ascii`.
    #[must_use]
    pub const fn ascii(mut self, value: bool) -> Self {
        self.ascii = value;
        self
    }

    /// Sets `rtl`.
    #[must_use]
    pub const fn rtl(mut self, value: bool) -> Self {
        self.rtl = value;
        self
    }
}

/// Generates initials from a name.
///
/// PHP equivalent: `Laravolt\Avatar\Generator\GeneratorInterface`.
pub trait InitialsGenerator: Send + Sync + 'static {
    /// Produces initials for `name` using `options`.
    fn make(&self, name: &str, options: &InitialsOptions) -> String;
}

impl<F> InitialsGenerator for F
where
    F: Fn(&str, &InitialsOptions) -> String + Send + Sync + 'static,
{
    fn make(&self, name: &str, options: &InitialsOptions) -> String {
        self(name, options)
    }
}

impl InitialsGenerator for std::sync::Arc<dyn InitialsGenerator> {
    fn make(&self, name: &str, options: &InitialsOptions) -> String {
        (**self).make(name, options)
    }
}

/// Uppercasing mode for [`DefaultGenerator`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Uppercase {
    /// ASCII-only uppercasing, matching PHP `strtoupper` (`école` → `éC`, `ßeta` → `ßE`).
    ///
    /// This is the default, so SVG output matches PHP byte for byte.
    #[default]
    Ascii,
    /// Full Unicode uppercasing (`école` → `ÉC`, `bāyu` → `BĀ`).
    Unicode,
}

/// Default initials generator matching PHP `Laravolt\Avatar\Generator\DefaultGenerator`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DefaultGenerator {
    uppercase_mode: Uppercase,
}

impl DefaultGenerator {
    /// Creates a `DefaultGenerator` with PHP-compatible [`Uppercase::Ascii`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            uppercase_mode: Uppercase::Ascii,
        }
    }

    /// Chooses ASCII-only (PHP-exact, the default) or full Unicode uppercasing for `uppercase = true`.
    #[must_use]
    pub const fn uppercase(mut self, mode: Uppercase) -> Self {
        self.uppercase_mode = mode;
        self
    }
}

impl InitialsGenerator for DefaultGenerator {
    /// 1. A valid email address keeps only its local part, with dots turned into spaces.
    /// 2. `ascii` transliterates to ASCII.
    /// 3. The name is split on single spaces. One word gives its first `length` characters; several
    ///    words give the first character of each of the first `length` words (an empty word counts).
    /// 4. `uppercase` uppercases, and `rtl` reverses the characters.
    fn make(&self, name: &str, options: &InitialsOptions) -> String {
        let mut prepared = if is_valid_php_email(name) {
            // PHP: str_replace('.', ' ', Str::before($name, '@')) cuts at the FIRST '@'.
            let before_at = name.split_once('@').map_or(name, |(before, _)| before);
            before_at.replace('.', " ")
        } else {
            name.to_owned()
        };

        if options.ascii {
            prepared = to_ascii_en(&prepared);
        }

        let length = options.length as usize;
        let words: Vec<&str> = prepared.split(' ').collect();
        let mut initial = if words.len() == 1 {
            words[0].chars().take(length).collect::<String>()
        } else {
            let mut out = String::new();
            for word in words.into_iter().take(length) {
                if let Some(ch) = word.chars().next() {
                    out.push(ch);
                }
            }
            out
        };

        if options.uppercase {
            initial = match self.uppercase_mode {
                Uppercase::Ascii => initial.to_ascii_uppercase(),
                Uppercase::Unicode => initial.to_uppercase(),
            };
        }

        if options.rtl {
            initial = initial.chars().rev().collect();
        }

        initial
    }
}

// ---------------------------------------------------------------------------------------------------------------
// PHP FILTER_VALIDATE_EMAIL, from observed behaviour (PHP 8.5, no flags)
// ---------------------------------------------------------------------------------------------------------------

/// Returns `true` when PHP's `FILTER_VALIDATE_EMAIL` accepts `input`.
///
/// The rules were derived from PHP's observed behaviour and are checked by differential testing:
/// at most 254 ASCII characters; a local part of at most 64 units made of dot-separated words, each
/// either "atext" (`!#$%&'*+-/=?^_`{|}~`, letters, digits) or a quoted string; and a domain of at
/// least two labels of at most 63 characters (an optional `xn--` prefix, alphanumerics and inner
/// hyphen runs), the last one starting with a letter, or an address literal (`[1.2.3.4]`,
/// `[IPv6:…]`).
pub(crate) fn is_valid_php_email(input: &str) -> bool {
    if input.is_empty() || input.len() > 254 || !input.is_ascii() {
        return false;
    }
    // Only a quoted string can contain '@', so the separator is the last '@'.
    let Some((local, domain)) = input.rsplit_once('@') else {
        return false;
    };
    let Some(local_units) = local_part_units(local) else {
        return false;
    };
    local_units + 1 + domain.len() <= 254 && is_valid_domain(domain)
}

/// PHP's atext: `!#$%&'*+-/=?^_`{|}~` plus ASCII letters and digits.
const fn is_atext(b: u8) -> bool {
    matches!(b, b'!' | b'#'..=b'\'' | b'*' | b'+' | b'-' | b'/'..=b'9' | b'=' | b'?' | b'A'..=b'Z' | b'^'..=b'~')
}

/// PHP's quoted-string character: controls `\x01-\x08`, `\x0B`, `\x0C`, `\x0E-\x1F`, `!`,
/// `\x23-\x5B`, `\x5D-\x7F` (anything printable except `"`, `\`, tab, LF and CR).
const fn is_qtext(b: u8) -> bool {
    matches!(b, 0x01..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f | 0x21 | 0x23..=0x5b | 0x5d..=0x7f)
}

/// Number of units in a valid local part (a character, or an escaped pair, counts as one), or
/// `None` when it is not `word ("." word)*` with `word = atext+ | quoted-string` or has more
/// than 64 units.
fn local_part_units(local: &str) -> Option<usize> {
    if local.is_empty() {
        return None;
    }
    let bytes = local.as_bytes();
    let mut units = 0;
    let mut i = 0;
    loop {
        if bytes[i] == b'"' {
            i += 1;
            loop {
                match bytes.get(i) {
                    None => return None,
                    Some(b'"') => {
                        i += 1;
                        break;
                    }
                    Some(b'\\') => match bytes.get(i + 1) {
                        Some(&next) if next <= 0x7f => {
                            i += 2;
                            units += 1;
                        }
                        _ => return None,
                    },
                    Some(&b) if is_qtext(b) => {
                        i += 1;
                        units += 1;
                    }
                    Some(_) => return None,
                }
            }
        } else {
            let start = i;
            while i < bytes.len() && is_atext(bytes[i]) {
                i += 1;
            }
            if i == start {
                return None;
            }
            units += i - start;
        }
        if units > 64 {
            return None;
        }
        if i == bytes.len() {
            return Some(units);
        }
        if bytes[i] != b'.' {
            return None;
        }
        i += 1;
        if i == bytes.len() {
            return None; // trailing dot
        }
    }
}

fn is_valid_domain(domain: &str) -> bool {
    if domain.starts_with('[') {
        return domain.len() >= 2
            && domain.ends_with(']')
            && is_valid_address_literal(&domain[1..domain.len() - 1]);
    }
    let labels: Vec<&str> = domain.split('.').collect();
    // A domain needs at least one label before its top-level label.
    let Some((top, parents)) = labels.split_last() else {
        return false;
    };
    let Some(first_parent) = parents.first() else {
        return false;
    };
    std::iter::once(*first_parent)
        .chain(parents.iter().skip(1).copied())
        .all(|label| label.len() <= 63 && is_valid_label(label))
        && top.len() <= 63
        && is_valid_top_level_label(top)
}

/// `(xn--)? [a-z0-9]+ (-+ [a-z0-9]+)*`, case-insensitive: starts and ends alphanumeric, hyphen
/// runs allowed in between.
fn is_valid_label(label: &str) -> bool {
    is_alnum_with_hyphen_runs(strip_prefix_ignore_case(label, "xn--").unwrap_or(label))
}

/// Top-level label: `[a-z][a-z0-9]*` or `xn--[a-z0-9]+`, then `(-+ [a-z0-9]+)*`.
fn is_valid_top_level_label(label: &str) -> bool {
    match label.as_bytes().first() {
        Some(first) if first.is_ascii_alphabetic() => is_alnum_with_hyphen_runs(label),
        _ => match strip_prefix_ignore_case(label, "xn--") {
            Some(body) => is_alnum_with_hyphen_runs(body),
            None => false,
        },
    }
}

fn is_alnum_with_hyphen_runs(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphanumeric()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

fn is_valid_address_literal(literal: &str) -> bool {
    match strip_prefix_ignore_case(literal, "IPv6:") {
        Some(v6) => is_valid_ipv6_literal(v6),
        None => is_valid_ipv4(literal),
    }
}

/// `a.b.c.d` with each octet `0..=255` and no leading zero.
fn is_valid_ipv4(s: &str) -> bool {
    let mut parts = s.split('.');
    (0..4).all(|_| parts.next().is_some_and(is_valid_octet)) && parts.next().is_none()
}

fn is_valid_octet(part: &str) -> bool {
    let bytes = part.as_bytes();
    match bytes.len() {
        1..=3 if bytes.iter().all(u8::is_ascii_digit) => {
            (bytes.len() == 1 || bytes[0] != b'0') && part.parse::<u16>().is_ok_and(|v| v <= 255)
        }
        _ => false,
    }
}

/// PHP accepts three IPv6 forms after `IPv6:` (a group has 1–4 hex digits):
/// eight groups; `L::R` with at most six groups on each side and at most six in total; and an
/// embedded IPv4 address after six groups (`g:g:g:g:g:g:1.2.3.4`) or after a compressed prefix
/// with at most four groups on each side of `::` and at most four in total.
fn is_valid_ipv6_literal(s: &str) -> bool {
    if is_hex_and_colons(s) {
        return match s.split_once("::") {
            None => ipv6_group_count(s) == Some(8),
            Some((left, right)) => compressed(left, right, 6, 6, 6) && !right.contains("::"),
        };
    }

    // Embedded IPv4: the text before the last ':' is the prefix.
    let Some((prefix, ipv4)) = s.rsplit_once(':') else {
        return false;
    };
    if !is_valid_ipv4(ipv4) || !is_hex_and_colons(prefix) {
        return false;
    }
    // `L::1.2.3.4` and `::1.2.3.4`: the last ':' is the second of `::`, so no groups on its right.
    if let Some(left) = prefix.strip_suffix(':') {
        return !left.contains("::") && compressed(left, "", 4, 4, 4);
    }
    match prefix.split_once("::") {
        Some((left, right)) => compressed(left, right, 4, 4, 4) && !right.contains("::"),
        None => ipv6_group_count(prefix) == Some(6),
    }
}

/// `L::R` with at most `max_left` groups left, `max_right` right and `max_total` in total.
fn compressed(left: &str, right: &str, max_left: usize, max_right: usize, max_total: usize) -> bool {
    matches!((ipv6_group_count(left), ipv6_group_count(right)), (Some(l), Some(r)) if l <= max_left && r <= max_right && l + r <= max_total)
}

fn is_hex_and_colons(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit() || b == b':')
}

/// Number of 1–4 digit hex groups in a `:`-separated list, or `None` when a group is malformed.
fn ipv6_group_count(s: &str) -> Option<usize> {
    if s.is_empty() {
        return Some(0);
    }
    let mut count = 0;
    for group in s.split(':') {
        let bytes = group.as_bytes();
        if bytes.is_empty() || bytes.len() > 4 || !bytes.iter().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        count += 1;
    }
    Some(count)
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(&s[prefix.len()..])
}

// ---------------------------------------------------------------------------------------------------------------
// voku/portable-ascii 2.1.1 English transliteration
// ---------------------------------------------------------------------------------------------------------------

struct AsciiIndex {
    buckets: Vec<Vec<(&'static str, &'static str)>>,
}

static ASCII_INDEX: LazyLock<AsciiIndex> = LazyLock::new(|| {
    let mut buckets: Vec<Vec<(&'static str, &'static str)>> = vec![Vec::new(); 256];
    for &(key, value) in ASCII_EN_MAP {
        if let Some(&first) = key.as_bytes().first() {
            buckets[usize::from(first)].push((key, value));
        }
    }
    // Each bucket inherits the longest-first ordering of ASCII_EN_MAP.
    AsciiIndex { buckets }
});

/// Exact `voku/portable-ascii` 2.1.1 `ASCII::to_ascii($str, 'en')` as Laravel's `Str::ascii` calls it:
/// longest-match replacement from the English table, then line breaks and tabs become spaces and
/// every character outside `\x09 \x10 \x13 \x0A \x0D \x20-\x7E` is removed.
pub(crate) fn to_ascii_en(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    // Fast path: pure printable ASCII (0x20..=0x7E).
    if input.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return input.to_owned();
    }

    let index = &*ASCII_INDEX;
    let bytes = input.as_bytes();
    let mut replaced = String::with_capacity(input.len());
    let mut pos = 0;

    while pos < bytes.len() {
        let b = bytes[pos];
        if b < 0x80 {
            replaced.push(b as char);
            pos += 1;
            continue;
        }
        let rest = &input[pos..];
        let mut matched = false;
        for &(pattern, value) in &index.buckets[usize::from(b)] {
            if rest.starts_with(pattern) {
                replaced.push_str(value);
                pos += pattern.len();
                matched = true;
                break;
            }
        }
        if !matched {
            // Keep the character; the cleanup below removes it.
            let ch = rest.chars().next().unwrap_or('\u{fffd}');
            replaced.push(ch);
            pos += ch.len_utf8();
        }
    }

    // PHP: str_replace(["\r\n", "\n", "\r", "\t"], ' ', $str)
    let normalized = replaced.replace("\r\n", " ").replace(['\n', '\r', '\t'], " ");
    if normalized.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return normalized;
    }

    // PHP: preg_replace('/[^\x09\x10\x13\x0A\x0D\x20-\x7E]/', '', $str)
    normalized
        .bytes()
        .filter(|&b| matches!(b, 0x09 | 0x10 | 0x13 | 0x0a | 0x0d | 0x20..=0x7e))
        .map(char::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_valid_php_email, to_ascii_en};

    fn sweep() -> Vec<(String, String)> {
        let path = format!(
            "{}/../../conformance/fixtures/initials.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let fixture: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("initials.json")).expect("JSON");
        let case = fixture["cases"]
            .as_array()
            .expect("cases")
            .iter()
            .find(|case| case["id"] == "initials-ascii-sweep")
            .expect("initials-ascii-sweep");
        case["expected"]["value"]
            .as_object()
            .expect("input -> ASCII map")
            .iter()
            .map(|(input, output)| (input.clone(), output.as_str().expect("ASCII").to_owned()))
            .collect()
    }

    /// `initials-ascii-sweep` in `conformance/fixtures/initials.json`: PHP's `Str::ascii()` for
    /// every input of the sweep (Latin-1, strided samples of every plane, every multi-character
    /// key of the `voku/portable-ascii` table, and control and whitespace oddities).
    #[test]
    fn ascii_sweep_matches_php() {
        let sweep = sweep();
        assert!(
            sweep.len() >= 4000,
            "the sweep carries every input: {}",
            sweep.len()
        );
        for (input, expected) in &sweep {
            assert_eq!(&to_ascii_en(input), expected, "{input:?}");
        }
    }

    #[test]
    fn email_validation_decides_whether_the_local_part_is_split() {
        for accepted in [
            "adi.budi@laravolt.com",
            "\"foo@bar\"@example.com",
            "a+b=c@example.co",
            "a@[1.2.3.4]",
            "a@[IPv6:1:2:3:4:5:6:7:8]",
            "a@[IPv6:1::1.2.3.4]",
        ] {
            assert!(is_valid_php_email(accepted), "{accepted}");
        }
        for rejected in [
            "",
            "a@b",
            "not-an-email@",
            "@example.com",
            "a..b@example.com",
            "x@y.1a",
            "a@-b.com",
            "a@[1.2.3.04]",
            "a@[IPv6:1:2:3:4:5:6:7]",
            "a@[IPv6::1.2.3.4]",
            "é@b.com",
        ] {
            assert!(!is_valid_php_email(rejected), "{rejected}");
        }
    }
}
