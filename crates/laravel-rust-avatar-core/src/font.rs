//! Loaded TrueType/OpenType font handle and bundled Open Sans Bold asset.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ab_glyph::FontArc;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::config::RenderLimits;
use crate::error::{Error, Limit};

#[cfg(feature = "bundled-fonts")]
static OPEN_SANS_BOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/OpenSans-Bold.ttf");

/// A validated, loaded TrueType/OpenType font ready for raster rendering.
///
/// Cheap to clone (`Arc`-backed). Equality compares the SHA-256 digest of the font bytes.
#[derive(Clone)]
pub struct Font {
    inner: FontArc,
    digest: Arc<str>,
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Font").field("digest", &self.digest).finish()
    }
}

impl PartialEq for Font {
    fn eq(&self, other: &Self) -> bool {
        self.digest == other.digest
    }
}

impl Eq for Font {}

impl Font {
    /// Returns the bundled Open Sans Bold font (Apache-2.0).
    ///
    /// Upstream `laravolt/avatar` also ships `rockwell.ttf`, which is proprietary (Adobe/Monotype)
    /// and is never bundled here.
    #[cfg(feature = "bundled-fonts")]
    #[must_use]
    pub fn bundled() -> Self {
        static BUNDLED: std::sync::LazyLock<Font> = std::sync::LazyLock::new(|| {
            let inner = FontArc::try_from_slice(OPEN_SANS_BOLD_BYTES)
                .unwrap_or_else(|e| unreachable!("bundled OpenSans-Bold.ttf must be valid: {e}"));
            let digest = sha256_hex(OPEN_SANS_BOLD_BYTES);
            Font {
                inner,
                digest: Arc::from(digest),
            }
        });
        BUNDLED.clone()
    }

    /// Loads and validates a font from raw TrueType/OpenType bytes, enforcing `limits.max_font_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] if `bytes` exceeds [`RenderLimits::max_font_bytes`], or
    /// [`Error::Font`] if the bytes are not a valid TrueType/OpenType font.
    pub fn from_bytes(bytes: impl Into<Vec<u8>>, limits: &RenderLimits) -> Result<Self, Error> {
        let vec = bytes.into();
        if vec.len() > limits.max_font_bytes {
            return Err(Error::LimitExceeded {
                limit: Limit::FontBytes,
                actual: vec.len() as u64,
                max: limits.max_font_bytes as u64,
            });
        }
        let digest = sha256_hex(&vec);
        if vec.starts_with(b"ttcf") && !Self::collection_offsets_fit(&vec) {
            return Err(Error::Font("malformed font".to_owned()));
        }
        // The font parser asserts on some malformed tables in debug builds, where an optimized
        // build answers with an error. Both give the same answer here while panics unwind; a
        // build with `panic = "abort"` stops at the assertion as at any panic.
        let parsed = std::panic::catch_unwind(|| FontArc::try_from_vec(vec));
        let inner = match parsed {
            Ok(Ok(inner)) => inner,
            Ok(Err(error)) => return Err(Error::Font(error.to_string())),
            Err(_) => return Err(Error::Font("malformed font".to_owned())),
        };
        Ok(Self {
            inner,
            digest: Arc::from(digest),
        })
    }

    /// A TrueType collection lists its faces' offsets right after its 12-byte header, so the list
    /// must be inside the file.
    fn collection_offsets_fit(bytes: &[u8]) -> bool {
        let Some([a, b, c, d]) = bytes.get(8..12) else {
            return false;
        };
        let count = u32::from_be_bytes([*a, *b, *c, *d]);
        12 + u64::from(count) * 4 <= bytes.len() as u64
    }

    /// Reads and validates a font file from disk, checking file size before reading.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Io`] if the file cannot be accessed, [`Error::LimitExceeded`] if its size
    /// exceeds [`RenderLimits::max_font_bytes`], or [`Error::Font`] if parsing fails.
    pub fn from_path(path: impl AsRef<Path>, limits: &RenderLimits) -> Result<Self, Error> {
        let path = path.as_ref();
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(Error::Font(format!("not a regular file: {}", path.display())));
        }
        if meta.len() > limits.max_font_bytes as u64 {
            return Err(Error::LimitExceeded {
                limit: Limit::FontBytes,
                actual: meta.len(),
                max: limits.max_font_bytes as u64,
            });
        }
        let bytes = std::fs::read(path)?;
        Self::from_bytes(bytes, limits)
    }

    /// Returns the lowercase SHA-256 hex digest of this font's bytes (used in cache keys).
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub(crate) fn font_arc(&self) -> &FontArc {
        &self.inner
    }
}

/// A font configured in [`AvatarConfig::fonts`](crate::AvatarConfig::fonts) or a [`Theme`](crate::Theme).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontSource {
    /// The bundled Open Sans Bold font (requires the `bundled-fonts` feature).
    Bundled,
    /// A TrueType/OpenType font file path on disk (trusted application configuration).
    Path(PathBuf),
    /// An already loaded [`Font`] instance.
    Font(Font),
}

impl FontSource {
    pub(crate) fn resolve(&self, limits: &RenderLimits) -> Result<Option<Font>, Error> {
        match self {
            Self::Bundled => {
                #[cfg(feature = "bundled-fonts")]
                {
                    Ok(Some(Font::bundled()))
                }
                #[cfg(not(feature = "bundled-fonts"))]
                {
                    let _ = limits;
                    Ok(None)
                }
            }
            Self::Path(path) => Font::from_path(path, limits).map(Some),
            Self::Font(font) => Ok(Some(font.clone())),
        }
    }
}

impl Serialize for FontSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Bundled => serializer.serialize_str("bundled"),
            Self::Path(path) => serializer.serialize_str(&path.to_string_lossy()),
            Self::Font(font) => serializer.serialize_str(&format!("font:sha256:{}", font.digest())),
        }
    }
}

impl<'de> Deserialize<'de> for FontSource {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if s.eq_ignore_ascii_case("bundled") {
            Ok(Self::Bundled)
        } else {
            Ok(Self::Path(PathBuf::from(s)))
        }
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    const CHARS: &[u8; 16] = b"0123456789abcdef";
    for b in digest {
        hex.push(CHARS[(b >> 4) as usize] as char);
        hex.push(CHARS[(b & 0x0f) as usize] as char);
    }
    hex
}
