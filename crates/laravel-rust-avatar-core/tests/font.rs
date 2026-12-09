//! Font loading: a malformed font is an error in every build.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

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

#[test]
fn an_oversized_collection_is_refused_before_the_parser_sees_it() {
    // The parser asserts on this header in debug builds. A panic hook counts the panics, so
    // removing the check that comes first shows up here as one.
    let panicked = Arc::new(AtomicBool::new(false));
    let counter = Arc::clone(&panicked);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |_| {
        counter.store(true, Ordering::SeqCst);
    }));
    let error = Font::from_bytes(HUGE_COLLECTION, &RenderLimits::default())
        .err()
        .unwrap();
    std::panic::set_hook(previous);
    assert!(matches!(error, Error::Font(_)), "{error}");
    assert!(!panicked.load(Ordering::SeqCst), "the font parser panicked");
}
