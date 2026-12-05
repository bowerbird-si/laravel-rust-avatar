//! Shared helpers for the PHP conformance tests (`conformance/fixtures/*.json`).
#![allow(dead_code)]

use std::collections::BTreeMap;

use laravel_rust_avatar_core::{
    Avatar, AvatarConfig, AvatarFactory, BorderColor, Color, Error, Font, InitialsGenerator, InitialsOptions,
    Shape, Theme,
};
use serde_json::{Value, json};

/// The font `laravolt/avatar` ships under an open licence; `rockwell.ttf` is proprietary and never bundled.
pub const OPEN_SANS: &str = "OpenSans-Bold.ttf";
const PROPRIETARY_FONT: &str = "rockwell.ttf";

pub fn fixture(suite: &str) -> Value {
    let path = format!(
        "{}/../../conformance/fixtures/{suite}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {path}: {e}"))
}

/// Every case of a suite: `(id, abilities, input, expected)`.
pub fn cases(suite: &str) -> Vec<(String, Vec<String>, Value, Value)> {
    fixture(suite)["cases"]
        .as_array()
        .expect("cases array")
        .iter()
        .map(|case| {
            (
                case["id"].as_str().expect("id").to_owned(),
                abilities(case),
                case["input"].clone(),
                case["expected"].clone(),
            )
        })
        .collect()
}

/// The cases of a suite whose ids start with `prefix`.
pub fn cases_starting_with(suite: &str, prefix: &str) -> Vec<(String, Vec<String>, Value, Value)> {
    cases(suite)
        .into_iter()
        .filter(|(id, _, _, _)| id.starts_with(prefix))
        .collect()
}

/// The cases of a suite that list `ability`.
pub fn cases_for_ability(suite: &str, ability: &str) -> Vec<(String, Vec<String>, Value, Value)> {
    cases(suite)
        .into_iter()
        .filter(|(_, abilities, _, _)| abilities.iter().any(|a| a == ability))
        .collect()
}

pub fn case(suite: &str, id: &str) -> Value {
    fixture(suite)["cases"]
        .as_array()
        .expect("cases array")
        .iter()
        .find(|case| case["id"] == id)
        .unwrap_or_else(|| panic!("no case {id} in {suite}.json"))
        .clone()
}

fn abilities(case: &Value) -> Vec<String> {
    case["abilities"]
        .as_array()
        .expect("abilities")
        .iter()
        .map(|a| a.as_str().expect("ability id").to_owned())
        .collect()
}

/// The `value` of a case whose PHP outcome is `ok`.
pub fn ok_value(expected: &Value) -> &Value {
    assert_eq!(expected["status"], "ok", "PHP outcome was an error: {expected}");
    &expected["value"]
}

/// The owned `value` of a case whose PHP outcome is `ok`.
pub fn php_value(suite: &str, id: &str) -> Value {
    ok_value(&case(suite, id)["expected"]).clone()
}

/// The error class of a case whose PHP outcome is an error.
pub fn error_class(expected: &Value) -> &str {
    assert_eq!(expected["status"], "error", "PHP outcome was ok: {expected}");
    expected["class"].as_str().expect("error class")
}

/// The error class of a case whose PHP outcome is an error.
pub fn php_error_class(suite: &str, id: &str) -> String {
    error_class(&case(suite, id)["expected"]).to_owned()
}

/// Builds the Rust config for a case's `profile`: `standalone` (`new Avatar()`), `laravel_config`
/// (`config/config.php`) or `custom` (a PHP config array over PHP's class fallbacks).
pub fn config_for(profile: &str, config: Option<&Value>) -> AvatarConfig {
    match profile {
        "standalone" => AvatarConfig::standalone_defaults(),
        "laravel_config" => AvatarConfig::laravel_defaults(),
        "custom" => {
            let overlay = config.expect("a custom profile needs a config");
            let mut base =
                serde_json::to_value(AvatarConfig::standalone_defaults()).expect("serialize config");
            merge(&mut base, overlay);
            serde_json::from_value(base).unwrap_or_else(|e| panic!("custom config: {e}"))
        }
        other => panic!("unknown profile {other}"),
    }
}

