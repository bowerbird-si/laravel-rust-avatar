#![no_main]

use laravel_rust_avatar_core::{BorderColor, Color, Shape};
use libfuzzer_sys::fuzz_target;

// The parsers behind the styling values a template or a handler can be given.
fuzz_target!(|data: &[u8]| {
    let Ok(input) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(color) = Color::parse(input) {
        safe_spelling(color.as_str());
    }
    if let Ok(parsed) = input.parse::<BorderColor>()
        && let BorderColor::Color(color) = parsed
    {
        safe_spelling(color.as_str());
    }
    if let Ok(shape) = input.parse::<Shape>() {
        assert!(matches!(shape.as_str(), "circle" | "square"));
    }
});

/// A color the parser accepted is spelled in a form that can't carry markup or a CSS function.
fn safe_spelling(spelling: &str) {
    assert!(spelling.len() <= 64, "{spelling:?}");
    assert!(
        !spelling.bytes().any(|byte| byte < 0x20 || byte == 0x7f),
        "{spelling:?}"
    );
    assert!(
        !spelling.contains(['"', '\'', '<', '>', ';', '&', '\\']),
        "{spelling:?}"
    );
    let lower = spelling.to_ascii_lowercase();
    if lower.contains(['(', ')']) {
        assert!(
            lower.starts_with("rgb(") || lower.starts_with("rgba("),
            "{spelling:?}"
        );
        assert!(lower.ends_with(')'), "{spelling:?}");
        assert_eq!(lower.matches('(').count(), 1, "{spelling:?}");
        assert_eq!(lower.matches(')').count(), 1, "{spelling:?}");
    }
    // The spelling is a valid color again, so re-parsing what goes into the SVG agrees.
    assert!(Color::parse(spelling).is_ok(), "{spelling:?}");
}
