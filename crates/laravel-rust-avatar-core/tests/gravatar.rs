//! `avatar.gravatar.*`: PHP `Avatar::toGravatar()`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use common::*;
use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Error, Limit};
use serde_json::Value;

fn avatar_for(input: &Value) -> laravel_rust_avatar_core::Avatar {
    AvatarFactory::new(AvatarConfig::standalone_defaults())
        .expect("config")
        .create(input["name"].as_str().expect("name"))
        .set_dimension(
            u32::try_from(input["width"].as_i64().expect("width")).expect("width"),
            None,
        )
}

fn php_url(expected: &Value) -> &str {
    ok_value(expected).as_str().expect("URL")
}

fn assert_url(id: &str) {
    let case = case("gravatar", id);
    let input = &case["input"];
    let avatar = avatar_for(input);
    let actual = match input["params"].as_object() {
        None => avatar.to_gravatar(),
        Some(params) => avatar
            .to_gravatar_with(
                params
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str().expect("param value"))),
            )
            .unwrap(),
    };
    let php = php_url(&case["expected"]);
    // PHP writes reserved characters raw, where the port percent-encodes them: compare the
    // order and the decoded values when the bytes differ.
    assert!(
        actual == php || decoded_query(&actual) == decoded_query(php),
        "{id}: {actual} vs PHP {php}"
    );
}

/// The query of `url` as pairs, with every percent-encoding undone.
fn decoded_query(url: &str) -> Vec<(String, String)> {
    url.split_once('?')
        .map(|(_, query)| {
            query
                .split('&')
                .map(|pair| {
                    let (key, value) = pair.split_once('=').expect("a key=value pair");
                    (unescape(key), unescape(value))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `text` with every `%XX` turned back into its byte.
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let encoded = bytes.get(at..at + 3).and_then(|triplet| {
            (triplet[0] == b'%')
                .then(|| std::str::from_utf8(&triplet[1..]).ok())
                .flatten()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        });
        match encoded {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).expect("the port encodes UTF-8 text")
}

#[test]
fn too_many_parameters_are_refused() {
    // Sorting is work that grows with the square of the count, so the count has a limit.
    let mut config = AvatarConfig::standalone_defaults();
    config.limits.max_gravatar_params = 2;
    let avatars = AvatarFactory::new(config).expect("config");
    let avatar = avatars.create("uyab.exe@gmail.com");
    let error = avatar
        .to_gravatar_with((0..3).map(|at| (format!("k{at}"), "v")))
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::GravatarParams,
                actual: 3,
                max: 2,
                ..
            }
        ),
        "{error}"
    );
    assert!(avatar.to_gravatar_with([("s", "40"), ("d", "y")]).is_ok());
}

#[test]
fn url_matches_php() {
    for id in [
        "gravatar-default-width-88",
        "gravatar-default-width-100",
        "gravatar-width-zero-omits-s",
        "gravatar-trim-and-ascii-lowercase",
        "gravatar-non-ascii-not-lowercased",
    ] {
        assert_url(id);
    }
}

#[test]
fn params_match_php() {
    for id in [
        "gravatar-param-default",
        "gravatar-param-default-and-rating",
        "gravatar-param-override-size",
        "gravatar-param-sorted-keys",
        "gravatar-param-numeric-keys",
        "gravatar-param-overflow-keys",
        "gravatar-param-signed-overflow-and-big-integers",
    ] {
        assert_url(id);
    }
}

#[test]
fn keys_that_compare_equal_keep_their_order() {
    // PHP's ksort() is stable: `1.0`, `1` and `01` are the same number, so they stay in the
    // order they were given.
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let url = avatars
        .create("uyab.exe@gmail.com")
        .set_dimension(100, None)
        .to_gravatar_with([("1.0", "one"), ("1", "uno"), ("01", "zeroone")])
        .unwrap();
    assert_eq!(
        url,
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?1.0=one&1=uno&01=zeroone&s=100"
    );
}

#[test]
fn a_repeated_key_keeps_one_value() {
    // A PHP array has one value per key: a parameter's `s` replaces the width, and of two
    // values for one key the last one stays.
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let url = avatars
        .create("uyab.exe@gmail.com")
        .to_gravatar_with([("s", "40"), ("d", "a"), ("s", "60"), ("d", "b")])
        .unwrap();
    assert_eq!(
        url,
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?d=b&s=60"
    );
}

#[test]
fn contradictory_keys_still_get_an_order() {
    // `2` is below `10` as a number, `10` is below `1a` as a string, and `1a` is below `2` as a
    // string. PHP's ksort() happens to put `1a` first here; the port keeps the insertion order
    // that follows from its comparisons instead of failing on them.
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let url = avatars
        .create("uyab.exe@gmail.com")
        .to_gravatar_with([("10", "a"), ("2", "b"), ("1a", "c")])
        .unwrap();
    assert_eq!(
        url,
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?2=b&10=a&1a=c&s=100"
    );
}

#[test]
fn reserved_characters_are_percent_encoded() {
    // PHP concatenates keys and values unencoded, so a value with `&` or `=` can add or replace
    // query parameters; the port percent-encodes them.
    let case = case("gravatar", "gravatar-param-reserved-url-raw");
    let input = &case["input"];
    let php = php_url(&case["expected"]);
    assert!(
        php.ends_with("?d=https://example.com/fallback.png?a=1&b=2&s=100"),
        "{php}"
    );
    let actual = avatar_for(input)
        .to_gravatar_with([("d", "https://example.com/fallback.png?a=1&b=2")])
        .unwrap();
    assert_eq!(
        actual,
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?d=https%3A%2F%2Fexample.com%2Ffallback.png%3Fa%3D1%26b%3D2&s=100"
    );
    assert_eq!(
        actual.matches("&s=100").count(),
        1,
        "the injected `&b=2` cannot add a parameter"
    );
}

#[test]
fn negative_width_is_not_representable() {
    // PHP passes a negative `s` through; the port's width is unsigned.
    let case = case("gravatar", "gravatar-negative-width");
    assert!(php_url(&case["expected"]).ends_with("?s=-10"));
}

#[test]
fn hash_covers_only_the_trimmed_ascii_lowercased_name() {
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let reference = avatars.create("uyab.exe@gmail.com").to_gravatar();
    assert_eq!(
        reference,
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?s=100"
    );
    assert_eq!(
        avatars.create("UYAB.EXE@GMAIL.COM").to_gravatar(),
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?s=100"
    );
    assert_ne!(
        avatars.create("É@example.com").to_gravatar(),
        avatars.create("é@example.com").to_gravatar(),
        "PHP's strtolower leaves non-ASCII letters alone"
    );
}
