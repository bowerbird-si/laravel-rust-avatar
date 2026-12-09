//! The pure half of the HD surface: PHP `ImageExport`, `HDAvatarResponse` setters and helpers that
//! need no storage. The storage workflows (`HDAvatar`, `StorageOptimization`) are the Laravel
//! adapter's `HdAvatarService`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use common::*;
use image::GenericImageView as _;
use laravel_rust_avatar_core::{
    AvatarConfig, AvatarFactory, Color, Error, ExportOptions, HdConfig, ImageFormat, QualityConfig,
    ResponsiveSize, ResponsiveSizes, Shape, SpriteSheet, Variation, WatermarkOptions, WatermarkPosition,
    calculate_watermark_position, sanitize_filename, sanitize_storage_name,
};
use serde_json::{Value, json};

fn avatars() -> AvatarFactory {
    AvatarFactory::new(
        AvatarConfig::standalone_defaults()
            .backgrounds(colors(["#4CAF50"]))
            .foregrounds(colors(["#FFFFFF"])),
    )
    .expect("config")
}

/// The PHP outcome of an `hd.json` case.
fn php_hd(id: &str) -> Value {
    php_value("hd", id)
}

fn png_dimensions(uri: &str) -> (u32, u32) {
    let decoded = base64_decode(uri.strip_prefix("data:image/png;base64,").expect("data URI"));
    image::load_from_memory(&decoded).expect("decode").dimensions()
}

#[test]
fn watermark_positions_match_php() {
    let php = php_hd("export-watermark-positions");
    let positions = [
        (WatermarkPosition::TopLeft, "top-left"),
        (WatermarkPosition::TopRight, "top-right"),
        (WatermarkPosition::BottomLeft, "bottom-left"),
        (WatermarkPosition::BottomRight, "bottom-right"),
        (WatermarkPosition::Center, "center"),
    ];
    for (position, key) in positions {
        let expected = php[key].as_array().expect("xy");
        let expected = (
            u32::try_from(expected[0].as_i64().expect("x")).expect("x"),
            u32::try_from(expected[1].as_i64().expect("y")).expect("y"),
        );
        assert_eq!(
            calculate_watermark_position(position, 256, 256, 24),
            expected,
            "{key}"
        );
    }
    // PHP falls back to the bottom-right corner for a position it does not know.
    assert_eq!(php["unknown"], php["bottom-right"]);
    let unknown: Result<WatermarkPosition, Error> = "unknown".parse();
    assert_eq!(
        unknown.unwrap_or(WatermarkPosition::TopLeft),
        WatermarkPosition::BottomRight
    );
    // The margin is `intval(width * 0.05)`; the anchor uses the font size in pixels.
    assert_eq!(
        calculate_watermark_position(WatermarkPosition::TopLeft, 101, 50, 9),
        (5, 14)
    );
}

#[test]
fn watermark_is_drawn_on_the_image() {
    // PHP's `exportWithWatermark` rebuilds the avatar after drawing and loses the watermark.
    let avatar = avatars().create("Jane Doe").set_dimension(64, None);
    let plain = avatar.render().expect("render");
    let options = WatermarkOptions::new("(c) 2026").opacity(1.0).font_size(10.0);
    assert_eq!(
        WatermarkOptions::new("(c) 2026").opacity,
        0.3,
        "PHP's default, the alpha it passes to withTransparency()"
    );
    let marked = avatar
        .render_with_watermark(&options)
        .expect("watermarked render");
    assert_ne!(plain.rgba(), marked.rgba(), "the watermark changes pixels");
    // Bottom-right anchor: x = 64 - 3, y = 64 - 3; the text ends at it, above the baseline.
    let (plain_pixels, _) = plain.rgba().as_chunks::<4>();
    let (marked_pixels, _) = marked.rgba().as_chunks::<4>();
    let changed = plain_pixels
        .iter()
        .zip(marked_pixels)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some((i % 64, i / 64)))
        .collect::<Vec<_>>();
    assert!(!changed.is_empty());
    // Everything the watermark touched lies in the bottom-right corner, inside the margin.
    assert!(
        changed
            .iter()
            .all(|&(x, y)| (20..62).contains(&x) && (45..64).contains(&y)),
        "{changed:?}"
    );
}