/// Overlays `overlay` onto `base`, merging nested objects key by key (PHP's `+` for `border`).
/// PHP's camelCase keys (`fontSize`) map onto the Rust field names (`font_size`).
fn merge(base: &mut Value, overlay: &Value) {
    let (Value::Object(base), Value::Object(overlay)) = (&mut *base, overlay) else {
        panic!("merge expects objects");
    };
    for (key, value) in overlay {
        let key = match key.as_str() {
            "fontSize" => "font_size".to_owned(),
            "fontFamily" => "font_family".to_owned(),
            other => other.to_owned(),
        };
        match base.get_mut(&key) {
            Some(slot @ Value::Object(_)) if value.is_object() => merge(slot, value),
            Some(slot) => *slot = value.clone(),
            None => {
                base.insert(key, value.clone());
            }
        }
    }
}

pub fn parse_color(value: &Value) -> Result<Color, Error> {
    Color::parse(value.as_str().expect("color string"))
}

/// Parses a list of color strings for the config builders.
pub fn colors<'a>(list: impl IntoIterator<Item = &'a str>) -> Vec<Color> {
    list.into_iter()
        .map(|c| Color::parse(c).expect("valid color"))
        .collect()
}

pub fn parse_shape(value: &Value) -> Result<Shape, Error> {
    value.as_str().expect("shape string").parse()
}

fn parse_border_color(value: &Value) -> Result<BorderColor, Error> {
    value.as_str().expect("border color").parse()
}

fn theme_from(value: &Value) -> Theme {
    serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("theme: {e}"))
}

/// Runs the ordered PHP-attribute operations of a case and records a snapshot for every `snapshot` op.
pub struct Runner {
    pub avatar: Avatar,
    pub snapshots: BTreeMap<String, Value>,
    /// The last SVG produced by a `toSvg` op.
    pub svg: Option<String>,
}

impl Runner {
    pub fn new(input: &Value) -> Self {
        let config = config_for(
            input["profile"].as_str().unwrap_or("standalone"),
            input.get("config"),
        );
        let factory = AvatarFactory::new(config).expect("valid config");
        Self {
            avatar: factory.create(""),
            snapshots: BTreeMap::new(),
            svg: None,
        }
    }

    pub fn factory(&self) -> AvatarFactory {
        AvatarFactory::new(self.avatar.config().clone()).expect("valid config")
    }

    pub fn step(&mut self, op: &Value) -> Result<(), Error> {
        let avatar = self.avatar.clone();
        let text = |key: &str| op[key].as_str().unwrap_or_else(|| panic!("op needs `{key}`"));
        self.avatar = match text("op") {
            "create" => avatar.with_name(text("name")),
            "create_bytes_base64" => {
                avatar.with_name(String::from_utf8_lossy(&base64_decode(text("bytes"))).into_owned())
            }
            "setBackground" => avatar.set_background(parse_color(&op["color"])?),
            "setForeground" => avatar.set_foreground(parse_color(&op["color"])?),
            "setDimension" => avatar.set_dimension(
                u32::try_from(op["width"].as_i64().expect("width")).expect("width"),
                op["height"].as_i64().map(|h| u32::try_from(h).expect("height")),
            ),
            "setResponsive" => avatar.set_responsive(op["responsive"].as_bool().expect("responsive")),
            "setFontSize" => avatar.set_font_size(number(&op["size"])),
            "setFontFamily" => avatar.set_font_family(text("family")),
            "setBorder" => avatar.set_border_with_radius(
                u32::try_from(op["size"].as_i64().expect("size")).expect("size"),
                parse_border_color(&op["color"])?,
                u32::try_from(op["radius"].as_i64().unwrap_or(0)).expect("radius"),
            ),
            "setBorderRadius" => avatar
                .set_border_radius(u32::try_from(op["radius"].as_i64().expect("radius")).expect("radius")),
            "setShape" => avatar.set_shape(parse_shape(&op["shape"])?),
            "setChars" => {
                avatar.set_chars(u32::try_from(op["chars"].as_i64().expect("chars")).expect("chars"))
            }
            "setFont" => {
                let path = text("path");
                if path == "$OPENSANS" {
                    avatar.set_font(Font::bundled())
                } else {
                    // PHP keeps the previous font when the path is not a file.
                    match Font::from_path(path, &self.avatar.config().limits) {
                        Ok(font) => avatar.set_font(font),
                        Err(_) => avatar,
                    }
                }
            }
            "setTheme" => match &op["theme"] {
                Value::String(name) => avatar.set_theme(name),
                Value::Array(names) => {
                    avatar.set_theme_names(names.iter().map(|n| n.as_str().expect("theme name").to_owned()))
                }
                other => panic!("setTheme needs a string or array: {other}"),
            },
            "addTheme" => avatar.add_theme(text("name"), theme_from(&op["theme"]))?,
            "applyTheme" => avatar.apply_theme(&theme_from(&op["theme"]))?,
            "snapshot" => {
                self.snapshots.insert(text("label").to_owned(), snapshot(&avatar));
                avatar
            }
            "toSvg" => {
                self.svg = Some(avatar.to_svg());
                avatar
            }
            "check_membership" => avatar,
            other => panic!("unsupported op `{other}` in the Rust runner"),
        };
        Ok(())
    }

