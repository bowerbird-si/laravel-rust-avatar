//! Rust port of laravolt/avatar: initials-based avatar generator (SVG, PNG, JPEG, WebP, base64, Gravatar, themes, and HD storage export).
//!
//! Upstream: <https://github.com/laravolt/avatar>
//!
//! ```
//! assert_eq!(laravel_rust_avatar::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_avatar::version().is_empty());
/// ```
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
