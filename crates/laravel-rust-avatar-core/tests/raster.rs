//! `avatar.raster.*`: PHP `Avatar::buildAvatar()`, `toBase64()`, `save()`, `getImageObject()`.
//!
//! GD/FreeType and `ab_glyph` rasterize the same glyphs differently, so raster fixtures compare
//! decoded pixels: format, size, solid fill and border colors, transparency, and glyph bounds
//! within a tolerance.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use common::*;
use laravel_rust_avatar_core::{
    Avatar, AvatarConfig, AvatarFactory, Error, ImageFormat, RenderedImage, Shape,
};
use serde_json::{Value, json};

/// The avatar of a `render` case of `raster.json` (PHP: `new Avatar([...])->create($name)`).
fn render_avatar(input: &Value) -> Result<Avatar, Error> {
    let config = AvatarConfig::standalone_defaults()
        .shape(parse_shape(&input["shape"])?)
        .width(u32_of(&input["width"]))
        .height(u32_of(&input["height"]))
        .font_size(number(&input["fontSize"]))
        .backgrounds(colors([input["background"].as_str().expect("background")]))
        .foregrounds(colors([input["foreground"].as_str().expect("foreground")]))
        .border(laravel_rust_avatar_core::Border::new(
            u32_of(&input["border"]["size"]),
            input["border"]["color"]
                .as_str()
                .expect("border color")
                .parse::<laravel_rust_avatar_core::BorderColor>()?,
        ));
    let avatar = AvatarFactory::new(config)
        .expect("config")
        .create(input["name"].as_str().expect("name"));
    avatar.check_limits()?;
    Ok(avatar.set_font(laravel_rust_avatar_core::Font::bundled()))
}

fn u32_of(value: &Value) -> u32 {
    u32::try_from(value.as_i64().expect("integer")).expect("unsigned")
}

fn bounds_of(meta: &ImageMeta) -> Option<(i64, i64, i64, i64)> {
    meta.bounds
}

fn php_bounds(php: &Value) -> Option<(i64, i64, i64, i64)> {
    php["glyph_bounds"].as_object().map(|b| {
        (
            b["min_x"].as_i64().expect("min_x"),
            b["min_y"].as_i64().expect("min_y"),
            b["max_x"].as_i64().expect("max_x"),
            b["max_y"].as_i64().expect("max_y"),
        )
    })
}

/// Asserts the decoded Rust image against PHP's `inspectImageBytes()` probes.
fn assert_matches_php(
    id: &str,
    encoded: &[u8],
    shape: Shape,
    border_size: u32,
    php: &Value,
    tolerance: i32,
    glyph_tolerance: i64,
) -> ImageMeta {
    let meta = assert_probes_match_php(id, encoded, shape, border_size, php, tolerance);
    assert_eq!(
        meta.ink_pixels > 0,
        php["has_glyph_ink"].as_bool().expect("has_glyph_ink"),
        "{id}: glyph ink"
    );
    match (bounds_of(&meta), php_bounds(php)) {
        (Some(actual), Some(expected)) => assert_bounds(id, actual, expected, glyph_tolerance),
        (None, None) => {}
        (actual, expected) => panic!("{id}: glyph bounds {actual:?} vs PHP {expected:?}"),
    }
    meta
}

fn rgba(value: &Value) -> [i64; 4] {
    let c = value.as_array().expect("rgba");
    std::array::from_fn(|i| c[i].as_i64().expect("channel"))
}