    /// Runs every op of a case, failing the test on an unexpected error.
    pub fn run(input: &Value) -> Self {
        let mut runner = Self::new(input);
        for op in input["ops"].as_array().expect("ops") {
            runner.step(op).unwrap_or_else(|e| panic!("op {op} failed: {e}"));
        }
        runner
    }

    /// The SVG of a case (its `toSvg` outcome).
    pub fn svg(input: &Value) -> String {
        let runner = Self::run(input);
        runner.avatar.to_svg()
    }
}

/// A JSON number as `f64` (also accepts the string `"-0.0"`).
pub fn number(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().expect("finite number"),
        Value::String(s) => s.parse().expect("number"),
        other => panic!("not a number: {other}"),
    }
}

/// The avatar state in the shape of PHP's `getAttribute()` snapshot.
pub fn snapshot(avatar: &Avatar) -> Value {
    json!({
        "name": avatar.name(),
        "initials": avatar.initials(),
        "shape": avatar.shape().as_str(),
        "chars": avatar.chars(),
        "width": avatar.width(),
        "height": avatar.height(),
        "responsive": avatar.is_responsive(),
        "fontSize": avatar.font_size(),
        "fontFamily": avatar.font_family(),
        "background": avatar.background().as_str(),
        "foreground": avatar.foreground().as_str(),
        "borderSize": avatar.border().size,
        "borderColor": avatar.border().color.to_string(),
        "borderRadius": avatar.border().radius,
        "ascii": avatar.is_ascii(),
        "uppercase": avatar.is_uppercase(),
        "rtl": avatar.is_rtl(),
        "font_basename": avatar.font().map_or(Value::Null, |font| {
            if font.digest() == Font::bundled().digest() { json!(OPEN_SANS) } else { json!(font.digest()) }
        }),
        "fonts_basenames": [OPEN_SANS],
    })
}

/// Asserts that a Rust snapshot equals PHP's, allowing the documented differences:
/// PHP computes initials lazily (empty until the first render), and PHP alternates between
/// `OpenSans-Bold.ttf` and the proprietary `rockwell.ttf` where this port always uses Open Sans.
pub fn assert_snapshot_matches(rust: &Value, php: &Value, context: &str) {
    let php = php
        .as_object()
        .unwrap_or_else(|| panic!("{context}: PHP snapshot is not an object"));
    for (key, expected) in php {
        match key.as_str() {
            "initials" => {}
            "font_basename" => {
                let actual = rust[key].as_str().expect("font_basename");
                assert_eq!(actual, OPEN_SANS, "{context}: the port renders with Open Sans");
                assert!(
                    matches!(expected.as_str(), Some(OPEN_SANS) | Some(PROPRIETARY_FONT)),
                    "{context}: unexpected PHP font {expected}"
                );
            }
            "fonts_basenames" => {
                let php_fonts: Vec<Value> = expected
                    .as_array()
                    .expect("fonts")
                    .iter()
                    .map(|f| f.as_str().expect("font"))
                    .filter(|f| *f != PROPRIETARY_FONT)
                    .map(|font| json!(font))
                    .collect();
                assert_eq!(
                    rust[key].as_array().expect("fonts"),
                    &php_fonts,
                    "{context}: fonts_basenames"
                );
            }
            _ => assert_json_eq(&rust[key], expected, &format!("{context}: {key}")),
        }
    }
}

