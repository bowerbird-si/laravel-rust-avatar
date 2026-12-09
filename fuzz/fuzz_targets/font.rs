#![no_main]

use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Font, RenderLimits};
use libfuzzer_sys::fuzz_target;

// `Font::from_bytes` on any bytes, then rendering with the font: glyph tables are read when the
// initials are drawn, not when the font parses. Font paths come from the application's
// configuration, so this guards the parser's boundary rather than an untrusted input.
fuzz_target!(|data: &[u8]| {
    let Ok(font) = Font::from_bytes(data, &RenderLimits::default()) else {
        return;
    };
    let Ok(factory) = AvatarFactory::new(AvatarConfig::standalone_defaults()) else {
        return;
    };
    for name in ["A", "AB", "Andi Budiman", "Élodie 东京 🦊"] {
        let _ = factory
            .create(name)
            .set_font(font.clone())
            .set_dimension(64, 64)
            .render();
    }
});
