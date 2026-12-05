//! `avatar.config.*`: PHP `config/config.php`, `config/config-hd.php` and the providers.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use common::*;
use laravel_rust_avatar_core::{AvatarConfig, BorderColor, CacheConfig, HdConfig, Shape, Themes};
use serde_json::{Value, json};

fn php_base() -> Value {
    ok_value(&case("config", "config-base-defaults")["expected"]).clone()
}

#[test]
fn base_config_defaults_match_php() {
    let php = php_base();
    let config = AvatarConfig::laravel_defaults();
    let rust = serde_json::to_value(&config).expect("serialize config");
    for key in [
        "shape",
        "width",
        "height",
        "responsive",
        "chars",
        "fontSize",
        "ascii",
        "uppercase",
        "rtl",
        "foregrounds",
        "backgrounds",
        "border",
        "theme",
    ] {
        let rust_key = if key == "fontSize" { "font_size" } else { key };
        match (&rust[rust_key], &php[key]) {
            (a, b) if a.is_number() && b.is_number() => {
                assert_eq!(a.as_f64(), b.as_f64(), "{key}")
            }
            (a, b) => assert_eq!(a, b, "{key}"),
        }
    }
    // PHP's image driver and generator class have no config equivalent here: the port has one
    // renderer, and a generator is registered with `AvatarFactory::with_generator`.
    assert_eq!(php["driver"], "gd");
    assert_eq!(php["generator"], "Laravolt\\Avatar\\Generator\\DefaultGenerator");
    assert_eq!(
        php["cache"],
        json!({"enabled": true, "key_prefix": "avatar_", "duration": 86400})
    );
    assert_eq!(serde_json::to_value(&config.cache).expect("cache"), php["cache"]);
    // PHP alternates between Open Sans Bold and the proprietary Rockwell; only Open Sans ships.
    assert_eq!(php["fonts"], json!(["OpenSans-Bold.ttf", "rockwell.ttf"]));
    assert_eq!(rust["fonts"], json!(["bundled"]));
}

#[test]
fn builtin_themes_match_php() {
    let php = php_base();
    let themes = Themes::builtin();
    assert_eq!(
        themes.names().collect::<Vec<_>>(),
        ["grayscale-light", "grayscale-dark", "colorful", "pastel"],
        "PHP's insertion order"
    );
    assert_eq!(php["themes"].as_object().expect("themes").len(), 4);
    for (name, theme) in themes.iter() {
        let rust = serde_json::to_value(theme).expect("theme");
        assert_eq!(
            rust["backgrounds"], php["themes"][name]["backgrounds"],
            "{name}: backgrounds"
        );
        assert_eq!(
            rust["foregrounds"], php["themes"][name]["foregrounds"],
            "{name}: foregrounds"
        );
    }
}

#[test]
fn themes_keep_insertion_order_in_json() {
    let json = serde_json::to_value(Themes::builtin()).expect("themes");
    assert_eq!(
        json.as_object().expect("object").keys().collect::<Vec<_>>(),
        ["grayscale-light", "grayscale-dark", "colorful", "pastel"],
        "PHP associative arrays keep insertion order; the feature `preserve-config-order` does too"
    );
}

