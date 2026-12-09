#![no_main]

use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Color, Shape};
use libfuzzer_sys::fuzz_target;

const COLORS: [&str; 6] = [
    "#111111",
    "white",
    "rgb(1, 2, 3)",
    "rgba(4, 5, 6, 0.5)",
    "f44336",
    "ReD",
];
const TAGS: [&str; 6] = ["svg ", "/svg>", "circle ", "rect ", "text ", "/text>"];

// `to_svg` for any name, used as the initials and as the `font-family`, with every setter.
fuzz_target!(|data: &[u8]| {
    let Some(([width, height, style, family], name)) = data.split_first_chunk::<4>() else {
        return;
    };
    let Ok(name) = std::str::from_utf8(name) else {
        return;
    };
    let Ok(factory) = AvatarFactory::new(AvatarConfig::laravel_defaults()) else {
        return;
    };
    let mut avatar = factory
        .create(name)
        .set_dimension(u32::from(*width) * 9 + 1, u32::from(*height) * 7 + 1)
        .set_shape(if style & 1 == 0 {
            Shape::Circle
        } else {
            Shape::Square
        })
        .set_background(color(style >> 1))
        .set_foreground(color(style >> 3))
        .set_border(u32::from(style & 0x0f), color(style >> 5))
        .set_border_radius(u32::from(*family) & 0x1f)
        .set_chars(u32::from(*height) % 5)
        .set_font_size(f64::from(style >> 3) + 8.0)
        .set_responsive(style & 0x80 != 0);
    if family & 1 != 0 {
        avatar = avatar.set_font_family(name);
    }
    if avatar.check_limits().is_err() {
        return;
    }

    let svg = avatar.to_svg();
    assert!(svg.starts_with("<svg "), "{svg}");
    // The only markup is the avatar's own: every `<` opens one of its tags.
    for (at, _) in svg.match_indices('<') {
        let after = &svg[at + 1..];
        assert!(
            TAGS.iter().any(|tag| after.starts_with(tag)),
            "stray `<` at {at} in {svg}"
        );
    }
    // XML 1.0 allows none of the C0 controls but tab, line feed and carriage return, and no
    // U+FFFE or U+FFFF.
    assert!(
        !svg.chars().any(|c| {
            (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') || matches!(c, '\u{FFFE}' | '\u{FFFF}')
        }),
        "{svg}"
    );
});

fn color(index: u8) -> Color {
    COLORS[usize::from(index) % COLORS.len()]
        .parse()
        .unwrap_or_else(|error| unreachable!("the built-in colors are valid: {error}"))
}