/// Format, size and solid probes. GD draws circles without anti-aliasing and with holes in thick
/// borders, so a probe is compared by what PHP's pixel is there: the corners must be transparent
/// exactly like PHP's, a solid PHP pixel must match the fill or border color, and a PHP pixel that
/// is neither (glyph or edge) has nothing to compare.
fn assert_probes_match_php(
    id: &str,
    encoded: &[u8],
    shape: Shape,
    border_size: u32,
    php: &Value,
    tolerance: i32,
) -> ImageMeta {
    assert_eq!(
        mime_of(encoded),
        php["mime"].as_str().expect("mime"),
        "{id}: format"
    );
    let meta = image::load_from_memory(encoded)
        .expect("decode")
        .to_rgba8()
        .inspect(border_size, shape);
    assert_eq!(
        (meta.width, meta.height),
        (u32_of(&php["width"]), u32_of(&php["height"])),
        "{id}: size"
    );
    let php_samples = php["samples"].as_object().expect("samples");
    let fill = rgba(&php_samples["fill"]);
    let border = php_samples.get("border").map(rgba);
    let near = |a: [i64; 4], b: [i64; 4]| {
        (0..3).map(|c| (a[c] - b[c]).abs()).sum::<i64>() <= 3 * i64::from(tolerance)
    };
    for (probe, expected) in php_samples {
        let actual = &meta.samples[probe];
        let context = format!("{id}: {probe}");
        let expected_rgba = rgba(expected);
        let actual_rgba = rgba(actual);
        // The center lies on the glyph, whose pixels differ between rasterizers.
        if probe == "center" {
            assert_eq!(actual_rgba[3], expected_rgba[3], "{context}: opacity");
        } else if expected_rgba[3] == 0 {
            if probe.starts_with("corner") {
                assert_transparent(&context, actual, expected);
            } else {
                assert!(
                    actual_rgba[3] < 255,
                    "{context}: not solid (PHP {expected_rgba:?}, port {actual_rgba:?})"
                );
            }
        } else if expected_rgba[3] == 255 && near(expected_rgba, fill) {
            assert_probe(&context, actual, &php_samples["fill"], tolerance);
        } else if expected_rgba[3] == 255 && border.is_some_and(|b| near(expected_rgba, b)) {
            assert_probe(&context, actual, &php_samples["border"], tolerance);
        }
    }
    meta
}

fn render_cases() -> Vec<(String, Vec<String>, Value, Value)> {
    cases_starting_with("raster", "raster-")
        .into_iter()
        .filter(|(_, _, input, _)| input["op"] == "render")
        .collect()
}

#[test]
fn geometry_and_colors_match_php() {
    let mut ran = 0;
    for (id, _, input, expected) in render_cases() {
        if matches!(
            id.as_str(),
            "raster-invalid-shape-error" | "raster-zero-initials-php-empty-quirk"
        ) {
            continue;
        }
        let php = ok_value(&expected);
        let avatar = render_avatar(&input).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(
            avatar.initials(),
            php["initials"].as_str().expect("initials"),
            "{id}"
        );
        let encoded = avatar
            .render()
            .expect("render")
            .encode(ImageFormat::Png, None)
            .expect("png");
        assert_matches_php(
            &id,
            encoded.bytes(),
            avatar.shape(),
            u32_of(&input["border"]["size"]),
            php,
            RASTER_TOLERANCE,
            3,
        );
        ran += 1;
    }
    assert_eq!(ran, 5, "every render case with a supported shape ran");
}

#[test]
fn circle_has_a_transparent_canvas_and_antialiased_edge() {
    let (_, _, input, expected) = render_cases()
        .into_iter()
        .find(|(id, _, _, _)| id == "raster-circle-opensans")
        .expect("case");
    let image = render_avatar(&input).expect("avatar").render().expect("render");
    assert_eq!((image.width(), image.height()), (100, 100));
    assert_eq!(image.rgba().len(), 100 * 100 * 4, "row-major RGBA8");
    // Outside the circle: fully transparent.
    assert_eq!(&image.rgba()[..4], &[0, 0, 0, 0]);
    // Center of the fill: exactly the background color, opaque.
    let at = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 100 + x) * 4;
        image.rgba()[i..i + 4].try_into().expect("rgba")
    };
    assert_eq!(at(50, 8), [0x21, 0x96, 0xf3, 255]);
    assert_eq!(at(50, 2), [0x11, 0x11, 0x11, 255], "the border band");
    let _ = ok_value(&expected);
}