#[test]
fn config_deserializes_from_the_php_array() {
    // A PHP config array exported as JSON: camelCase keys, the image driver, the generator class,
    // and a `null` cache duration (PHP's `?? 86400`).
    let php = json!({
        "driver": "imagick",
        "generator": "Laravolt\\Avatar\\Generator\\DefaultGenerator",
        "shape": "square", "width": 64, "height": 64, "fontSize": 24, "fontFamily": "Inter",
        "chars": 3, "ascii": true, "uppercase": true, "rtl": true,
        "fonts": ["bundled"], "foregrounds": ["#FFFFFF"], "backgrounds": ["#f44336", "#E91E63"],
        "border": {"size": 2, "color": "foreground", "radius": 5},
        "theme": "*", "themes": {}, "cache": {"enabled": true, "key_prefix": "x_", "duration": null},
    });
    let config: AvatarConfig = serde_json::from_value(php).expect("config");
    assert_eq!(config.shape, Shape::Square);
    assert_eq!((config.width, config.height), (64, 64));
    assert_eq!(config.font_size, 24.0);
    assert_eq!(config.font_family.as_deref(), Some("Inter"));
    assert_eq!(config.chars, 3);
    assert!(config.ascii && config.uppercase && config.rtl);
    assert_eq!(config.backgrounds.len(), 2);
    assert_eq!(config.border.size, 2);
    assert_eq!(config.border.color, BorderColor::Foreground);
    assert_eq!(config.border.radius, 5);
    assert!(matches!(
        config.theme,
        laravel_rust_avatar_core::ThemeSelection::All
    ));
    assert_eq!(config.cache, CacheConfig::default().key_prefix("x_"));

    // A partial border only changes the keys it sets, and a color list may be a PHP map.
    let config: AvatarConfig = serde_json::from_value(
        json!({"border": {"size": 9}, "backgrounds": {"z": "#111111", "a": "#222222"}}),
    )
    .expect("config");
    assert_eq!(
        (
            config.border.size,
            config.border.color.to_string().as_str(),
            config.border.radius
        ),
        (9, "background", 0)
    );
    assert_eq!(
        config.backgrounds.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        ["#111111", "#222222"]
    );

    // Unknown keys and a custom generator class are errors rather than silently ignored.
    assert!(serde_json::from_value::<AvatarConfig>(json!({"colours": []})).is_err());
    let error = serde_json::from_value::<AvatarConfig>(json!({"generator": "App\\MyGenerator"}))
        .expect_err("a generator is code, not config");
    assert!(error.to_string().contains("with_generator"), "{error}");
}

#[test]
fn standalone_defaults_differ_from_the_published_config() {
    // PHP's class fallbacks (standalone `new Avatar()`) and its published `config/config.php`
    // disagree on three keys; both are available by name.
    let standalone = AvatarConfig::standalone_defaults();
    let laravel = AvatarConfig::laravel_defaults();
    assert_eq!(
        standalone
            .backgrounds
            .iter()
            .map(|c| c.as_str())
            .collect::<Vec<_>>(),
        ["#CCCCCC"]
    );
    assert_eq!(standalone.border.color, BorderColor::Foreground);
    assert!(
        matches!(standalone.theme, laravel_rust_avatar_core::ThemeSelection::Names(names) if names.is_empty())
    );
    assert!(standalone.themes.is_empty());
    assert_eq!(laravel.backgrounds.len(), 15);
    assert_eq!(laravel.border.color, BorderColor::Background);
}

#[test]
fn hd_config_defaults_match_php() {
    let php = php_value("config", "config-hd-defaults");
    let config = HdConfig::laravel_defaults();
    assert!(config.enabled);
    assert_eq!((config.width, config.height), (512, 512));
    assert_eq!(config.font_size, 192.0);
    for (format, key) in [
        (laravel_rust_avatar_core::ImageFormat::Png, "png"),
        (laravel_rust_avatar_core::ImageFormat::Jpeg, "jpg"),
        (laravel_rust_avatar_core::ImageFormat::Webp, "webp"),
    ] {
        let expected = u32::try_from(php["hd"]["quality"][key].as_i64().expect("quality")).expect("quality");
        assert_eq!(u32::from(config.quality.get(format)), expected, "{key} quality");
    }
    assert_eq!(config.export_path, php["export"]["path"].as_str().expect("path"));
    assert_eq!(config.responsive_sizes.len(), 6);
    for (name, size) in config.responsive_sizes.iter() {
        let expected = &php["responsive_sizes"][name];
        assert_eq!(
            (size.width, size.effective_height()),
            (
                expected["width"].as_u64().expect("w") as u32,
                expected["height"].as_u64().expect("h") as u32
            ),
            "{name}"
        );
        assert_eq!(
            size.effective_font_size(),
            expected["fontSize"].as_f64().expect("fs"),
            "{name}"
        );
    }
    assert_eq!(config.storage.disk.as_deref(), Some("local"));
    assert_eq!(config.storage.directory, "avatars");
    assert_eq!(config.storage.max_storage_mb, 500);
    assert_eq!(config.storage.max_age_days, 30);
    assert!(config.storage.compression);
    assert_eq!(
        config.themes.names().collect::<Vec<_>>(),
        ["ultra-hd", "retina", "material-hd"]
    );
    for (name, theme) in config.themes.iter() {
        let expected = &php["hd_themes"][name];
        assert_eq!(
            theme.width.map(u64::from),
            expected["width"].as_u64(),
            "{name}: width"
        );
        assert_eq!(theme.font_size, expected["fontSize"].as_f64(), "{name}: fontSize");
        assert_eq!(
            serde_json::to_value(theme).expect("theme")["backgrounds"],
            expected["backgrounds"],
            "{name}: backgrounds"
        );
    }
}

