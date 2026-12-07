//! The adapter's error and its HTTP status.

use laravel::errors::Status;
use laravel_rust_avatar_core::{Error as CoreError, Limit};

/// A failure while rendering, caching or storing an avatar.
///
/// Input errors (an invalid color, shape or format, a setting, a limit, an unknown responsive
/// size) answer with `422`; a busy render pool answers with `503`; everything else is a `500`
/// failure. Handlers return it with `?`.
#[derive(Debug, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// A color string is not a color PHP's color parser would accept either.
    #[error("invalid color `{0}`")]
    #[status(422)]
    InvalidColor(String),

    /// A shape that is neither `circle` nor `square`.
    #[error("invalid shape `{0}`: expected circle or square")]
    #[status(422)]
    InvalidShape(String),

    /// An image format other than `png`, `jpg`, `jpeg` or `webp`.
    #[error("unsupported image format `{0}`")]
    #[status(422)]
    UnsupportedFormat(String),

    /// A setting or an override is invalid.
    #[error("invalid avatar settings: {0}")]
    #[status(422)]
    Config(String),

    /// A [`RenderLimits`] bound was exceeded.
    ///
    /// [`RenderLimits`]: laravel_rust_avatar_core::RenderLimits
    #[error("{limit} limit exceeded: {actual} > {max}")]
    #[status(422)]
    LimitExceeded {
        /// The limit that was exceeded.
        limit: Limit,
        /// The requested or observed value.
        actual: u64,
        /// The configured maximum.
        max: u64,
    },

    /// No responsive size has that name.
    #[error("there is no responsive size `{0}`")]
    #[status(422)]
    UnknownResponsiveSize(String),

    /// Raster rendering was asked for without a font.
    #[error("no font is available for raster rendering")]
    NoFont,

    /// A font file could not be read or parsed.
    #[error("the font couldn't be loaded: {0}")]
    Font(String),

    /// An image could not be encoded.
    #[error("the image couldn't be encoded: {0}")]
    Encode(String),

    /// A file could not be read or written.
    #[error("the avatar file couldn't be read or written: {0}")]
    Io(String),

    /// The blocking task that renders an avatar panicked or was cancelled.
    #[error("the avatar render did not finish: {0}")]
    Render(String),

    /// Every render permit is taken.
    #[error("too many avatars are being rendered; try again shortly")]
    #[status(503)]
    Busy,

    /// The cache store could not be read or written.
    #[error("the avatar cache store failed: {0}")]
    Cache(String),

    /// The storage disk could not be read, written or listed.
    #[error("avatar storage failed: {0}")]
    Storage(String),
}

impl From<CoreError> for Error {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::InvalidColor(value) => Self::InvalidColor(value),
            CoreError::InvalidShape(value) => Self::InvalidShape(value),
            CoreError::UnsupportedFormat(value) => Self::UnsupportedFormat(value),
            CoreError::Config(message) => Self::Config(message),
            CoreError::UnknownResponsiveSize(name) => Self::UnknownResponsiveSize(name),
            CoreError::NoFont => Self::NoFont,
            CoreError::Font(message) => Self::Font(message),
            CoreError::LimitExceeded {
                limit, actual, max, ..
            } => Self::LimitExceeded { limit, actual, max },
            CoreError::Encode(message) => Self::Encode(message),
            CoreError::Io(error) => Self::Io(error.to_string()),
            other => Self::Render(other.to_string()),
        }
    }
}

impl Error {
    /// The message for a cache store failure.
    pub(crate) fn cache(error: impl std::fmt::Display) -> Self {
        Self::Cache(error.to_string())
    }

    /// The message for a storage failure.
    #[cfg(feature = "hd")]
    pub(crate) fn storage(error: impl std::fmt::Display) -> Self {
        Self::Storage(error.to_string())
    }
}
