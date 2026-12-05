//! Pure HD avatar configuration, responsive sizes, export options, watermarks, sprite sheets, and filename sanitization.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::color::Color;
use crate::config::{Border, BorderColor, Shape, Theme, Themes};
use crate::error::Error;
use crate::raster::{EncodedImage, ImageFormat};

/// Per-format export quality settings (`config/config-hd.php` `hd.quality`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QualityConfig {
    /// PNG quality hint (default `95`; stored for parity metadata; PNG is lossless).
    pub png: u8,
    /// JPEG quality `1..=100` (default `90`).
    #[serde(alias = "jpg")]
    pub jpeg: u8,
    /// WebP quality hint (default `85`; `image` 0.25 encodes lossless WebP).
    pub webp: u8,
}

impl Default for QualityConfig {
    fn default() -> Self {
        Self {
            png: 95,
            jpeg: 90,
            webp: 85,
        }
    }
}

impl QualityConfig {
    /// Returns the configured quality for `format`.
    #[must_use]
    pub const fn get(&self, format: ImageFormat) -> u8 {
        match format {
            ImageFormat::Png => self.png,
            ImageFormat::Jpeg => self.jpeg,
            ImageFormat::Webp => self.webp,
        }
    }

    /// Sets the quality for `format`.
    pub const fn set(&mut self, format: ImageFormat, quality: u8) {
        match format {
            ImageFormat::Png => self.png = quality,
            ImageFormat::Jpeg => self.jpeg = quality,
            ImageFormat::Webp => self.webp = quality,
        }
    }
}

/// Storage management settings (`config/config-hd.php` `storage` and `HDAvatar::__construct`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    /// Named storage disk (PHP default `"local"`; `None` uses the application's default disk).
    pub disk: Option<String>,
    /// Relative directory prefix inside the disk (default `"avatars"`).
    pub directory: String,
    /// Maximum storage quota in MiB. `<= 0` means unlimited (matches upstream #214). Default `500`.
    pub max_storage_mb: i64,
    /// Maximum file age in days before cleanup removes it (default `30`).
    pub max_age_days: u32,
    /// Whether storage compression optimizations are enabled (default `true`).
    pub compression: bool,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            disk: Some("local".to_owned()),
            directory: "avatars".to_owned(),
            max_storage_mb: 500,
            max_age_days: 30,
            compression: true,
        }
    }
}

impl StorageConfig {
    /// Returns `true` when a positive storage quota is active (`max_storage_mb > 0`).
    #[must_use]
    pub const fn has_storage_limit(&self) -> bool {
        self.max_storage_mb > 0
    }
}

/// A named responsive avatar dimension (`config/config-hd.php` `responsive_sizes`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponsiveSize {
    /// Width in pixels.
    pub width: u32,
    /// Optional height in pixels (`None` uses `width`).
    pub height: Option<u32>,
    /// Optional font size (`None` computes `floor(width * 0.375)`, matching `ImageExport::exportResponsiveSizes`).
    #[serde(alias = "fontSize")]
    pub font_size: Option<f64>,
}

impl ResponsiveSize {
    /// Creates a square responsive size with automatic font sizing (`floor(width * 0.375)`).
    #[must_use]
    pub const fn new(width: u32) -> Self {
        Self {
            width,
            height: None,
            font_size: None,
        }
    }

    /// Sets explicit height.
    #[must_use]
    pub const fn height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }

    /// Sets explicit font size.
    #[must_use]
    pub const fn font_size(mut self, font_size: f64) -> Self {
        self.font_size = Some(font_size);
        self
    }

    /// Effective height (`height.unwrap_or(width)`).
    #[must_use]
    pub const fn effective_height(self) -> u32 {
        match self.height {
            Some(h) if h > 0 => h,
            _ => self.width,
        }
    }

    /// Effective font size (`font_size.unwrap_or_else(|| (width as f64 * 0.375).floor())`).
    #[must_use]
    pub fn effective_font_size(self) -> f64 {
        self.font_size
            .unwrap_or_else(|| (f64::from(self.width) * 0.375).floor())
    }
}