#[test]
fn hd_config_reads_the_php_array_and_skips_inert_keys() {
    // The whole `config/config-hd.php` array, including the keys PHP declares but never reads.
    let php = php_value("config", "config-hd-defaults");
    let config: HdConfig = serde_json::from_value(php.clone()).expect("config-hd.php");
    assert_eq!(config, HdConfig::laravel_defaults());
    for inert in [
        ("hd", "antialiasing"),
        ("hd", "dpi"),
        ("export", "format"),
        ("export", "filename_pattern"),
        ("export", "multiple_formats"),
        ("export", "progressive_jpeg"),
        ("export", "webp_lossless"),
        ("storage", "auto_cleanup"),
        ("storage", "cdn_url"),
        ("storage", "metrics"),
    ] {
        assert!(
            !php[inert.0][inert.1].is_null() || inert.1 == "cdn_url",
            "{inert:?} is declared"
        );
    }
    assert!(php["performance"].is_object() && php["features"].is_object() && php["api"].is_object());

    // Overrides are read from both the nested PHP shape and the flat Rust one.
    let nested: HdConfig =
        serde_json::from_value(json!({"hd": {"enabled": false, "width": 256}, "export": {"path": "hd"}}))
            .expect("config");
    assert!(!nested.enabled);
    assert_eq!((nested.width, nested.export_path.as_str()), (256, "hd"));
    let flat: HdConfig = serde_json::from_value(json!({"width": 300, "font_size": 50.5})).expect("config");
    assert_eq!((flat.width, flat.font_size), (300, 50.5));
    assert!(serde_json::from_value::<HdConfig>(json!({"nope": 1})).is_err());
    assert!(
        ok_value(&case("config", "config-hd-duplicate-equivalence")["expected"])["identical_excluding_dynamic_expires"]
            == true
    );
}

#[test]
fn storage_quota_zero_means_unlimited() {
    assert!(laravel_rust_avatar_core::StorageConfig::default().has_storage_limit());
    let unlimited: laravel_rust_avatar_core::StorageConfig =
        serde_json::from_value(json!({"max_storage_mb": 0})).expect("storage");
    assert!(!unlimited.has_storage_limit());
}

#[test]
fn provider_and_facade_metadata_is_recorded() {
    // PHP registers `avatar` and `avatar.generator` in the container, merges two config keys and
    // publishes two files; the Laravel adapter is checked against these facts in its own tests.
    let php = php_value("config", "provider-laravel-metadata");
    assert_eq!(php["provider"]["provides"], json!(["avatar", "avatar.generator"]));
    assert_eq!(php["facade_accessor"], "avatar");
    assert_eq!(
        php["config_merge_keys"],
        json!(["laravolt.avatar", "laravolt.avatar.hd"])
    );
    assert_eq!(
        php["publish_targets"],
        json!(["laravolt/avatar.php", "laravolt/avatar-hd.php"])
    );
}

#[test]
fn lumen_provider_is_covered_by_the_single_provider() {
    // Lumen is a PHP-only framework: one provider registers the same two bindings in Rust.
    let php = php_value("config", "provider-lumen-metadata");
    assert_eq!(php["provider"]["provides"], json!(["avatar", "avatar.generator"]));
    assert_eq!(php["config_merge_keys"], json!(["laravolt.avatar"]));
}
