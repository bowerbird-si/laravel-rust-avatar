//! `RenderLimits`: what stops oversized work before it allocates, and what identifies a file.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests fail on invalid fixtures or setup"
)]

use laravel_rust_avatar_core::{
    AvatarConfig, AvatarFactory, Color, Error, InitialsGenerator, InitialsOptions, Limit, RenderLimits,
    SpriteSheet, Variation, WatermarkOptions,
};

fn avatars() -> AvatarFactory {
    AvatarFactory::new(AvatarConfig::laravel_defaults()).expect("the default settings are valid")
}

#[test]
fn font_size_is_bounded() {
    let avatars = avatars();
    assert!(
        avatars
            .create("Citra")
            .set_font_size(1024.0)
            .check_limits()
            .is_ok()
    );
    let error = avatars
        .create("Citra")
        .set_font_size(1024.5)
        .check_limits()
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::FontSize,
                actual: 1024,
                max: 1024,
                ..
            }
        ),
        "{error}"
    );
    // Rendering an avatar that was never checked refuses the same way.
    let error = avatars.create("Citra").set_font_size(1.0e9).render().unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::FontSize,
                ..
            }
        ),
        "{error}"
    );
    // A huge glyph that lands on a small canvas is drawn; one off it is skipped.
    let tiny = avatars
        .create("Citra")
        .set_dimension(8, 8)
        .set_font_size(1024.0)
        .render()
        .expect("a glyph is rasterized whole, within the limit");
    assert_eq!((tiny.width(), tiny.height()), (8, 8));

    // The limit is a setting.
    let config = AvatarConfig::laravel_defaults().limits(RenderLimits::default().max_font_size(64));
    let small = AvatarFactory::new(config).expect("settings");
    assert!(small.create("Citra").set_font_size(64.0).check_limits().is_ok());
    assert!(small.create("Citra").set_font_size(65.0).check_limits().is_err());

    // A size that isn't a non-negative finite number is a configuration error.
    for size in [f64::NAN, f64::INFINITY, -1.0] {
        let result = avatars.create("Citra").set_font_size(size).check_limits();
        assert!(matches!(result, Err(Error::Config(_))), "{size}");
    }
}

#[test]
fn the_initials_are_bounded() {
    let avatars = avatars();
    assert!(avatars.create("Citra").set_chars(16).check_limits().is_ok());
    let error = avatars.create("Citra").set_chars(17).check_limits().unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::Chars,
                actual: 17,
                max: 16,
                ..
            }
        ),
        "{error}"
    );

    // A generator that ignores `chars` is bounded by what it returns.
    struct Long;
    impl InitialsGenerator for Long {
        fn make(&self, name: &str, _: &InitialsOptions) -> String {
            name.chars().cycle().take(40).collect()
        }
    }
    let error = avatars
        .clone()
        .with_generator(Long)
        .create("Citra")
        .check_limits()
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::Chars,
                actual: 40,
                max: 16,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn a_watermark_is_bounded() {
    let avatars = avatars();
    let avatar = avatars.create("Citra");
    assert!(
        avatar
            .render_with_watermark(&WatermarkOptions::new("DRAFT"))
            .is_ok()
    );
    let error = avatar
        .render_with_watermark(&WatermarkOptions::new("DRAFT").font_size(1.0e9))
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::FontSize,
                ..
            }
        ),
        "{error}"
    );
    let text: String = std::iter::repeat_n('x', 65).collect();
    let error = avatar
        .render_with_watermark(&WatermarkOptions::new(text))
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: Limit::Chars,
                actual: 65,
                max: 64,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn a_narrow_sheet_shows_the_first_frames() {
    let avatars = avatars();
    let avatar = avatars.create("Citra").set_dimension(64, 64);
    let sheet = SpriteSheet::new([
        Variation::new(),
        Variation::new().background(Color::parse("#ff0000").unwrap()),
    ])
    .sprite_width(1);
    let sheet = avatar.render_sprite_sheet(&sheet).unwrap();
    assert_eq!((sheet.width(), sheet.height()), (64, 64));
    assert_eq!(sheet.into_rgba(), avatar.render().unwrap().into_rgba());
}

#[test]
fn hash_inputs_cannot_be_confused_with_each_other() {
    // Two avatars whose name and initials read the same once concatenated.
    struct Swap;
    impl InitialsGenerator for Swap {
        fn make(&self, name: &str, _: &InitialsOptions) -> String {
            match name {
                "a" => "b|i=c".to_owned(),
                "a|i=b" => "c".to_owned(),
                other => other.to_owned(),
            }
        }
    }
    let factory = avatars().with_generator(Swap);
    let first = factory.create("a");
    let second = factory.create("a|i=b");
    assert_eq!(
        format!("|n={}|i={}|", first.name(), first.initials()),
        format!("|n={}|i={}|", second.name(), second.initials())
    );
    assert_ne!(first.content_hash(), second.content_hash());
    assert_ne!(first.cache_key(), second.cache_key());
}

#[test]
fn a_mixed_case_email_local_part_is_split_like_php() {
    // Fixture: `initials-email-mixed-case-local-part`.
    let avatar = avatars().create("Jane.Doe@example.com");
    assert_eq!(avatar.initials(), "JD");
}