/// Ordered map of responsive size names to [`ResponsiveSize`] values.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ResponsiveSizes {
    entries: Vec<(String, ResponsiveSize)>,
}

impl ResponsiveSizes {
    /// Creates an empty responsive size table.
    #[must_use]
    pub const fn new() -> Self {
        Self { entries: Vec::new() }
    }

    /// Inserts or replaces a named size, keeping insertion order.
    pub fn insert(&mut self, name: impl Into<String>, size: ResponsiveSize) -> Option<ResponsiveSize> {
        let name = name.into();
        for (existing_name, existing_size) in &mut self.entries {
            if existing_name == &name {
                return Some(std::mem::replace(existing_size, size));
            }
        }
        self.entries.push((name, size));
        None
    }

    /// Looks up a responsive size by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<ResponsiveSize> {
        self.entries.iter().find(|(k, _)| k == name).map(|(_, v)| *v)
    }

    /// Iterates over `(name, size)` in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, ResponsiveSize)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), *v))
    }

    /// Number of responsive sizes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The six built-in responsive sizes from PHP `config/config-hd.php`:
    /// `thumbnail` (64), `small` (128), `medium` (256), `large` (512), `xl` (768), `xxl` (1024).
    #[must_use]
    pub fn builtin() -> Self {
        let mut sizes = Self::new();
        for (name, dim, font) in [
            ("thumbnail", 64, 24.0),
            ("small", 128, 48.0),
            ("medium", 256, 96.0),
            ("large", 512, 192.0),
            ("xl", 768, 288.0),
            ("xxl", 1024, 384.0),
        ] {
            sizes.insert(name, ResponsiveSize::new(dim).height(dim).font_size(font));
        }
        sizes
    }
}

impl Serialize for ResponsiveSizes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (k, v) in &self.entries {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ResponsiveSizes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = ResponsiveSizes;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of responsive size names to dimensions")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut sizes = ResponsiveSizes::new();
                while let Some((k, v)) = map.next_entry::<String, ResponsiveSize>()? {
                    sizes.insert(k, v);
                }
                Ok(sizes)
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

/// High-definition avatar configuration (`config/config-hd.php`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct HdConfig {
    /// Whether HD defaults (`512×512`, `font_size = 192`) apply (default `true`).
    pub enabled: bool,
    /// HD width in pixels (default `512`).
    pub width: u32,
    /// HD height in pixels (default `512`).
    pub height: u32,
    /// HD font size (default `192.0`).
    pub font_size: f64,
    /// Per-format export quality settings.
    pub quality: QualityConfig,
    /// Relative export path on the default disk (`HDAvatarResponse::$exportPath`, default `"avatars"`).
    pub export_path: String,
    /// Named responsive size presets.
    pub responsive_sizes: ResponsiveSizes,
    /// Storage optimization settings.
    pub storage: StorageConfig,
    /// Predefined HD themes (`ultra-hd`, `retina`, `material-hd`) available for registration.
    pub themes: Themes,
}

impl HdConfig {
    /// Configuration matching PHP `config/config-hd.php`.
    #[must_use]
    pub fn laravel_defaults() -> Self {
        Self {
            enabled: true,
            width: 512,
            height: 512,
            font_size: 192.0,
            quality: QualityConfig::default(),
            export_path: "avatars".to_owned(),
            responsive_sizes: ResponsiveSizes::builtin(),
            storage: StorageConfig::default(),
            themes: builtin_hd_themes(),
        }
    }

    /// Looks up a responsive size by name.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownResponsiveSize`] if `name` is not registered.
    pub fn responsive_size(&self, name: &str) -> Result<ResponsiveSize, Error> {
        self.responsive_sizes
            .get(name)
            .ok_or_else(|| Error::UnknownResponsiveSize(name.to_owned()))
    }
}

impl Default for HdConfig {
    fn default() -> Self {
        Self::laravel_defaults()
    }
}