#[test]
fn sanitize_filename_matches_php() {
    let php = php_hd("export-sanitize-filename");
    let expected = |key: &str| php[key].as_str().expect("name");
    assert_eq!(
        sanitize_filename("file/name\\with:unsafe*chars?\"<>|"),
        expected("unsafe_chars")
    );
    assert_eq!(
        sanitize_filename("file___with___multiple___underscores"),
        expected("multiple_underscores")
    );
    assert_eq!(
        sanitize_filename("___hello___"),
        expected("leading_trailing_underscores")
    );
    let long = usize::try_from(php["long_truncated_len"].as_i64().expect("len")).expect("len");
    assert_eq!(sanitize_filename(&"a".repeat(150)).len(), long);
    // The storage name keeps letters, digits, `_` and `-` (PHP `generateOptimizedFilename`).
    assert_eq!(sanitize_storage_name("John Doe"), "John_Doe");
    assert_eq!(
        sanitize_storage_name(" "),
        "avatar",
        "a file name even without usable characters"
    );
    assert_eq!(
        sanitize_storage_name("../../etc/passwd"),
        "______etc_passwd",
        "every other character becomes `_`"
    );
}

#[test]
fn export_options_and_stats_match_php() {
    let php = php_hd("export-formats-options-stats");
    // PHP lists `jpg` and `jpeg` as two formats; both spellings are one Rust variant.
    assert_eq!(php["formats"], json!(["png", "jpg", "jpeg", "webp"]));
    assert_eq!(
        ImageFormat::ALL
            .iter()
            .map(|f| f.content_type())
            .collect::<Vec<_>>(),
        ["image/png", "image/jpeg", "image/webp"]
    );
    assert_eq!(ImageFormat::from_extension("JPEG"), Some(ImageFormat::Jpeg));
    assert_eq!(ImageFormat::from_extension("bmp"), None);
    let error = "bmp".parse::<ImageFormat>().expect_err("unsupported");
    assert!(matches!(error, Error::UnsupportedFormat(_)), "{error}");

    // PHP's per-format defaults: quality 95 / 90 / 85.
    for (format, key) in [
        (ImageFormat::Png, "png"),
        (ImageFormat::Jpeg, "jpg"),
        (ImageFormat::Webp, "webp"),
    ] {
        let default = php["default_options"][key]["quality"].as_u64().expect("quality");
        assert_eq!(
            u64::from(ExportOptions::new(format).effective_quality()),
            default,
            "{key}"
        );
    }
    assert_eq!(
        ExportOptions::new(ImageFormat::Jpeg)
            .quality(42)
            .effective_quality(),
        42
    );

    let stats = avatars().create("A").set_dimension(256, 256).export_stats();
    assert_eq!((stats.width, stats.height), (256, 256));
    assert_eq!(stats.formats.len(), 3, "{}", php["stats"]["supported_formats"]);
    for (format, key) in [
        (ImageFormat::Png, "png"),
        (ImageFormat::Jpeg, "jpg"),
        (ImageFormat::Webp, "webp"),
    ] {
        let estimate = php["stats"]["estimated_file_sizes"][key]
            .as_str()
            .expect("estimate");
        let bytes: u64 = estimate
            .split(' ')
            .next()
            .expect("bytes")
            .parse()
            .expect("number");
        let actual = stats
            .estimated_bytes
            .iter()
            .find(|(f, _)| *f == format)
            .expect("format")
            .1;
        assert_eq!(actual, bytes, "{key}: {estimate}");
    }
}

#[test]
fn export_image_returns_encoded_bytes() {
    // Under Intervention Image 4, PHP writes the file and then throws a `TypeError`; the port
    // returns the encoded image and leaves writing to the caller.
    assert_eq!(
        php_error_class("hd", "export-image-writes-then-type-error"),
        "TypeError"
    );
    let side_effects = &case("hd", "export-image-writes-then-type-error")["expected"]["side_effects"];
    assert_eq!(
        side_effects["file_written_before_error"], true,
        "PHP wrote the file before failing"
    );

    let avatar = avatars().create("Jane Doe").set_dimension(32, 32);
    let png = avatar
        .export_image(&ExportOptions::new(ImageFormat::Png))
        .expect("encoded");
    assert_eq!(png.content_type(), "image/png");
    assert_eq!((png.width(), png.height()), (32, 32));
    assert_eq!(&png.bytes()[..4], &[0x89, b'P', b'N', b'G']);
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("out.png");
    png.save(&path).expect("written");
    assert_eq!(std::fs::read(&path).expect("file"), png.bytes());
}

