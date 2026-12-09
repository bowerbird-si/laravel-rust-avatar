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
    let Ok(factory) = AvatarFactory::new(AvatarConfig::laravel_defaults()) else {
        return;
    };
    let avatar = factory
        .create(name)
        .set_dimension(u32::from(*width) * 73, u32::from(*width) * 73);
    if avatar.check_limits().is_err() {
        return;
    }
    // Keys are compared after the fact, so keep to keys that need no percent-encoding.
    if *width == 0
        || params.iter().any(|(key, _)| {
            !key.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte))
        })
    {
        return;
    }
    let mut expected: Vec<String> = params.iter().map(|(key, _)| key.clone()).collect();
    expected.push("s".to_owned());
    expected.sort_unstable();
    expected.dedup();

    let url = avatar.to_gravatar_with(params);
    const ORIGIN: &str = "https://www.gravatar.com/avatar/";
    let (hash, query) = url.split_once('?').unwrap_or((&url, ""));
    let Some(hash) = hash.strip_prefix(ORIGIN) else {
        panic!("{url}");
    };
    assert_eq!(hash.len(), 64, "{url}");
    assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()), "{url}");

    // Each parameter is one `key=value` pair; no value can add, replace or cut a parameter.
    let mut keys = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let Some((key, value)) = pair.split_once('=') else {
            panic!("{url}");
        };
        // An empty key stays, as PHP's http_build_query keeps it.
        for part in [key, value] {
            assert!(!part.contains(['&', '=', '#', ' ']), "{url}");
            assert!(!part.bytes().any(|byte| byte < 0x20 || byte == 0x7f), "{url}");
        }
        keys.push(key);
    }
    // Every key appears once, and only the keys that were passed and the width's `s`.
    let mut unique: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), keys.len(), "{url}");
    assert_eq!(unique, expected, "{url}");
});