impl Serialize for HdConfig {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Helper<'a> {
            enabled: bool,
            width: u32,
            height: u32,
            font_size: f64,
            quality: QualityConfig,
            export_path: &'a str,
            responsive_sizes: &'a ResponsiveSizes,
            storage: &'a StorageConfig,
            themes: &'a Themes,
        }
        Helper {
            enabled: self.enabled,
            width: self.width,
            height: self.height,
            font_size: self.font_size,
            quality: self.quality,
            export_path: &self.export_path,
            responsive_sizes: &self.responsive_sizes,
            storage: &self.storage,
            themes: &self.themes,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for HdConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawHdSection {
            enabled: Option<bool>,
            width: Option<u32>,
            height: Option<u32>,
            #[serde(alias = "fontSize")]
            font_size: Option<f64>,
            quality: Option<QualityConfig>,
            // Declared-only in PHP config-hd.php; accepted and ignored.
            #[serde(default)]
            antialiasing: Option<bool>,
            #[serde(default)]
            dpi: Option<u32>,
        }
        #[derive(Deserialize)]
        struct RawExportSection {
            path: Option<String>,
            #[serde(default)]
            format: Option<String>,
            #[serde(default)]
            filename_pattern: Option<String>,
            #[serde(default)]
            multiple_formats: Option<bool>,
            #[serde(default)]
            progressive_jpeg: Option<bool>,
            #[serde(default)]
            webp_lossless: Option<bool>,
        }
        // Every key of PHP's `config/config-hd.php` has a field, so a typo or a key from another
        // version is an error instead of a silently ignored setting.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            // Flat fields (Rust-native shape)
            enabled: Option<bool>,
            width: Option<u32>,
            height: Option<u32>,
            #[serde(alias = "fontSize")]
            font_size: Option<f64>,
            quality: Option<QualityConfig>,
            export_path: Option<String>,
            // Nested PHP config-hd.php sections
            hd: Option<RawHdSection>,
            export: Option<RawExportSection>,
            responsive_sizes: Option<ResponsiveSizes>,
            storage: Option<StorageConfig>,
            #[serde(alias = "hd_themes")]
            themes: Option<Themes>,
            // Declared-only trees in PHP config-hd.php; accepted and ignored.
            #[serde(default)]
            performance: Option<serde_json::Value>,
            #[serde(default)]
            features: Option<serde_json::Value>,
            #[serde(default)]
            api: Option<serde_json::Value>,
        }

        let raw = Raw::deserialize(deserializer)?;
        let _ = (raw.performance, raw.features, raw.api);
        let mut cfg = Self::laravel_defaults();

        if let Some(hd) = raw.hd {
            let _ = (hd.antialiasing, hd.dpi);
            if let Some(v) = hd.enabled {
                cfg.enabled = v;
            }
            if let Some(v) = hd.width {
                cfg.width = v;
            }
            if let Some(v) = hd.height {
                cfg.height = v;
            }
            if let Some(v) = hd.font_size {
                cfg.font_size = v;
            }
            if let Some(v) = hd.quality {
                cfg.quality = v;
            }
        }
        if let Some(exp) = raw.export {
            let _ = (
                exp.format,
                exp.filename_pattern,
                exp.multiple_formats,
                exp.progressive_jpeg,
                exp.webp_lossless,
            );
            if let Some(v) = exp.path {
                cfg.export_path = v;
            }
        }

        if let Some(v) = raw.enabled {
            cfg.enabled = v;
        }
        if let Some(v) = raw.width {
            cfg.width = v;
        }
        if let Some(v) = raw.height {
            cfg.height = v;
        }
        if let Some(v) = raw.font_size {
            cfg.font_size = v;
        }
        if let Some(v) = raw.quality {
            cfg.quality = v;
        }
        if let Some(v) = raw.export_path {
            cfg.export_path = v;
        }
        if let Some(v) = raw.responsive_sizes {
            cfg.responsive_sizes = v;
        }
        if let Some(v) = raw.storage {
            cfg.storage = v;
        }
        if let Some(v) = raw.themes {
            cfg.themes = v;
        }
        Ok(cfg)
    }
}