fn assert_json_eq(actual: &Value, expected: &Value, what: &str) {
    match (actual.as_f64(), expected.as_f64()) {
        (Some(a), Some(e)) => assert!((a - e).abs() < f64::EPSILON, "{what}: {actual} != {expected}"),
        _ => assert_eq!(actual, expected, "{what}"),
    }
}

pub fn base64_decode(encoded: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("valid base64")
}

/// Runs `DefaultGenerator` for a case of `initials.json` (or a row of a sweep).
pub fn initials(name: &str, input: &Value) -> String {
    let options =
        InitialsOptions::new(u32::try_from(input["length"].as_i64().expect("length")).expect("length"))
            .uppercase(input["uppercase"].as_bool().expect("uppercase"))
            .ascii(input["ascii"].as_bool().expect("ascii"))
            .rtl(input["rtl"].as_bool().expect("rtl"));
    laravel_rust_avatar_core::DefaultGenerator::new().make(name, &options)
}

// ---------------------------------------------------------------------------------------------------------------
// Raster probes, mirroring `inspectImageBytes()` in conformance/php/generate.php
// ---------------------------------------------------------------------------------------------------------------

pub struct ImageMeta {
    pub width: u32,
    pub height: u32,
    pub samples: serde_json::Map<String, Value>,
    pub ink_pixels: usize,
    pub bounds: Option<(i64, i64, i64, i64)>,
}

/// Probes an RGBA image like the PHP generator's `inspectImageBytes()`.
pub trait Inspect {
    /// `border_size` and `shape` tell where the border band ends, so glyph ink is counted in the
    /// middle band, inside the shape, and an anti-aliased edge is never ink.
    fn inspect(&self, border_size: u32, shape: Shape) -> ImageMeta;
}

impl Inspect for image::RgbaImage {
    fn inspect(&self, border_size: u32, shape: Shape) -> ImageMeta {
        let (w, h) = (self.width(), self.height());
        let pixel = |x: u32, y: u32| -> [u8; 4] {
            let p = self.get_pixel(x, y);
            // GD stores fully transparent pixels as white with alpha 0; keep RGB only when opaque.
            if p[3] == 0 {
                [255, 255, 255, 0]
            } else {
                [p[0], p[1], p[2], p[3]]
            }
        };
        let clamp_y = |y: i64| -> u32 { y.clamp(0, i64::from(h) - 1) as u32 };
        let rgba = |c: [u8; 4]| json!([c[0], c[1], c[2], c[3]]);
        let mut samples = serde_json::Map::new();
        samples.insert("corner".into(), rgba(pixel(0, 0)));
        samples.insert("corner_opposite".into(), rgba(pixel(w - 1, h - 1)));
        samples.insert("center".into(), rgba(pixel(w / 2, h / 2)));
        if border_size > 0 {
            samples.insert(
                "border".into(),
                rgba(pixel(w / 2, clamp_y(i64::from(border_size / 2)))),
            );
        }
        samples.insert(
            "fill".into(),
            rgba(pixel(w / 2, clamp_y(i64::from(border_size) + 2))),
        );
        samples.insert(
            "fill_left".into(),
            rgba(pixel(w / 4, clamp_y(i64::from(border_size) + 2))),
        );

        let fill = pixel(w / 2, clamp_y(i64::from(border_size) + 2));
        let far = |a: [u8; 4], b: [u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c]) as i64).sum::<i64>() > 60;
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        // Inside the fill: two pixels clear of the border band and its anti-aliased inner edge.
        let inner = f64::from(w.saturating_sub(border_size).min(h.saturating_sub(border_size))) / 2.0 - 3.0;
        let band = i64::from(border_size) + 1;
        let interior = |x: i64, y: i64| match shape {
            // PHP's circle: diameter `width - border`, centered on the image.
            Shape::Circle => (f64::from(x as u32) + 0.5 - cx).hypot(f64::from(y as u32) + 0.5 - cy) <= inner,
            Shape::Square => {
                x >= band && y >= band && x < i64::from(w) - band - 1 && y < i64::from(h) - band - 1
            }
            _ => unreachable!("Shape has two variants"),
        };
        let (x0, x1) = (
            (f64::from(w) * 0.12).floor() as i64,
            (f64::from(w) * 0.88).ceil() as i64,
        );
        let (y0, y1) = (
            (f64::from(h) * 0.12).floor() as i64,
            (f64::from(h) * 0.88).ceil() as i64,
        );
        let mut ink_pixels = 0;
        let mut bounds: Option<(i64, i64, i64, i64)> = None;
        for y in y0..y1 {
            for x in x0..x1 {
                if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) || !interior(x, y) {
                    continue;
                }
                let p = pixel(x as u32, y as u32);
                if p[3] < 128 || !far(p, fill) {
                    continue;
                }
                ink_pixels += 1;
                bounds = Some(match bounds {
                    None => (x, y, x, y),
                    Some((min_x, min_y, max_x, max_y)) => {
                        (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y))
                    }
                });
            }
        }
        ImageMeta {
            width: w,
            height: h,
            samples,
            ink_pixels,
            bounds,
        }
    }
}

