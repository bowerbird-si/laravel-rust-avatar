//! Font loading: a malformed font is an error in every build.

use laravel_rust_avatar_core::{Error, Font, RenderLimits};

/// A font collection header that names two billion fonts, found by `cargo fuzz run font`. The
/// parser asserts on it in debug builds, where an optimized build answers with an error.
const HUGE_COLLECTION: &[u8] = b"ttcf\0\x01\0\x7c\x7c\x7c\x7c\x7c\x7c\x7c\x7c\x7c\x7c\x7c\x7c\0";

#[test]
fn a_malformed_font_is_an_error_in_every_build() {
    for bytes in [&b""[..], b"not a font", HUGE_COLLECTION] {
        let error = Font::from_bytes(bytes, &RenderLimits::default()).err().unwrap();
        assert!(matches!(error, Error::Font(_)), "{bytes:?}: {error}");
    }
}