fn builtin_hd_themes() -> Themes {
    let mut themes = Themes::new();
    themes.insert(
        "ultra-hd",
        Theme::new()
            .width(1024)
            .height(1024)
            .font_size(384.0)
            .backgrounds([
                Color::from_known("#667eea", [0x66, 0x7e, 0xea, 255]),
                Color::from_known("#764ba2", [0x76, 0x4b, 0xa2, 255]),
                Color::from_known("#f093fb", [0xf0, 0x93, 0xfb, 255]),
                Color::from_known("#f5576c", [0xf5, 0x57, 0x6c, 255]),
                Color::from_known("#4facfe", [0x4f, 0xac, 0xfe, 255]),
                Color::from_known("#00f2fe", [0x00, 0xf2, 0xfe, 255]),
                Color::from_known("#43e97b", [0x43, 0xe9, 0x7b, 255]),
                Color::from_known("#38f9d7", [0x38, 0xf9, 0xd7, 255]),
                Color::from_known("#ffecd2", [0xff, 0xec, 0xd2, 255]),
                Color::from_known("#fcb69f", [0xfc, 0xb6, 0x9f, 255]),
                Color::from_known("#a8edea", [0xa8, 0xed, 0xea, 255]),
                Color::from_known("#fed6e3", [0xfe, 0xd6, 0xe3, 255]),
            ])
            .foregrounds([Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255])])
            .border(Border::new(4, BorderColor::Foreground).radius(8)),
    );
    themes.insert(
        "retina",
        Theme::new()
            .width(512)
            .height(512)
            .font_size(192.0)
            .backgrounds([
                Color::from_known("#667eea", [0x66, 0x7e, 0xea, 255]),
                Color::from_known("#764ba2", [0x76, 0x4b, 0xa2, 255]),
                Color::from_known("#f093fb", [0xf0, 0x93, 0xfb, 255]),
                Color::from_known("#f5576c", [0xf5, 0x57, 0x6c, 255]),
                Color::from_known("#4facfe", [0x4f, 0xac, 0xfe, 255]),
                Color::from_known("#00f2fe", [0x00, 0xf2, 0xfe, 255]),
                Color::from_known("#43e97b", [0x43, 0xe9, 0x7b, 255]),
                Color::from_known("#38f9d7", [0x38, 0xf9, 0xd7, 255]),
            ])
            .foregrounds([Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255])]),
    );
    themes.insert(
        "material-hd",
        Theme::new()
            .width(384)
            .height(384)
            .font_size(144.0)
            .shape(Shape::Circle)
            .backgrounds([
                Color::from_known("#1976D2", [0x19, 0x76, 0xd2, 255]),
                Color::from_known("#388E3C", [0x38, 0x8e, 0x3c, 255]),
                Color::from_known("#F57C00", [0xf5, 0x7c, 0x00, 255]),
                Color::from_known("#7B1FA2", [0x7b, 0x1f, 0xa2, 255]),
                Color::from_known("#5D4037", [0x5d, 0x40, 0x37, 255]),
                Color::from_known("#455A64", [0x45, 0x5a, 0x64, 255]),
                Color::from_known("#E64A19", [0xe6, 0x4a, 0x19, 255]),
                Color::from_known("#00796B", [0x00, 0x79, 0x6b, 255]),
            ])
            .foregrounds([Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255])])
            .border(Border::new(2, BorderColor::Background)),
    );
    themes
}

/// Options for encoding/exporting a raster avatar.
///
/// PHP equivalent: `ImageExport::exportImage` options.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOptions {
    /// Target image format (default `ImageFormat::Png`).
    pub format: ImageFormat,
    /// Optional encoder quality (`1..=100`; `None` uses the format default: PNG 95, JPEG 90, WebP 85).
    pub quality: Option<u8>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self::new(ImageFormat::Png)
    }
}

impl ExportOptions {
    /// Creates export options for `format` using its default quality.
    #[must_use]
    pub const fn new(format: ImageFormat) -> Self {
        Self {
            format,
            quality: None,
        }
    }

    /// Overrides the quality (`1..=100`).
    #[must_use]
    pub const fn quality(mut self, quality: u8) -> Self {
        self.quality = Some(quality);
        self
    }

