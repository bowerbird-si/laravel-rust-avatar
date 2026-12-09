//! `RenderLimits`: what stops oversized work before it allocates, and what identifies a file.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests fail on invalid fixtures or setup"
)]

use laravel_rust_avatar_core::{
    AvatarConfig, AvatarFactory, Color, Error, InitialsGenerator, InitialsOptions, Limit, RenderLimits,
    SpriteSheet, Variation, WatermarkOptions, WatermarkPosition,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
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
fn a_long_name_is_refused_before_anything_is_made_for_it() {
    // The initials generator counts its calls: a name over the limit must not reach it.
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults())
        .expect("the default settings are valid")
        .with_generator(move |_: &str, _: &InitialsOptions| {
            seen.fetch_add(1, Ordering::SeqCst);
            String::from("X")
        });
    let limit = avatars.config().limits.max_name_bytes;
    let long = "a".repeat(limit + 1);
    for error in [
        avatars.try_create(&long).err().unwrap(),
        avatars.create("Citra").try_with_name(&long).err().unwrap(),
    ] {
        assert!(
            matches!(
                error,
                Error::LimitExceeded {
                    limit: Limit::NameBytes,
                    ..
                }
            ),
            "{error}"
        );
    }
    let accepted = avatars.try_create("a".repeat(limit)).unwrap();
    assert_eq!(accepted.name().len(), limit);
    assert_eq!(accepted.initials(), "X");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "only the accepted names reach the generator"
    );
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
fn a_glyph_far_outside_the_canvas_is_skipped() {
    // A font size near `u32::MAX` passes a limit set that high. Such glyphs have boxes far
    // outside `i32`: they are skipped like any glyph off the canvas, not an overflow.
    let limits = RenderLimits::default().max_font_size(u32::MAX);
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults().limits(limits)).expect("config");
    let plain = avatars.create("Citra").render().expect("render");
    for (text, position) in [
        ("_", WatermarkPosition::TopLeft),
        ("__", WatermarkPosition::TopRight),
        ("AB", WatermarkPosition::Center),
        ("A_", WatermarkPosition::BottomLeft),
        ("AA", WatermarkPosition::BottomRight),
    ] {
        let options = WatermarkOptions::new(text).position(position).font_size(3.0e9);
        let image = avatars
            .create("Citra")
            .render_with_watermark(&options)
            .expect("a watermark off the canvas is skipped");
        assert_eq!(image.rgba(), plain.rgba(), "{text} {position:?}");
    }
    // The initials go the same way: at two such font sizes the image is the same, because no
    // glyph is drawn at either.
    let at = |font_size: f64| {
        avatars
            .create("Citra")
            .set_font_size(font_size)
            .render()
            .expect("render")
    };
    assert_eq!(at(3.0e9).rgba(), at(3.5e9).rgba());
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
fn the_digest_follows_the_initials_not_only_the_name() {
    // Two generators that give different initials for the same name and count give different
    // files and cache keys.
    let backwards = AvatarFactory::new(AvatarConfig::standalone_defaults())
        .expect("the default settings are valid")
        .with_generator(|name: &str, _: &InitialsOptions| name.chars().rev().collect::<String>());
    let fixed = AvatarFactory::new(AvatarConfig::standalone_defaults())
        .expect("the default settings are valid")
        .with_generator(|_: &str, _: &InitialsOptions| String::from("X"));
    let (first, second) = (backwards.create("Jane Doe"), fixed.create("Jane Doe"));
    assert_eq!((first.chars(), second.chars()), (2, 2));
    assert_ne!(first.initials(), second.initials());
    assert_ne!(first.content_digest(), second.content_digest());
    assert_ne!(
        first.filename(laravel_rust_avatar_core::ImageFormat::Png),
        second.filename(laravel_rust_avatar_core::ImageFormat::Png)
    );
    assert_ne!(first.cache_key(), second.cache_key());
    assert_eq!(first.content_hash(), first.content_digest()[..16]);
}

#[test]
fn a_mixed_case_email_local_part_is_split_like_php() {
    // Fixture: `initials-email-mixed-case-local-part`.
    let avatar = avatars().create("Jane.Doe@example.com");
    assert_eq!(avatar.initials(), "JD");
}
