#![no_main]

use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory};
use libfuzzer_sys::fuzz_target;

// `to_gravatar_with` for any name and any parameters.
//
// The input is `width`, then NUL-separated fields: the name, then a key and a value per parameter.
fuzz_target!(|data: &[u8]| {
    let Some(([width], rest)) = data.split_first_chunk::<1>() else {
        return;
    };
    let mut fields = rest
        .split(|byte| *byte == 0)
        .map(|field| String::from_utf8_lossy(field).into_owned());
    let Some(name) = fields.next() else {
        return;
    };
    let mut params = Vec::new();
    while let (Some(key), Some(value)) = (fields.next(), fields.next()) {
        params.push((key, value));
    }
    // Keys are compared after the fact, so keep to keys that need no percent-encoding, and to
    // parameter sets within the limits: a larger set is refused, not sorted.
    if *width == 0
        || params.len() > 16
        || params.iter().any(|(key, value)| {
            !key.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte))
                || key.len() + value.len() > 200
        })
    {
        return;
    }
    let Ok(factory) = AvatarFactory::new(AvatarConfig::laravel_defaults()) else {
        return;
    };
    let avatar = factory
        .create(name)
        .set_dimension(u32::from(*width) * 73, u32::from(*width) * 73);
    if avatar.check_limits().is_err() {
        return;
    }

    let url = avatar.to_gravatar_with(params.iter().cloned()).unwrap();
    const ORIGIN: &str = "https://www.gravatar.com/avatar/";
    let (hash, query) = url.split_once('?').unwrap_or((&url, ""));
    let Some(hash) = hash.strip_prefix(ORIGIN) else {
        panic!("{url}");
    };
    assert_eq!(hash.len(), 64, "{url}");
    assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()), "{url}");

    // Every parameter is one `key=value` pair, and every value is the one that was passed. Of two
    // values for one key the last stays, and a parameter's `s` replaces the width.
    let mut expected: Vec<(String, String)> = vec![("s".to_owned(), (u32::from(*width) * 73).to_string())];
    for (key, value) in &params {
        let entry = (key.clone(), percent_encode(value));
        match expected.iter_mut().find(|(k, _)| *k == entry.0) {
            Some((_, slot)) => *slot = entry.1,
            None => expected.push(entry),
        }
    }
    expected.sort_unstable();
    let mut actual: Vec<(String, String)> = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').expect("a key=value pair");
        for part in [key, value] {
            assert!(!part.contains(['&', '=', '#', ' ']), "{url}");
            assert!(!part.bytes().any(|byte| byte < 0x20 || byte == 0x7f), "{url}");
        }
        actual.push((key.to_owned(), value.to_owned()));
    }
    actual.sort_unstable();
    assert_eq!(actual, expected, "{url}");
});

/// The RFC 3986 encoding the port uses for query keys and values.
fn percent_encode(input: &str) -> String {
    input
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}