    /// Returns the effective quality (explicit value or PHP default for the format).
    #[must_use]
    pub const fn effective_quality(&self) -> u8 {
        match self.quality {
            Some(q) => q,
            None => QualityConfig {
                png: 95,
                jpeg: 90,
                webp: 85,
            }
            .get(self.format),
        }
    }
}

/// Watermark placement positions matching `ImageExport::calculateWatermarkPosition`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WatermarkPosition {
    /// Top-left corner (`[margin, margin + font_size]`).
    TopLeft,
    /// Top-right corner (`[width - margin, margin + font_size]`).
    TopRight,
    /// Bottom-left corner (`[margin, height - margin]`).
    BottomLeft,
    /// Bottom-right corner (`[width - margin, height - margin]`, default).
    #[default]
    BottomRight,
    /// Image center (`[width / 2, height / 2]`).
    Center,
}

impl FromStr for WatermarkPosition {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "top-left" => Ok(Self::TopLeft),
            "top-right" => Ok(Self::TopRight),
            "bottom-left" => Ok(Self::BottomLeft),
            "bottom-right" => Ok(Self::BottomRight),
            "center" => Ok(Self::Center),
            _ => Ok(Self::BottomRight),
        }
    }
}

/// Computes the exact PHP `ImageExport::calculateWatermarkPosition` coordinates `(x, y)`
/// with `margin = floor(width * 0.05)`.
#[must_use]
pub fn calculate_watermark_position(
    position: WatermarkPosition,
    width: u32,
    height: u32,
    font_size: u32,
) -> (u32, u32) {
    let margin = ((f64::from(width) * 0.05).floor()) as u32;
    match position {
        WatermarkPosition::TopLeft => (margin, margin.saturating_add(font_size)),
        WatermarkPosition::TopRight => (width.saturating_sub(margin), margin.saturating_add(font_size)),
        WatermarkPosition::BottomLeft => (margin, height.saturating_sub(margin)),
        WatermarkPosition::BottomRight => (width.saturating_sub(margin), height.saturating_sub(margin)),
        WatermarkPosition::Center => (width / 2, height / 2),
    }
}

/// Watermark overlay options for [`Avatar::render_with_watermark`](crate::Avatar::render_with_watermark).
///
/// PHP equivalent: `ImageExport::exportWithWatermark` options.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct WatermarkOptions {
    /// Watermark text.
    pub text: String,
    /// Position on the avatar canvas (default `BottomRight`).
    pub position: WatermarkPosition,
    /// Opacity in `0.0..=1.0` (default `0.7`). PHP passes its `opacity` option (`0.3`) to
    /// `withTransparency()`, so its watermark is 70% opaque; `0.7` draws the same picture.
    pub opacity: f32,
    /// Watermark text color (default `#FFFFFF`).
    pub color: Color,
    /// Optional font size (`None` computes `floor(width * 0.08)`).
    pub font_size: Option<f64>,
}

impl WatermarkOptions {
    /// Creates watermark options with PHP's defaults (`BottomRight`, 70% opaque, color `#FFFFFF`).
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            position: WatermarkPosition::BottomRight,
            opacity: 0.7,
            color: Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255]),
            font_size: None,
        }
    }

    /// Sets `position`.
    #[must_use]
    pub const fn position(mut self, position: WatermarkPosition) -> Self {
        self.position = position;
        self
    }

    /// Sets `opacity` (clamped to `0.0..=1.0`).
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Sets `color`.
    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Sets explicit `font_size`.
    #[must_use]
    pub const fn font_size(mut self, font_size: f64) -> Self {
        self.font_size = Some(font_size);
        self
    }
}

/// Style overrides for one frame of a [`SpriteSheet`].
///
/// PHP equivalent: one variation entry passed to `ImageExport::exportSpriteSheet`.
/// Variations carry over sequentially to later frames, matching PHP `applyVariation`.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variation {
    /// Optional background override.
    pub background: Option<Color>,
    /// Optional foreground override.
    pub foreground: Option<Color>,
    /// Optional shape override.
    pub shape: Option<Shape>,
    /// Optional border override.
    pub border: Option<Border>,
    /// Optional font size override.
    pub font_size: Option<f64>,
}

