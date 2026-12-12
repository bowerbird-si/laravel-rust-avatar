//! `avatar.construct`, `avatar.create`, theme resolution, deterministic selection and the attribute
//! setters and getters: PHP `Avatar`, `AttributeSetter`, and `AttributeGetter`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use common::*;
use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Color, Shape};
fn snapshot_of<'a>(runner: &'a Runner, label: &str) -> &'a serde_json::Value {
    runner
        .snapshots
        .get(label)
        .unwrap_or_else(|| panic!("no snapshot {label}"))
}

#[test]
fn standalone_defaults_match_php() {
    let avatar = AvatarFactory::new(AvatarConfig::standalone_defaults())
        .expect("config")
        .create("");
    let case = case("selection", "selection-standalone-defaults");
    let php = ok_value(&case["expected"]);
    assert_snapshot_matches(&snapshot(&avatar), php, "standalone defaults");
    assert_eq!(avatar.background().as_str(), "#CCCCCC");
    assert_eq!(avatar.foreground().as_str(), "#FFFFFF");
    assert_eq!(avatar.border().size, 1);
    assert_eq!(avatar.border().radius, 0);
    assert_eq!(avatar.width(), 100);
    assert_eq!(avatar.chars(), 2);
    assert_eq!(avatar.shape(), Shape::Circle);
}

#[test]
fn laravel_defaults_pick_the_colorful_theme() {
    let case = case("selection", "selection-laravel-config-defaults");
    let php = ok_value(&case["expected"]);
    let runner = Runner::run(&case["input"]);
    assert_snapshot_matches(&snapshot(&runner.avatar), php, "laravel config defaults");
    assert_eq!(runner.avatar.background().as_str(), "#03A9F4");
    assert_eq!(
        runner.avatar.initials(),
        "AB",
        "initials are current without a render"
    );
}

/// Compares a PHP outcome with the Rust avatar: a palette-membership check, a single snapshot, or
/// snapshots labeled by the case's `snapshot` ops.
fn assert_php_outcome(runner: &Runner, php: &serde_json::Value, input: &serde_json::Value, id: &str) {
    let Some(fields) = php.as_object() else {
        panic!("{id}: PHP outcome is not an object: {php}");
    };
    if fields.contains_key("background_in_palette") {
        let in_palette = |color: &Color, key: &str| {
            input["config"][key]
                .as_array()
                .expect("palette")
                .iter()
                .any(|c| c.as_str().expect("color") == color.as_str())
        };
        assert!(
            in_palette(runner.avatar.background(), "backgrounds"),
            "{id}: background"
        );
        assert!(
            in_palette(runner.avatar.foreground(), "foregrounds"),
            "{id}: foreground"
        );
        assert_eq!(
            runner.avatar.shape().as_str(),
            php["shape"].as_str().expect("shape"),
            "{id}"
        );
        return;
    }
    if fields.contains_key("background") {
        assert_snapshot_matches(&snapshot(&runner.avatar), php, id);
        return;
    }
    for (label, expected) in fields {
        assert_snapshot_matches(snapshot_of(runner, label), expected, &format!("{id}/{label}"));
    }
}

#[test]
fn selection_follows_the_name_bytes() {
    let mut ran = 0;
    for (id, _, input, expected) in cases_for_ability("selection", "avatar.selection.deterministic") {
        let runner = Runner::run(&input);
        assert_php_outcome(&runner, ok_value(&expected), &input, &id);
        ran += 1;
    }
    assert!(ran >= 7, "every deterministic-selection case ran");
}

#[test]
fn theme_selection_matches_php() {
    let mut ran = 0;
    for (id, _, input, expected) in cases_for_ability("selection", "avatar.set-theme") {
        let runner = Runner::run(&input);
        assert_php_outcome(&runner, ok_value(&expected), &input, &id);
        ran += 1;
    }
    assert!(ran >= 5, "every theme-selection case ran");
}

