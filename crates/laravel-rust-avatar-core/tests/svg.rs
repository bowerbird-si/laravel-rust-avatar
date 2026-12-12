//! `avatar.svg.*`: PHP `Avatar::toSvg()`, byte for byte.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid fixtures or setup"
)]

mod common;

use common::*;
use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Error, Limit, Shape};
fn assert_svg_matches(id: &str) {
    let case = case("svg", id);
    let expected = ok_value(&case["expected"]);
    let expected = expected.as_str().expect("PHP SVG");
    let actual = Runner::svg(&case["input"]);
    assert_eq!(actual, expected, "{id}");
}

#[test]
fn circle_matches_php_bytes() {
    for id in [
        "svg-circle-standard",
        "svg-circle-zero-border",
        "svg-circle-odd-non-square",
        "svg-border-color-foreground",
        "svg-border-color-background",
        "svg-empty-initials",
        "svg-zero-initials",
    ] {
        assert_svg_matches(id);
    }
}

#[test]
fn square_matches_php_bytes() {
    for id in [
        "svg-square-with-radius",
        "svg-square-zero-border-zero-radius",
        "svg-square-odd-non-square",
    ] {
        assert_svg_matches(id);
    }
    // The square geometry follows `width` for both axes, as in PHP.
    let svg = Runner::svg(&case("svg", "svg-square-odd-non-square")["input"]);
    assert!(svg.contains(r##"<rect x="1.5" y="1.5" width="98" height="98" stroke="#abcdef" stroke-width="3" rx="4" fill="#123456" />"##));
}

#[test]
fn responsive_matches_php_bytes() {
    for id in ["svg-responsive-square", "svg-responsive-circle"] {
        assert_svg_matches(id);
    }
    let svg = Runner::svg(&case("svg", "svg-responsive-circle")["input"]);
    assert!(svg.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80">"#));
}

#[test]
fn svg_dimensions_and_render_limits() {
    for id in [
        "svg-dimension-zero-width",
        "svg-dimension-oversized-width",
        "svg-dimension-zero-height",
    ] {
        let case = case("svg", id);
        let avatar = Runner::run(&case["input"]).avatar;
        assert_eq!(
            avatar.to_svg(),
            ok_value(&case["expected"]).as_str().expect("PHP SVG"),
            "{id}"
        );

        let limits = avatar.check_limits();
        match id {
            "svg-dimension-zero-width" => assert!(matches!(limits, Err(Error::Config(_)))),
            "svg-dimension-oversized-width" => assert!(matches!(
                limits,
                Err(Error::LimitExceeded {
                    limit: Limit::Dimension,
                    ..
                })
            )),
            _ => assert!(limits.is_ok()),
        }
    }
}

#[test]
fn negative_svg_dimensions_are_not_representable() {
    for (id, side) in [
        ("svg-dimension-negative-width", "width"),
        ("svg-dimension-negative-height", "height"),
    ] {
        let case = case("svg", id);
        let dimension = case["input"]["ops"][1][side].as_i64().expect("dimension");
        let php_svg = ok_value(&case["expected"]).as_str().expect("PHP SVG");
        assert!(php_svg.contains(&format!(r#"{side}="{dimension}""#)), "{id}");
        assert!(u32::try_from(dimension).is_err(), "{id}");
    }
}

#[test]
fn font_family_matches_php_bytes() {
    for id in [
        "svg-font-family-lato",
        "svg-font-family-empty-omitted",
        "svg-font-family-zero-omitted",
    ] {
        assert_svg_matches(id);
    }
}

#[test]
fn escaping_matches_php_bytes() {
    for id in [
        "svg-escaping-ampersand",
        "svg-escaping-xml-chars-and-apos",
        "svg-escaping-double-entity",
    ] {
        assert_svg_matches(id);
    }
}

#[test]
fn float_formatting_matches_php() {
    let case = case("svg", "svg-float-precision-small-large-negzero");
    let expected = ok_value(&case["expected"]).as_array().expect("float sweep");
    assert!(expected.len() >= 11, "the sweep covers every value");
    let mut avatar = AvatarFactory::new(AvatarConfig::standalone_defaults())
        .expect("config")
        .create("Float Test")
        .set_background(colors(["#111111"]).remove(0))
        .set_foreground(colors(["#ffffff"]).remove(0));
    for entry in expected {
        avatar = avatar.set_font_size(number(&entry["font_size"]));
        assert_eq!(
            avatar.to_svg(),
            entry["svg"].as_str().expect("svg"),
            "font_size {:?}",
            entry["font_size"]
        );
    }
    // PHP formats floats with precision = 14: fixed notation down to 1e-4, scientific notation
    // with a fractional digit beyond that, and "-0" for negative zero.
    let cases = [
        (48.0, "48"),
        (24.5, "24.5"),
        (1e-4, "0.0001"),
        (1e-5, "1.0E-5"),
        (1e13, "10000000000000"),
        (1e14, "1.0E+14"),
        (1.5e20, "1.5E+20"),
        (-0.0, "-0"),
        (12.345678901234567, "12.345678901235"),
    ];
    for (value, rendered) in cases {
        let svg = avatar.clone().set_font_size(value).to_svg();
        assert!(
            svg.contains(&format!(r#"<text font-size="{rendered}""#)),
            "{value} -> {rendered}"
        );
    }
}

#[test]
fn control_characters_are_stripped() {
    // PHP keeps C0 control characters, which makes the SVG invalid XML; the port removes them.
    let case = case("svg", "svg-escaping-control-char");
    let php = ok_value(&case["expected"]).as_str().expect("PHP SVG");
    assert!(php.contains(">\u{1}A</text>"), "PHP keeps the control character");
    let svg = Runner::svg(&case["input"]);
    assert_eq!(svg, php.replace('\u{1}', ""));
}

#[test]
fn only_characters_xml_10_forbids_are_stripped() {
    // XML 1.0 allows no C0 control but tab, line feed and carriage return, and nothing from
    // U+FFFE to U+FFFF. Everything else stays, emoji included.
    let avatars = AvatarFactory::new(AvatarConfig::standalone_defaults()).expect("config");
    let svg = avatars
        .create("A\u{FFFE}B\u{FFFF}")
        .set_font_family("Ser\u{FFFE}if\u{FFFF}")
        .to_svg();
    assert!(svg.contains(">A</text>"), "{svg}");
    assert!(svg.contains(r#"font-family="Serif""#), "{svg}");
    assert!(!svg.contains(['\u{FFFE}', '\u{FFFF}']), "{svg}");
    let svg = avatars
        .create("🦊🐻🦁")
        .set_font_family("Noto\u{1F600} Sans")
        .to_svg();
    assert!(svg.contains(">🦊🐻</text>"), "{svg}");
    assert!(svg.contains(r#"font-family="Noto😀 Sans""#), "{svg}");
}

#[test]
fn invalid_colors_are_rejected() {
    // PHP escapes whatever string it is given; the port validates colors, so a quote or markup in
    // a color is an error instead of an attribute that merely looks escaped.
    let quotes = case("svg", "svg-escaping-quotes-in-attributes");
    let mut runner = Runner::new(&quotes["input"]);
    let mut rejected = None;
    for op in quotes["input"]["ops"].as_array().expect("ops") {
        match runner.step(op) {
            Ok(()) => {}
            Err(error) => rejected = Some((op["op"].as_str().expect("op name").to_owned(), error)),
        }
    }
    let (op, error) = rejected.expect("a quoted color is rejected");
    assert_eq!(op, "setBackground", "only the color is rejected");
    assert!(matches!(error, Error::InvalidColor(_)), "{error}");
    for bad in [
        "#000\" data-x=\"1",
        "url(https://evil.test/x)",
        "red;}</style>",
        "<script>",
        "' onx='",
    ] {
        assert!(laravel_rust_avatar_core::Color::parse(bad).is_err(), "{bad}");
    }
    // Escaping itself still matches PHP for text and font names.
    let svg = Runner::svg(&case("svg", "svg-escaping-xml-chars-and-apos")["input"]);
    assert!(svg.contains(r#"font-family="O&apos;Reilly &amp; &lt;Co&gt;""#));
}

#[test]
fn unknown_shapes_are_rejected() {
    // PHP emits an SVG without any geometry for an unknown shape (and for "Circle", which only
    // the raster path accepts); the port has a closed set of shapes instead.
    let triangle = case("svg", "svg-unknown-shape-triangle");
    let php = ok_value(&triangle["expected"]).as_str().expect("PHP SVG");
    assert!(
        !php.contains("<circle") && !php.contains("<rect"),
        "PHP draws no geometry"
    );
    let mut runner = Runner::new(&triangle["input"]);
    let ops = triangle["input"]["ops"].as_array().expect("ops");
    runner.step(&ops[0]).expect("create");
    let error = runner.step(&ops[1]).expect_err("setShape(triangle)");
    assert!(matches!(error, Error::InvalidShape(_)), "{error}");

    let cased = case("svg", "svg-cased-shape-circle");
    assert!(
        !ok_value(&cased["expected"])
            .as_str()
            .expect("PHP SVG")
            .contains("<circle")
    );
    let mut runner = Runner::new(&cased["input"]);
    for op in cased["input"]["ops"].as_array().expect("ops") {
        runner.step(op).expect("Circle is accepted");
    }
    assert!(
        runner.avatar.to_svg().contains("<circle"),
        "the SVG gets the circle the raster path would draw"
    );
    assert_eq!(runner.avatar.shape(), Shape::Circle);
}

#[test]
fn invalid_utf8_input_is_not_representable() {
    // PHP replaces malformed UTF-8 with U+FFFD when escaping; a Rust `str` is always valid UTF-8,
    // so the two fixture cases are recorded differences rather than comparable output.
    let sequences = case("svg", "svg-escaping-malformed-utf8-sequences");
    let sweep = ok_value(&sequences["expected"]);
    let expected_counts = [
        ("e282", 1),
        ("eda080", 1),
        ("f4908080", 1),
        ("e282ff", 1),
        ("c080", 2),
        ("8080", 2),
    ];
    for (hex, count) in expected_counts {
        assert_eq!(sweep[hex]["fffd_count"].as_u64().expect("count"), count, "{hex}");
    }
    let malformed = case("svg", "svg-escaping-malformed-utf8");
    let php = ok_value(&malformed["expected"]).as_str().expect("PHP SVG");
    assert!(
        php.contains("dominant-baseline=\"central\">??A</text>"),
        "PHP's mb_substr turns the two invalid bytes into question marks: {php}"
    );
}

#[test]
fn svg_is_safe_to_inline() {
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults()).expect("config");
    let svg = avatars
        .create("<svg onload=alert(1)>&\"'")
        .set_font_family("x\" onload=\"alert(1)")
        .to_svg();
    assert_eq!(
        svg.matches("<svg").count(),
        1,
        "no second root element can be injected"
    );
    assert!(
        !svg.contains("onload=\"alert(1)\""),
        "the attribute value is escaped: {svg}"
    );
    // Two words give the initials `<o`, escaped like PHP does.
    assert!(
        svg.contains(r#"font-family="x&quot; onload=&quot;alert(1)""#),
        "{svg}"
    );
    assert!(
        svg.contains("dominant-baseline=\"central\">&lt;o</text>"),
        "{svg}"
    );
    let svg = avatars.create("&<>\"'").set_chars(5).to_svg();
    assert!(
        svg.contains("dominant-baseline=\"central\">&amp;&lt;&gt;&quot;&apos;</text>"),
        "{svg}"
    );
}