impl Variation {
    /// Creates an empty variation.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides `background`.
    #[must_use]
    pub fn background(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }

    /// Overrides `foreground`.
    #[must_use]
    pub fn foreground(mut self, color: Color) -> Self {
        self.foreground = Some(color);
        self
    }

    /// Overrides `shape`.
    #[must_use]
    pub const fn shape(mut self, shape: Shape) -> Self {
        self.shape = Some(shape);
        self
    }

    /// Overrides `border`.
    #[must_use]
    pub fn border(mut self, border: Border) -> Self {
        self.border = Some(border);
        self
    }

    /// Overrides `font_size`.
    #[must_use]
    pub const fn font_size(mut self, font_size: f64) -> Self {
        self.font_size = Some(font_size);
        self
    }
}

/// Horizontal sprite sheet specification.
///
/// PHP equivalent: `ImageExport::exportSpriteSheet` / `HDAvatar::createSpriteSheet`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheet {
    /// Ordered frame variations.
    pub variations: Vec<Variation>,
    /// Optional explicit frame count override for total canvas width (`sprite_width * avatar.width`).
    pub sprite_width: Option<u32>,
}

impl SpriteSheet {
    /// Creates a sprite sheet from `variations`.
    #[must_use]
    pub fn new(variations: impl IntoIterator<Item = Variation>) -> Self {
        Self {
            variations: variations.into_iter().collect(),
            sprite_width: None,
        }
    }

    /// Overrides the horizontal frame count (`options['sprite_width']` in PHP).
    #[must_use]
    pub const fn sprite_width(mut self, frames: u32) -> Self {
        self.sprite_width = Some(frames);
        self
    }
}

/// One encoded avatar from [`Avatar::export_responsive_sizes`](crate::Avatar::export_responsive_sizes).
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ResponsiveImage {
    /// Size preset name (for example, `"small"` or `"large"`).
    pub name: String,
    /// The responsive size definition used to render this image.
    pub size: ResponsiveSize,
    /// Encoded image bytes and format metadata.
    pub image: EncodedImage,
}

/// Format capabilities and estimated file sizes (`ImageExport::getExportStats` / `estimateFileSizes`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExportStats {
    /// Supported raster export formats (`png`, `jpeg`, `webp`).
    pub formats: Vec<ImageFormat>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Estimated file sizes in bytes per format (`width * height * factor`, matching PHP).
    pub estimated_bytes: Vec<(ImageFormat, u64)>,
}

/// Sanitizes an arbitrary filename fragment matching `ImageExport::sanitizeFilename`.
///
/// Replaces `/ \ : * ? " < > |` and control characters with `_`, collapses consecutive underscores,
/// trims leading/trailing underscores and dots-only traversal segments, and truncates to 100 bytes.
#[must_use]
pub fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(100));
    let mut prev_underscore = false;
    for ch in name.chars() {
        let is_unsafe = matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control();
        if is_unsafe || ch == '_' {
            if !prev_underscore && !out.is_empty() {
                out.push('_');
                prev_underscore = true;
            }
        } else {
            out.push(ch);
            prev_underscore = false;
        }
    }
    let trimmed = out.trim_matches('_');
    // Truncate to at most 100 bytes on a UTF-8 char boundary.
    let mut end = trimmed.len().min(100);
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let candidate = trimmed[..end].trim_matches('_');
    if candidate.is_empty() || candidate == "." || candidate == ".." {
        "avatar".to_owned()
    } else {
        candidate.to_owned()
    }
}

/// Sanitizes a name for optimized storage filenames matching `StorageOptimization::generateOptimizedFilename`
/// (`preg_replace('/[^a-zA-Z0-9_-]/', '_', $name)`), falling back to `"avatar"` when empty.
#[must_use]
pub fn sanitize_storage_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(100));
    for ch in name.chars().take(100) {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.bytes().all(|b| b == b'_') {
        "avatar".to_owned()
    } else {
        out
    }
}
