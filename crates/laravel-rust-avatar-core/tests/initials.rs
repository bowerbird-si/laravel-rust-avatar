//! `avatar.initials.*` and `avatar.generator.interface`: PHP `DefaultGenerator::make`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use laravel_rust_avatar_core::{
    AvatarConfig, AvatarFactory, DefaultGenerator, InitialsGenerator, InitialsOptions, Uppercase,
};
use serde_json::{Value, json};

fn php_initials(expected: &Value) -> &str {
    ok_value(expected).as_str().expect("initials string")
}

fn assert_cases(suite: &str, prefix: &str, skip: &[&str]) {
    let mut ran = 0;
    for (id, _, input, expected) in cases_starting_with(suite, prefix) {
        if skip.contains(&id.as_str()) {
            continue;
        }
        let name = input["name"].as_str().unwrap_or("");
        assert_eq!(initials(name, &input), php_initials(&expected), "{id}");
        ran += 1;
    }
    assert!(ran > 0, "no cases with prefix {prefix}");
}

#[test]
fn single_word_matches_php() {
    assert_cases(
        "initials",
        "initials-single-word-",
        &["initials-single-word-chars-negative"],
    );
}

#[test]
fn negative_length_is_not_representable() {
    // PHP `mb_substr($name, 0, -1)` drops the last character for a negative `chars`; a Rust
    // `u32` length cannot be negative, so the case is recorded as a difference.
    let case = case("initials", "initials-single-word-chars-negative");
    assert_eq!(php_initials(&case["expected"]), "Fula");
}

#[test]
fn multi_word_matches_php() {
    assert_cases("initials", "initials-multi-word-", &[]);
}

#[test]
fn empty_name_matches_php() {
    for id in [
        "initials-empty-string",
        "initials-null-input",
        "initials-spaces-only",
    ] {
        let case = case("initials", id);
        assert_eq!(
            initials("", &case["input"]),
            php_initials(&case["expected"]),
            "{id}"
        );
    }
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults()).expect("config");
    for name in ["", " ", "   "] {
        let avatar = avatars.create(name);
        assert_eq!(avatar.initials(), "", "{name:?}");
        assert!(
            avatar
                .to_svg()
                .ends_with("dominant-baseline=\"central\"></text></svg>"),
            "empty initials render an empty <text> element"
        );
    }
}

#[test]
fn email_parsing_matches_php() {
    assert_cases("initials", "initials-email-", &["initials-email-sweep"]);

    let case = case("initials", "initials-email-sweep");
    let map = ok_value(&case["expected"])
        .as_object()
        .expect("input -> initials map");
    assert!(map.len() >= 140, "the sweep carries every input");
    for (input, expected) in map {
        let actual = initials(
            input,
            &json!({"length": 2, "uppercase": false, "ascii": false, "rtl": false}),
        );
        assert_eq!(actual, expected.as_str().expect("initials"), "{input}");
    }
}

#[test]
fn ascii_transliteration_matches_php() {
    // `DefaultGenerator` with `ascii = true`: the transliterated name, then the word split.
    assert_cases("initials", "initials-ascii-", &["initials-ascii-sweep"]);
    // The raw `Str::ascii()` table is checked by `initials::tests::ascii_sweep_matches_php`.
}

#[test]
fn uppercase_is_ascii_only_like_php() {
    assert_cases("initials", "initials-uppercase-", &[]);
}

#[test]
fn unicode_uppercase_is_opt_in() {
    // PHP's `strtoupper` only uppercases ASCII; full Unicode casing is an explicit choice.
    let ascii = DefaultGenerator::new();
    let unicode = DefaultGenerator::new().uppercase(Uppercase::Unicode);
    let options = InitialsOptions::new(2).uppercase(true);
    assert_eq!(ascii.make("école", &options), "éC");
    assert_eq!(unicode.make("école", &options), "ÉC");
    assert_eq!(ascii.make("bāyu", &options), "Bā");
    assert_eq!(unicode.make("bāyu", &options), "BĀ");
}

#[test]
fn rtl_reverses_codepoints() {
    assert_cases("initials", "initials-rtl-", &[]);
}

#[test]
fn custom_generator_receives_php_arguments() {
    let case = case("initials", "initials-custom-generator-args");
    let expected = ok_value(&case["expected"]);

    let captured = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&captured);
    let factory = AvatarFactory::new(
        AvatarConfig::standalone_defaults()
            .chars(3)
            .uppercase(true)
            .ascii(true)
            .rtl(true),
    )
    .expect("config")
    .with_generator(move |name: &str, options: &InitialsOptions| {
        *sink.lock().expect("capture") = Some(json!({
            "name": name,
            "length": options.length,
            "uppercase": options.uppercase,
            "ascii": options.ascii,
            "rtl": options.rtl,
        }));
        "CUST".to_owned()
    });
    let avatar = factory.create("Bayu Hendra");

    assert_eq!(avatar.initials(), "CUST");
    assert_eq!(expected["initials"], "CUST");
    assert!(
        avatar.to_svg().contains(">CUST</text>"),
        "custom initials reach the SVG"
    );
    assert_eq!(expected["svg_contains_cust"], true);
    assert_eq!(
        captured.lock().expect("capture").clone(),
        Some(expected["captured_args"].clone())
    );
}