#[test]
fn theme_applies_after_attribute_setters() {
    let case = case("selection", "selection-theme-after-setters");
    let runner = Runner::run(&case["input"]);
    assert_php_outcome(
        &runner,
        ok_value(&case["expected"]),
        &case["input"],
        "selection-theme-after-setters",
    );
}

#[test]
fn theme_registration_and_apply_match_php() {
    let case = case("selection", "selection-add-theme-and-apply-theme");
    let php = ok_value(&case["expected"]);
    let runner = Runner::run(&case["input"]);
    assert_snapshot_matches(
        snapshot_of(&runner, "after_set_theme"),
        &php["after_set_theme"],
        "after setTheme",
    );
    assert_snapshot_matches(
        snapshot_of(&runner, "after_apply_theme"),
        &php["after_apply_theme"],
        "after applyTheme",
    );
    // applyTheme keeps the colors picked before it and resets the font to the default font.
    assert_eq!(runner.avatar.background().as_str(), "#ff0000");
    assert_eq!(runner.avatar.shape(), Shape::Square);
    assert_eq!(runner.avatar.font_size(), 36.0);
    assert_eq!(
        runner.avatar.border().size,
        2,
        "border comes from the base config"
    );
}

#[test]
fn runtime_overrides_and_getters_match_php() {
    let case = case("selection", "selection-setters-and-getters");
    let php = ok_value(&case["expected"]);
    let runner = Runner::run(&case["input"]);
    assert_snapshot_matches(
        snapshot_of(&runner, "before_render"),
        &php["before_render"],
        "before render",
    );
    assert_snapshot_matches(
        snapshot_of(&runner, "after_svg"),
        &php["after_svg"],
        "after toSvg",
    );
    // PHP computed the initials during toSvg, so they can be compared here.
    assert_eq!(
        snapshot_of(&runner, "after_svg")["initials"],
        php["after_svg"]["initials"],
        "initials after toSvg"
    );
    let avatar = &runner.avatar;
    assert_eq!(avatar.width(), 64);
    assert_eq!(
        avatar.height(),
        64,
        "setDimension(64, 0) uses the width as height"
    );
    assert_eq!(avatar.font_size(), 22.5);
    assert_eq!(avatar.font_family(), Some("Lato"));
    assert_eq!(avatar.resolved_border_color().as_str(), "#445566");
    assert_eq!(avatar.border().radius, 12);
    assert_eq!(avatar.chars(), 1);
}

#[test]
fn create_reapplies_the_theme_and_keeps_overrides_without_one() {
    let case = case("selection", "selection-repeated-create-state-persistence");
    let php = ok_value(&case["expected"]);
    let runner = Runner::run(&case["input"]);
    assert_snapshot_matches(snapshot_of(&runner, "first"), &php["first"], "first");
    assert_snapshot_matches(snapshot_of(&runner, "second"), &php["second"], "second");
    // No theme is selected, so the overrides survive; the colors are picked again for the new name.
    assert_eq!(snapshot_of(&runner, "second")["background"], "#222222");
    assert_eq!(snapshot_of(&runner, "second")["shape"], "square");

    // With a theme selected, create() re-applies it (PHP: initTheme -> applyTheme).
    let config = AvatarConfig::standalone_defaults().theme("brand").add_theme(
        "brand",
        laravel_rust_avatar_core::Theme::new()
            .width(120)
            .shape(Shape::Square),
    );
    let avatar = AvatarFactory::new(config)
        .expect("config")
        .create("Alice")
        .set_dimension(32, None)
        .with_name("Alice");
    assert_eq!(
        avatar.width(),
        120,
        "the theme's defaults replace runtime overrides"
    );
    assert_eq!(avatar.shape(), Shape::Square);
}

#[test]
fn set_font_matches_php() {
    let case = case("selection", "selection-set-font-valid-and-invalid");
    let php = ok_value(&case["expected"]);
    let runner = Runner::run(&case["input"]);
    assert_snapshot_matches(snapshot_of(&runner, "valid"), &php["valid"], "valid font");
    assert_eq!(
        runner.avatar.font().expect("a font").digest(),
        laravel_rust_avatar_core::Font::bundled().digest()
    );
}

