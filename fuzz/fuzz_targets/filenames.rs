#![no_main]

use laravel_rust_avatar_core::{sanitize_filename, sanitize_storage_name};
use libfuzzer_sys::fuzz_target;

// The two filename sanitizers on any name.
fuzz_target!(|data: &[u8]| {
    let Ok(name) = std::str::from_utf8(data) else {
        return;
    };
    for sanitized in [sanitize_filename(name), sanitize_storage_name(name)] {
        // A name can't choose a directory, name a traversal segment, or put a control character
        // in a file name.
        assert!(!sanitized.contains(['/', '\\']), "{sanitized:?}");
        assert!(sanitized != "." && sanitized != "..", "{sanitized:?}");
        assert!(sanitized.len() <= 400, "{sanitized:?}");
        assert!(!sanitized.is_empty(), "{sanitized:?}");
        assert!(!sanitized.chars().any(char::is_control), "{sanitized:?}");
    }
});
