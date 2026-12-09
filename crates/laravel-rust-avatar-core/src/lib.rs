//! Framework-free core for the Rust port of [`laravolt/avatar`](https://github.com/laravolt/avatar)
//! (`8.0.2`, MIT): initials, themes, colors, shapes, byte-identical SVG, pure-Rust PNG/JPEG/WebP
//! raster rendering, base64 data URIs, and Gravatar URLs. Community package, not affiliated with
//! Laravel.
//!
//! # Quick start
//!
//! ```
//! use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Shape};
//!
//! # fn main() -> Result<(), laravel_rust_avatar_core::Error> {
//! let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults())?;
//! let avatar = avatars
//!     .create("Joko Widodo")
//!     .set_shape(Shape::Square)
//!     .set_dimension(64, None);
//!
//! assert_eq!(avatar.initials(), "JW");
//! let svg = avatar.to_svg();
//! assert!(svg.starts_with("<svg "));
//! let gravatar = avatar.to_gravatar_with([("d", "identicon")])?;
//! assert!(gravatar.starts_with("https://www.gravatar.com/avatar/"));
//! # Ok(())
//! # }
//! ```

mod avatar;
mod color;
mod config;
mod error;
mod factory;
mod font;
mod gravatar;
mod hd;
mod initials;
mod raster;
mod svg;

pub use crate::avatar::Avatar;
pub use crate::color::Color;
pub use crate::config::{
    AvatarConfig, Border, BorderColor, CacheConfig, RenderLimits, Shape, Theme, ThemeSelection, Themes,
};
pub use crate::error::{Error, Limit};
pub use crate::factory::AvatarFactory;
pub use crate::font::{Font, FontSource};
pub use crate::hd::{
    ExportOptions, ExportStats, HdConfig, QualityConfig, ResponsiveImage, ResponsiveSize, ResponsiveSizes,
    SpriteSheet, StorageConfig, Variation, WatermarkOptions, WatermarkPosition, calculate_watermark_position,
    is_size_name, sanitize_filename, sanitize_storage_name,
};
pub use crate::initials::{DefaultGenerator, InitialsGenerator, InitialsOptions, Uppercase};
pub use crate::raster::{EncodedImage, ImageFormat, RenderedImage};