#[test]
fn a_font_that_cannot_be_read_is_an_error() {
    // PHP's setFont() silently keeps the previous font when the path is not a file. The port
    // takes a loaded font, so the error of reading it is the caller's to see.
    let error = laravel_rust_avatar_core::Font::from_path(
        "/nonexistent/invalid-font.ttf",
        &laravel_rust_avatar_core::RenderLimits::default(),
    )
    .expect_err("a missing font file is an error");
    assert!(matches!(error, laravel_rust_avatar_core::Error::Io(_)), "{error}");

    // A font that is set replaces the avatar's own. The bundled font with one more byte parses
    // the same but is another font to the digest.
    let mut bytes = include_bytes!("../assets/fonts/OpenSans-Bold.ttf").to_vec();
    bytes.push(0);
    let other =
        laravel_rust_avatar_core::Font::from_bytes(bytes, &laravel_rust_avatar_core::RenderLimits::default())
            .expect("a font with a trailing byte");
    let bundled = laravel_rust_avatar_core::Font::bundled();
    assert_ne!(other.digest(), bundled.digest());
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let avatar = avatars.create("Citra");
    assert_eq!(
        avatar.font().expect("the factory's font").digest(),
        bundled.digest()
    );
    let avatar = avatar.set_font(other.clone());
    assert_eq!(avatar.font().expect("the set font").digest(), other.digest());
}

#[test]
fn empty_name_picks_the_first_entry() {
    // PHP draws a random letter for an empty name, so every call may pick another entry. The port
    // always picks the first entry: the avatar of an empty name is stable and can be cached.
    let config = AvatarConfig::standalone_defaults()
        .backgrounds(colors(["#111111", "#222222", "#333333"]))
        .foregrounds(colors(["#eeeeee", "#ffffff"]));
    let avatars = AvatarFactory::new(config).expect("config");
    for _ in 0..8 {
        let avatar = avatars.create("");
        assert_eq!(avatar.background().as_str(), "#111111");
        assert_eq!(avatar.foreground().as_str(), "#eeeeee");
    }
    let case = case("selection", "selection-empty-name-membership");
    let php = ok_value(&case["expected"]);
    assert_eq!(php["background_in_palette"], true, "PHP stays inside the palette");
}

#[test]
fn initials_are_current_without_a_render() {
    // PHP fills `initials` only when an avatar is rendered or cached; before that `getInitial()`
    // returns the previous value. The port keeps initials current for the name that is set.
    let case = case("selection", "selection-laravel-config-defaults");
    assert_eq!(
        ok_value(&case["expected"])["initials"],
        "",
        "PHP: not computed after create()"
    );
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults()).expect("config");
    let avatar = avatars.create("Andi Budiman");
    assert_eq!(avatar.initials(), "AB");
    let avatar = avatar.with_name("Citra Kirana").set_chars(3);
    assert_eq!(
        avatar.initials(),
        "CK",
        "setChars recomputes; only two words exist"
    );
}

#[test]
fn typed_getters_replace_get_attribute() {
    // PHP's `getAttribute($key)` reads any protected property by name. Rust has typed getters.
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults()).expect("config");
    let avatar = avatars.create("Andi Budiman");
    assert_eq!(avatar.name(), "Andi Budiman");
    assert_eq!(avatar.background().as_str(), "#03A9F4");
    assert_eq!(avatar.foreground().as_str(), "#FFFFFF");
    assert_eq!(avatar.shape().as_str(), "circle");
    assert_eq!(avatar.width(), 100);
    assert_eq!(avatar.height(), 100);
    assert_eq!(avatar.font_size(), 48.0);
    assert_eq!(avatar.font_family(), None);
    assert!(!avatar.is_responsive());
    assert!(!avatar.is_ascii());
    assert!(!avatar.is_uppercase());
    assert!(!avatar.is_rtl());
    assert_eq!(avatar.border().size, 1);
    assert_eq!(avatar.border().color.to_string(), "background");
    assert!(avatar.font().is_some());
}
