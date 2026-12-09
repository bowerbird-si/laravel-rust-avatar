//! Typed errors for `laravel-rust-avatar-core`.

use std::fmt;

/// A configured resource limit that was exceeded.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Limit {
    /// Width or height exceeded [`RenderLimits::max_dimension`](crate::RenderLimits::max_dimension) (or was zero).
    Dimension,
    /// Total pixel count (`width * height`) exceeded [`RenderLimits::max_pixels`](crate::RenderLimits::max_pixels).
    Pixels,
    /// Input name length exceeded [`RenderLimits::max_name_bytes`](crate::RenderLimits::max_name_bytes).
    NameBytes,
    /// Font byte length exceeded [`RenderLimits::max_font_bytes`](crate::RenderLimits::max_font_bytes).
    FontBytes,
    /// Sprite sheet variation count exceeded [`RenderLimits::max_sprite_variations`](crate::RenderLimits::max_sprite_variations).
    SpriteVariations,
    /// Batch size exceeded [`RenderLimits::max_batch_size`](crate::RenderLimits::max_batch_size).
    BatchSize,
    /// Font size exceeded [`RenderLimits::max_font_size`](crate::RenderLimits::max_font_size).
    FontSize,
    /// The number of initials exceeded [`RenderLimits::max_chars`](crate::RenderLimits::max_chars).
    Chars,
    /// The number of Gravatar parameters exceeded
    /// [`RenderLimits::max_gravatar_params`](crate::RenderLimits::max_gravatar_params).
    GravatarParams,
    /// The bytes of the Gravatar keys and values exceeded
    /// [`RenderLimits::max_gravatar_bytes`](crate::RenderLimits::max_gravatar_bytes).
    GravatarBytes,
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dimension => f.write_str("dimension"),
            Self::Pixels => f.write_str("pixels"),
            Self::NameBytes => f.write_str("name bytes"),
            Self::FontBytes => f.write_str("font bytes"),
            Self::SpriteVariations => f.write_str("sprite variations"),
            Self::BatchSize => f.write_str("batch size"),
            Self::FontSize => f.write_str("font size"),
            Self::Chars => f.write_str("chars"),
            Self::GravatarParams => f.write_str("gravatar parameters"),
            Self::GravatarBytes => f.write_str("gravatar bytes"),
        }
    }
}

/// Errors produced by avatar configuration, parsing, rendering, or export.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A color string failed validation (unrecognized format or unsafe characters).
    #[error("invalid color `{0}`")]
    InvalidColor(String),

    /// A shape string was neither `circle` nor `square`.
    #[error("invalid shape `{0}`: expected circle or square")]
    InvalidShape(String),

    /// An image format or file extension is not supported (`png`, `jpg`, `jpeg`, `webp`).
    #[error("unsupported image format `{0}`")]
    UnsupportedFormat(String),

    /// A named responsive size was not found in [`HdConfig::responsive_sizes`](crate::HdConfig::responsive_sizes).
    #[error("there is no responsive size `{0}`")]
    UnknownResponsiveSize(String),

    /// Configuration validation failed.
    #[error("invalid avatar config: {0}")]
    Config(String),

    /// Raster rendering was requested with no font available (for example, `bundled-fonts` disabled and no font provided).
    #[error("no font is available for raster rendering")]
    NoFont,

    /// A TrueType/OpenType font could not be loaded or parsed.
    #[error("the font couldn't be loaded: {0}")]
    Font(String),

    /// A safety resource limit was exceeded.
    #[non_exhaustive]
    #[error("{limit} limit exceeded: {actual} > {max}")]
    LimitExceeded {
        /// Which limit was exceeded.
        limit: Limit,
        /// The requested or observed value.
        actual: u64,
        /// The configured maximum.
        max: u64,
    },

    /// Encoding a raster image failed.
    #[error("the image couldn't be encoded: {0}")]
    Encode(String),

    /// An I/O error occurred while reading a font or writing an image.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub(crate) fn truncate_for_error(input: &str) -> String {
    const MAX_CHARS: usize = 64;
    let mut chars = input.chars();
    let prefix: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}