#[test]
fn sprite_sheet_matches_php_layout() {
    let php = php_hd("export-sprite-sheet");
    assert_eq!(
        (php["width"].as_u64(), php["height"].as_u64()),
        (Some(96), Some(32)),
        "three 32px frames"
    );
    assert_eq!(php["mime"], "image/png");
    let avatar = avatars()
        .create("Sprite User")
        .set_dimension(32, None)
        .set_font_size(14.0);
    let sheet = SpriteSheet::new([
        Variation::new()
            .background(colors(["#ff0000"]).remove(0))
            .foreground(colors(["#ffffff"]).remove(0))
            .shape(Shape::Circle),
        Variation::new()
            .background(colors(["#00ff00"]).remove(0))
            .foreground(colors(["#000000"]).remove(0))
            .shape(Shape::Square),
        // carries over the foreground and shape of the previous variation
        Variation::new().background(colors(["#0000ff"]).remove(0)),
    ]);
    let image = avatar.render_sprite_sheet(&sheet).expect("sprite sheet");
    assert_eq!((image.width(), image.height()), (96, 32));
    let at = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 96 + x) * 4;
        image.rgba()[i..i + 4].try_into().expect("rgba")
    };
    assert_eq!(at(16, 4), [0xff, 0x00, 0x00, 255], "frame 1 fill");
    assert_eq!(at(48, 4), [0x00, 0xff, 0x00, 255], "frame 2 fill");
    assert_eq!(at(80, 4), [0x00, 0x00, 0xff, 255], "frame 3 fill");
    assert_eq!(at(0, 0)[3], 0, "frame 1 is a circle");
    // A square carries the default 1px border in the foreground color; inside it is the fill.
    assert_eq!(
        at(32, 0),
        [0x00, 0x00, 0x00, 255],
        "frame 2 is a square with a black border"
    );
    assert_eq!(at(36, 2), [0x00, 0xff, 0x00, 255], "frame 2 fill");
    assert_eq!(at(68, 2), [0x00, 0x00, 0xff, 0xff], "frame 3 fill");
    assert_eq!(at(64, 0), [0x00, 0x00, 0x00, 255], "frame 3 keeps the square");
    // Variations stay on the sprite sheet: the avatar itself is not changed.
    assert_eq!(avatar.background().as_str(), "#4CAF50");
    assert_eq!(avatar.shape(), Shape::Circle);
    assert_eq!(php["final_shape_after_carryover"], "square");
    assert_eq!(php["final_foreground_after_carryover"], "#000000");
    assert_eq!(php["final_background"], "#0000ff");

    // `sprite_width` sets the frame count (PHP: `sprite_width * avatar.width`).
    let wide = avatar
        .render_sprite_sheet(&SpriteSheet::new([Variation::new()]).sprite_width(4))
        .expect("sheet");
    assert_eq!((wide.width(), wide.height()), (128, 32));
    let error = avatar
        .render_sprite_sheet(&SpriteSheet::new([]))
        .expect_err("empty sheet");
    assert!(matches!(error, Error::Config(_)), "{error}");
}

#[test]
fn export_responsive_sizes_does_not_mutate_the_avatar() {
    // PHP's `exportResponsive` restores the dimensions afterwards and `createAndExport` forgets
    // to; the port never changes the avatar it renders sizes from.
    let avatar = avatars().create("Andi Budiman").set_dimension(100, 100);
    let sizes = ResponsiveSizes::builtin();
    let options = ExportOptions::new(ImageFormat::Webp);
    let images = avatar.export_responsive_sizes(&sizes, &options).expect("sizes");
    assert_eq!(images.len(), 6);
    for (image, (name, size)) in images.iter().zip(sizes.iter()) {
        assert_eq!(image.name, name);
        assert_eq!(
            (image.image.width(), image.image.height()),
            (size.width, size.effective_height()),
            "{name}"
        );
        assert_eq!(image.image.format(), ImageFormat::Webp);
    }
    assert_eq!(
        (avatar.width(), avatar.height(), avatar.font_size()),
        (100, 100, 48.0)
    );

    // `ImageExport::exportResponsiveSizes`: a missing height is the width, a missing font size
    // is `floor(width * 0.375)`.
    let mut custom = ResponsiveSizes::new();
    custom.insert("tiny", ResponsiveSize::new(10).height(20));
    let images = avatar
        .export_responsive_sizes(&custom, &ExportOptions::default())
        .expect("sizes");
    assert_eq!((images[0].image.width(), images[0].image.height()), (10, 20));
    assert_eq!(images[0].size.effective_font_size(), 3.0);
}