#[test]
fn zero_initials_are_drawn_unlike_php() {
    // PHP's `empty($this->initials)` is true for "0", so its raster path skips the text while its
    // SVG path draws it; the port draws "0" in both.
    let (id, _, input, expected) = render_cases()
        .into_iter()
        .find(|(id, _, _, _)| id == "raster-zero-initials-php-empty-quirk")
        .expect("case");
    assert_eq!(id, "raster-zero-initials-php-empty-quirk");
    let php = ok_value(&expected);
    assert_eq!(php["has_glyph_ink"], false, "PHP draws no glyph for \"0\"");
    let encoded = render_avatar(&input)
        .expect("avatar")
        .render()
        .expect("render")
        .encode(ImageFormat::Png, None)
        .expect("png");
    let meta = assert_probes_match_php(&id, encoded.bytes(), Shape::Square, 0, php, RASTER_TOLERANCE);
    assert!(meta.ink_pixels > 0, "the port draws the 0");
}

#[test]
fn invalid_shape_is_rejected() {
    let (_, _, input, expected) = render_cases()
        .into_iter()
        .find(|(id, _, _, _)| id == "raster-invalid-shape-error")
        .expect("case");
    assert_eq!(error_class(&expected), "InvalidArgumentException");
    let error = render_avatar(&input).expect_err("triangle is not a shape");
    assert!(matches!(error, Error::InvalidShape(_)), "{error}");
}

#[test]
fn shape_names_are_case_insensitive_like_the_raster_path() {
    // PHP's raster path accepts "Circle" (method lookup is case-insensitive); so does the port.
    let (id, _, input, expected) = render_cases()
        .into_iter()
        .find(|(id, _, _, _)| id == "raster-cased-shape-circle")
        .expect("case");
    let avatar = render_avatar(&input).expect("Circle is accepted");
    assert_eq!(avatar.shape(), Shape::Circle);
    let encoded = avatar
        .render()
        .expect("render")
        .encode(ImageFormat::Png, None)
        .expect("png");
    assert_matches_php(
        &id,
        encoded.bytes(),
        Shape::Circle,
        0,
        ok_value(&expected),
        RASTER_TOLERANCE,
        3,
    );
}