/// The content type PHP's `getimagesizefromstring()` reports for an encoded image.
pub fn mime_of(encoded: &[u8]) -> &'static str {
    image::ImageReader::new(std::io::Cursor::new(encoded))
        .with_guessed_format()
        .expect("guessed format")
        .format()
        .map(|f| f.to_mime_type())
        .unwrap_or("application/octet-stream")
}

/// Allowed channel difference for a solid probe: GD draws without anti-aliasing, so a lossless
/// image matches exactly (small slack for the renderer).
pub const RASTER_TOLERANCE: i32 = 4;
/// GD encodes JPEG (2x2 chroma subsampling) and WebP lossily, so a probe two pixels from a color
/// edge drifts.
pub const LOSSY_TOLERANCE: i32 = 16;

/// Asserts a solid-colour probe is opaque and within `tolerance` of every PHP channel.
pub fn assert_probe(context: &str, rust: &Value, php: &Value, tolerance: i32) {
    let rust = rust.as_array().expect("rgba");
    let php = php.as_array().expect("rgba");
    assert_eq!(
        rust[3].as_i64().expect("alpha"),
        255,
        "{context}: the probe must be opaque (PHP {php:?})"
    );
    for c in 0..3 {
        let a = rust[c].as_i64().expect("channel");
        let e = php[c].as_i64().expect("channel");
        assert!(
            (a - e).abs() <= i64::from(tolerance),
            "{context}: channel {c} is {a}, PHP has {e}"
        );
    }
}

/// Asserts a probe is fully transparent in both renderers.
pub fn assert_transparent(context: &str, rust: &Value, php: &Value) {
    assert_eq!(
        rust[3].as_i64().expect("alpha"),
        0,
        "{context}: expected transparency (PHP {php:?})"
    );
    assert_eq!(
        php[3].as_i64().expect("alpha"),
        0,
        "{context}: PHP is not transparent ({php:?})"
    );
}

/// Glyph bounds: the center may shift and the box may grow or shrink by at most `tolerance` pixels
/// on every side (GD/FreeType and `ab_glyph` rasterize the same glyphs differently).
pub fn assert_bounds(context: &str, rust: (i64, i64, i64, i64), php: (i64, i64, i64, i64), tolerance: i64) {
    assert!(
        (rust.0 - php.0).abs() <= tolerance
            && (rust.1 - php.1).abs() <= tolerance
            && (rust.2 - php.2).abs() <= tolerance
            && (rust.3 - php.3).abs() <= tolerance,
        "{context}: glyph bounds {rust:?} vs PHP {php:?} (tolerance {tolerance}px)"
    );
}