#[test]
fn responsive_sizes_over_the_batch_limit_are_refused_first() {
    // Every size is an image to render and keep, so the count has the batch limit.
    let mut config = AvatarConfig::standalone_defaults();
    config.limits.max_batch_size = 5;
    let avatar = AvatarFactory::new(config).expect("config").create("Andi Budiman");
    let error = avatar
        .export_responsive_sizes(&ResponsiveSizes::builtin(), &ExportOptions::default())
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: laravel_rust_avatar_core::Limit::BatchSize,
                actual: 6,
                max: 5,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn placeholder_is_a_blurred_copy_at_the_requested_size() {
    let avatar = avatars().create("Lazy User").set_dimension(128, 128);
    assert_eq!(
        png_dimensions(&avatar.to_placeholder().expect("default placeholder")),
        (64, 64)
    );
    let uri = avatar.to_placeholder_sized(32, 32).expect("placeholder");
    assert_eq!(png_dimensions(&uri), (32, 32));
    // Blurred: not identical to the sharp render at the same size, and smoother (a lower total
    // variation between neighboring opaque pixels).
    let decoded = base64_decode(uri.strip_prefix("data:image/png;base64,").expect("prefix"));
    let blurred = image::load_from_memory(&decoded).expect("decode").to_rgba8();
    let sharp = avatar.clone().set_dimension(32, 32).render().expect("sharp");
    let total_variation = |rgba: &[u8]| -> u64 {
        let at = |x: usize, y: usize| &rgba[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        let mut sum = 0;
        for y in 0..32 {
            for x in 0..31 {
                let (a, b) = (at(x, y), at(x + 1, y));
                if a[3] == 255 && b[3] == 255 {
                    sum += (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>();
                }
            }
        }
        sum
    };
    assert_ne!(blurred.as_raw(), sharp.rgba());
    assert!(total_variation(blurred.as_raw()) < total_variation(sharp.rgba()));
    assert_eq!(
        (avatar.width(), avatar.height(), avatar.font_size()),
        (128, 128, 48.0),
        "unchanged"
    );
}

#[test]
fn content_hash_and_filename_are_stable() {
    let php = php_hd("hd-response-content-hash-and-filename");
    assert_eq!(php["same_input_same_hash"], true);
    assert_eq!(php["different_bg_different_hash"], true);
    let avatar = avatars()
        .create("Test User")
        .set_background(colors(["#112233"]).remove(0))
        .set_foreground(colors(["#ffffff"]).remove(0));
    let hash = avatar.content_hash();
    assert_eq!(avatar.clone().content_hash(), hash);
    assert_eq!(
        hash.len(),
        16,
        "a 64-bit prefix of SHA-256 (PHP: 8 hex characters of MD5)"
    );
    let other = avatar.clone().set_background(Color::rgb(0xff, 0, 0));
    assert_ne!(other.content_hash(), hash);
    assert_eq!(avatar.filename(ImageFormat::Png), format!("{hash}.png"));

    // The base64 cache key carries the prefix and the resolved style, not only the name
    // (upstream issue 182).
    let key = avatar.cache_key();
    assert!(
        key.starts_with("avatar_") && key.len() == "avatar_".len() + 64,
        "{key}"
    );
    assert_ne!(key, other.cache_key());
    assert_ne!(
        key,
        avatars()
            .create("Other User")
            .set_background(colors(["#112233"]).remove(0))
            .cache_key()
    );
    let prefixed = AvatarFactory::new(
        AvatarConfig::standalone_defaults()
            .cache(laravel_rust_avatar_core::CacheConfig::default().key_prefix("pfx_")),
    )
    .expect("config")
    .create("Test User");
    assert!(prefixed.cache_key().starts_with("pfx_"));
}

#[test]
fn quality_and_hd_settings_are_plain_data() {
    let php = php_hd("hd-response-defaults-and-setters");
    let mut quality = QualityConfig::default();
    quality.set(ImageFormat::Png, 80);
    let expected = u8::try_from(php["after"]["png_quality"].as_i64().expect("png_quality")).expect("quality");
    assert_eq!(quality.get(ImageFormat::Png), expected, "`setQuality('png', 80)`");
    let mut hd = HdConfig::laravel_defaults();
    hd.enabled = false;
    hd.responsive_sizes
        .insert("custom", ResponsiveSize::new(384).height(384).font_size(144.0));
    assert_eq!(hd.responsive_size("custom").expect("size").font_size, Some(144.0));
    assert!(matches!(
        hd.responsive_size("nope"),
        Err(Error::UnknownResponsiveSize(_))
    ));
    // `setHDMode(false)` only changes the flag: the dimensions the constructor applied stay.
    assert_eq!((hd.width, hd.height, hd.font_size), (512, 512, 192.0));
    assert_eq!(php["after"]["width_unchanged_after_setHDMode_false"], 512);
    assert_eq!(php["before"]["hdEnabled"], true);
    assert_eq!(php["after"]["hdEnabled"], false);
    // PHP forces the Imagick driver for HD, which fails where only GD is installed.
    assert_eq!(php["before"]["driver"], "imagick");
    assert_eq!(
        php_error_class("hd", "hd-response-forced-imagick-on-gd-only"),
        "Intervention\\Image\\Exceptions\\MissingDependencyException"
    );
    assert_eq!(php["after"]["exported_files_empty"], json!([]));
}