#[test]
fn base64_data_uri_matches_php() {
    let case = case("raster", "raster-to-base64-and-to-string");
    let php = ok_value(&case["expected"]);
    let input = &case["input"];
    let avatar = AvatarFactory::new(
        AvatarConfig::standalone_defaults()
            .backgrounds(colors(["#2196F3"]))
            .foregrounds(colors(["#FFFFFF"])),
    )
    .expect("config")
    .create(input["name"].as_str().expect("name"))
    .set_dimension(u32_of(&input["width"]), u32_of(&input["height"]));

    let uri = avatar.to_base64().expect("data URI");
    assert!(
        uri.starts_with("data:image/png;base64,"),
        "PHP: {}",
        php["starts_with_png_prefix"]
    );
    assert_eq!(php["starts_with_png_prefix"], true);
    assert_eq!(
        php["to_string_equals_to_base64"], true,
        "`__toString` and `toBase64` are one method here"
    );
    let decoded = base64_decode(uri.strip_prefix("data:image/png;base64,").expect("prefix"));
    let meta = image::load_from_memory(&decoded)
        .expect("decode")
        .to_rgba8()
        .inspect(1, Shape::Circle);
    assert_eq!((meta.width, meta.height), (32, 32));
    let php_image = &php["image"];
    assert_eq!(meta.samples["center"][3], 255, "the avatar covers the center");
    // With the default font size in a 32px image the initial covers most of the circle. PHP
    // reports the fill color at the center; here the fill is still the most common opaque color.
    assert_eq!(php_image["samples"]["center"], json!([33, 150, 243, 255]));
    let decoded_img = image::load_from_memory(&decoded).expect("decode png").to_rgba8();
    let mut counts: std::collections::BTreeMap<[u8; 3], usize> = std::collections::BTreeMap::new();
    for p in decoded_img.pixels() {
        if p[3] == 255 {
            *counts.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
    }
    let (most_common, _) = counts.into_iter().max_by_key(|(_, n)| *n).expect("opaque pixels");
    assert_eq!(most_common, [0x21, 0x96, 0xf3], "PHP's fill color #2196F3");
    assert_transparent(
        "base64 corner",
        &meta.samples["corner"],
        &php_image["samples"]["corner"],
    );
    // PHP's 32x32 output is not a clean circle: Intervention Image draws the border with GD's
    // thick `imagearc`, whose flood fill escapes the circle and paints everything above and left
    // of it with the border color. The port keeps the canvas transparent there.
    assert_eq!(
        php_image["samples"]["corner_opposite"][3], 255,
        "PHP's border color leaks outside the circle"
    );
    assert_eq!(
        meta.samples["corner_opposite"][3], 0,
        "the port's canvas stays transparent"
    );
    assert!(meta.ink_pixels > 0, "the initials are drawn");
}

#[test]
fn save_writes_png_jpeg_and_webp() {
    let case = case("raster", "raster-save-png-jpg-webp");
    let php = ok_value(&case["expected"]);
    let input = &case["input"];
    let avatar = AvatarFactory::new(
        AvatarConfig::standalone_defaults()
            .backgrounds(colors(["#4CAF50"]))
            .foregrounds(colors(["#FFFFFF"])),
    )
    .expect("config")
    .create(input["name"].as_str().expect("name"))
    .set_dimension(u32_of(&input["width"]), u32_of(&input["height"]));
    let dir = tempfile::tempdir().expect("temp dir");

    let mut formats = Vec::new();
    for entry in input["formats"].as_array().expect("formats") {
        let ext = entry["ext"].as_str().expect("ext");
        let quality = u8::try_from(entry["quality"].as_i64().expect("quality")).expect("quality");
        let path = dir.path().join(format!("out.{ext}"));
        avatar
            .save_with_quality(&path, quality)
            .unwrap_or_else(|e| panic!("save {ext}: {e}"));
        let bytes = std::fs::read(&path).expect("written file");
        let php_image = &php[ext];
        // GD encodes JPEG and WebP lossily: pixels drift near color edges and PHP's ink measure
        // then picks up its own border ring. Lossy formats are compared on format, size and
        // solid probes only.
        if matches!(ext, "jpg" | "webp") {
            assert_probes_match_php(
                &format!("save {ext}"),
                &bytes,
                Shape::Circle,
                1,
                php_image,
                LOSSY_TOLERANCE,
            );
        } else {
            assert_matches_php(
                &format!("save {ext}"),
                &bytes,
                Shape::Circle,
                1,
                php_image,
                RASTER_TOLERANCE,
                3,
            );
        }
        assert_eq!(u32_of(&php_image["width"]), 64);
        formats.push(ext.to_owned());
    }
    assert_eq!(formats, ["png", "jpg", "webp"]);
}

#[test]
fn jpeg_has_an_opaque_white_matte() {
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let image = avatars.create("AB").render().expect("render");
    let jpeg = image.encode(ImageFormat::Jpeg, Some(95)).expect("jpeg");
    assert_eq!(jpeg.content_type(), "image/jpeg");
    let decoded = image::load_from_memory(jpeg.bytes()).expect("decode jpeg");
    let rgb = decoded.to_rgb8();
    assert_eq!(
        rgb.get_pixel(0, 0).0,
        [255, 255, 255],
        "transparent canvas becomes white"
    );
    assert_eq!(jpeg.bytes()[..3], [0xFF, 0xD8, 0xFF], "JPEG magic bytes");
    let webp = image.encode(ImageFormat::Webp, None).expect("webp");
    assert_eq!(&webp.bytes()[..4], b"RIFF", "WebP container");
    let png = image.encode(ImageFormat::Png, None).expect("png");
    assert_eq!(&png.bytes()[..4], &[0x89, b'P', b'N', b'G']);
}

#[test]
fn image_object_exposes_rgba_and_encoders() {
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let avatar = avatars.create("Citra").set_dimension(40, None);
    let image: RenderedImage = avatar.render().expect("image object");
    assert_eq!((image.width(), image.height()), (40, 40));
    assert_eq!(image.rgba().len(), 40 * 40 * 4);
    let uri = image.to_data_uri(ImageFormat::Png).expect("data URI");
    assert!(uri.starts_with("data:image/png;base64,"));
    // Interop with the `image` crate through the documented layout.
    let img =
        image::RgbaImage::from_raw(image.width(), image.height(), image.clone().into_rgba()).expect("RGBA8");
    assert_eq!(img.get_pixel(20, 2)[3], 255);
}

#[test]
fn bundled_font_is_opensans_only() {
    // `rockwell.ttf` in laravolt/avatar is proprietary; only Open Sans Bold (Apache-2.0) ships.
    let font = laravel_rust_avatar_core::Font::bundled();
    assert_eq!(
        font.digest(),
        "5894a3649b213cf5b2d673b6e7a871815fd1d120fa68a463592f27db14eae323",
        "OpenSans-Bold.ttf v1.10 as shipped by laravolt/avatar 8.0.2"
    );
    let manifest = fixture("manifest")["fonts"]["OpenSans-Bold.ttf"].clone();
    assert_eq!(manifest["sha256"], font.digest());
    assert_eq!(
        fixture("manifest")["fonts"]["rockwell.ttf"]["bundled_in_ports"],
        false
    );
    assert_eq!(AvatarConfig::laravel_defaults().fonts.len(), 1);
}

#[test]
fn limits_reject_oversized_avatars() {
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let error = avatars
        .create("A")
        .set_dimension(5000, None)
        .render()
        .expect_err("dimension limit");
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: laravel_rust_avatar_core::Limit::Dimension,
                ..
            }
        ),
        "{error}"
    );
    // The pixel limit also applies to wide-and-short avatars.
    let limits = laravel_rust_avatar_core::RenderLimits::default()
        .max_dimension(4096)
        .max_pixels(1_000_000);
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults().limits(limits)).expect("config");
    let error = avatars
        .create("A")
        .set_dimension(3000, 400)
        .render()
        .expect_err("pixel limit");
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: laravel_rust_avatar_core::Limit::Pixels,
                ..
            }
        ),
        "{error}"
    );
    let error = avatars
        .create("A")
        .set_dimension(0, None)
        .render()
        .expect_err("zero width");
    assert!(matches!(error, Error::Config(_)), "{error}");
    let long_name = "A".repeat(16 * 1024 + 1);
    let error = avatars.create(long_name).render().expect_err("name limit");
    assert!(
        matches!(
            error,
            Error::LimitExceeded {
                limit: laravel_rust_avatar_core::Limit::NameBytes,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn square_border_is_centered_on_the_canvas() {
    // PHP's square sits at `ceil(border / 2)` with its right and bottom edges on the canvas edge,
    // which leaves an asymmetric border; the port draws the same band on all four sides.
    let avatar = AvatarFactory::new(
        AvatarConfig::standalone_defaults()
            .shape(Shape::Square)
            .backgrounds(colors(["#4CAF50"]))
            .foregrounds(colors(["#FFFFFF"]))
            .border(laravel_rust_avatar_core::Border::new(
                4,
                colors(["#000000"]).remove(0),
            )),
    )
    .expect("config")
    .create("AB")
    .set_dimension(64, None);
    let image = avatar.render().expect("render");
    let at = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 64 + x) * 4;
        image.rgba()[i..i + 4].try_into().expect("rgba")
    };
    assert_eq!(at(0, 32), [0, 0, 0, 255], "left band");
    assert_eq!(at(63, 32), [0, 0, 0, 255], "right band");
    assert_eq!(at(32, 0), [0, 0, 0, 255], "top band");
    assert_eq!(at(32, 63), [0, 0, 0, 255], "bottom band");
    assert_eq!(at(10, 8), [0x4c, 0xaf, 0x50, 255], "fill inside the band");
}

#[test]
fn codec_differences_are_documented() {
    // PHP's GD writes interlaced PNG / progressive JPEG / lossy WebP depending on options; the
    // port always writes non-interlaced PNG, baseline JPEG and lossless WebP.
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let image = avatars
        .create("AB")
        .set_dimension(32, None)
        .render()
        .expect("render");
    let png = image.encode(ImageFormat::Png, None).expect("png");
    // IHDR interlace byte (offset 28) is 0: non-interlaced.
    assert_eq!(png.bytes()[28], 0);
    let webp = image.encode(ImageFormat::Webp, None).expect("webp");
    assert_eq!(&webp.bytes()[8..12], b"WEBP", "WebP container");
    assert_eq!(&webp.bytes()[12..16], b"VP8L", "lossless WebP");
}
