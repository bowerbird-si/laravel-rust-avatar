//! Owned per-avatar value with fluent setters, typed getters, SVG/Gravatar/raster outputs, and HD pure rendering.

use std::fmt;
use std::path::Path;

use crate::color::Color;
use crate::config::{AvatarConfig, Border, BorderColor, Shape, Theme, ThemeSelection, Themes};
use crate::error::{Error, Limit};
use crate::factory::FactoryInner;
use crate::font::{Font, sha256_hex};
use crate::gravatar::{gravatar_url, plain_gravatar_url};
use crate::hd::{
    ExportOptions, ExportStats, ResponsiveImage, ResponsiveSizes, SpriteSheet, WatermarkOptions,
};
use crate::initials::InitialsOptions;
use crate::raster::{
    EncodedImage, ImageFormat, RasterParams, RenderedImage, apply_watermark, compose_horizontal_sprite,
    render_avatar,
};
use crate::svg::{SvgParams, render_svg};

/// An owned, thread-safe (`Send + Sync`) avatar configured for a single name.
///
/// Created via [`AvatarFactory::create`](crate::AvatarFactory::create). Every fluent `set_*` method
/// consumes `self` and returns the updated `Avatar` without mutating any shared state.
#[derive(Clone)]
#[must_use]
pub struct Avatar {
    factory: std::sync::Arc<FactoryInner>,
    name: String,
    shape: Shape,
    chars: u32,
    width: u32,
    height: u32,
    responsive: bool,
    font_size: f64,
    font_family: Option<String>,
    ascii: bool,
    uppercase: bool,
    rtl: bool,
    border: Border,
    available_backgrounds: Vec<Color>,
    available_foregrounds: Vec<Color>,
    available_fonts: Vec<Font>,
    background: Color,
    foreground: Color,
    font: Option<Font>,
    theme: ThemeSelection,
    themes: Themes,
    theme_fonts: Vec<(String, Vec<Font>)>,
    initials: String,
}

impl fmt::Debug for Avatar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Avatar")
            .field("name", &self.name)
            .field("initials", &self.initials)
            .field("shape", &self.shape)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("background", &self.background)
            .field("foreground", &self.foreground)
            .field("border", &self.border)
            .finish()
    }
}

impl Avatar {
    pub(crate) fn from_factory(factory: std::sync::Arc<FactoryInner>, name: String) -> Self {
        let cfg = &factory.config;
        let mut avatar = Self {
            shape: cfg.shape,
            chars: cfg.chars,
            width: cfg.width,
            height: cfg.height,
            responsive: cfg.responsive,
            font_size: cfg.font_size,
            font_family: cfg.font_family.clone(),
            ascii: cfg.ascii,
            uppercase: cfg.uppercase,
            rtl: cfg.rtl,
            border: cfg.border.clone(),
            available_backgrounds: cfg.backgrounds.clone(),
            available_foregrounds: cfg.foregrounds.clone(),
            available_fonts: factory.fonts.clone(),
            background: Color::from_known("#CCCCCC", [0xcc, 0xcc, 0xcc, 255]),
            foreground: Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255]),
            font: factory.default_font.clone(),
            theme: cfg.theme.clone(),
            themes: cfg.themes.clone(),
            theme_fonts: factory.theme_fonts.clone(),
            initials: String::new(),
            name,
            factory,
        };
        avatar.init_theme();
        avatar.rebuild_initials();
        avatar
    }

    // -------------------------------------------------------------------------
    // Fluent setters (PHP AttributeSetter + Avatar)
    // -------------------------------------------------------------------------

    /// Sets the avatar name and re-runs theme, color, and font selection.
    ///
    /// PHP equivalent: calling `Avatar::create($name)` again on an existing instance. As in PHP, a
    /// selected theme re-applies its defaults; runtime overrides made before this call are kept
    /// only when no theme is selected.
    ///
    /// Nothing is checked here; [`Avatar::try_with_name`] refuses a name that is too long first.
    #[doc(alias = "create")]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self.init_theme();
        self.rebuild_initials();
        self
    }

    /// Sets the avatar name after checking that it is within
    /// [`RenderLimits::max_name_bytes`](crate::RenderLimits::max_name_bytes).
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] with [`Limit::NameBytes`] when the name is too long.
    pub fn try_with_name(mut self, name: impl AsRef<str>) -> Result<Self, Error> {
        let name = name.as_ref();
        self.factory.config.limits.check_name(name)?;
        self.name = name.to_owned();
        self.init_theme();
        self.rebuild_initials();
        Ok(self)
    }

    /// Overrides the background color. PHP equivalent: `Avatar::setBackground`.
    #[doc(alias = "setBackground")]
    pub fn set_background(mut self, color: impl Into<Color>) -> Self {
        self.background = color.into();
        self
    }

    /// Overrides the foreground (text) color. PHP equivalent: `Avatar::setForeground`.
    #[doc(alias = "setForeground")]
    pub fn set_foreground(mut self, color: impl Into<Color>) -> Self {
        self.foreground = color.into();
        self
    }

    /// Overrides dimensions. When `height` is `None` or `Some(0)`, sets `height = width`.
    ///
    /// PHP equivalent: `Avatar::setDimension`.
    #[doc(alias = "setDimension")]
    pub fn set_dimension(mut self, width: u32, height: impl Into<Option<u32>>) -> Self {
        let h = match height.into() {
            Some(0) | None => width,
            Some(v) => v,
        };
        self.width = width;
        self.height = h;
        self
    }

    /// Sets responsive SVG mode (`true` omits `width` and `height` attributes on `<svg>`).
    ///
    /// PHP equivalent: `Avatar::setResponsive`.
    #[doc(alias = "setResponsive")]
    pub const fn set_responsive(mut self, responsive: bool) -> Self {
        self.responsive = responsive;
        self
    }

    /// Sets the font size. PHP equivalent: `Avatar::setFontSize`.
    #[doc(alias = "setFontSize")]
    pub fn set_font_size(mut self, size: impl Into<f64>) -> Self {
        self.font_size = size.into();
        self
    }

    /// Sets the SVG `font-family` attribute (`""` and `"0"` are omitted in SVG, matching PHP).
    ///
    /// PHP equivalent: `Avatar::setFontFamily`.
    #[doc(alias = "setFontFamily")]
    pub fn set_font_family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Sets border width and color, resetting the corner radius to `0`.
    ///
    /// PHP equivalent: `Avatar::setBorder($size, $color)`.
    #[doc(alias = "setBorder")]
    pub fn set_border(mut self, size: u32, color: impl Into<BorderColor>) -> Self {
        self.border = Border::new(size, color);
        self
    }

    /// Sets border width, color, and SVG corner radius (`rx`).
    ///
    /// PHP equivalent: `Avatar::setBorder($size, $color, $radius)`.
    #[doc(alias = "setBorder")]
    pub fn set_border_with_radius(mut self, size: u32, color: impl Into<BorderColor>, radius: u32) -> Self {
        self.border = Border::new(size, color).radius(radius);
        self
    }

    /// Sets the SVG rectangle corner radius (`rx`). PHP equivalent: `Avatar::setBorderRadius`.
    #[doc(alias = "setBorderRadius")]
    pub const fn set_border_radius(mut self, radius: u32) -> Self {
        self.border.radius = radius;
        self
    }

    /// Sets the avatar shape. PHP equivalent: `Avatar::setShape`.
    #[doc(alias = "setShape")]
    pub const fn set_shape(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets the initials character count and recomputes initials. PHP equivalent: `Avatar::setChars`.
    #[doc(alias = "setChars")]
    pub fn set_chars(mut self, chars: u32) -> Self {
        self.chars = chars;
        self.rebuild_initials();
        self
    }

    /// Sets the raster rendering font. PHP equivalent: `Avatar::setFont`.
    ///
    /// PHP silently ignores a path that is not a file; here the font is loaded and validated before
    /// it can be set, so there is nothing to ignore.
    #[doc(alias = "setFont")]
    pub fn set_font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    /// Registers a named theme on this avatar. PHP equivalent: `Avatar::addTheme`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Font`], [`Error::Io`], or [`Error::LimitExceeded`] when the theme lists a
    /// font that cannot be loaded.
    #[doc(alias = "addTheme")]
    pub fn add_theme(mut self, name: impl Into<String>, theme: Theme) -> Result<Self, Error> {
        let fonts = self.resolve_theme_fonts(&theme)?;
        let name = name.into();
        if let Some(fonts) = fonts {
            upsert(&mut self.theme_fonts, &name, fonts);
        }
        self.themes.insert(name, theme);
        Ok(self)
    }

    /// Applies a partial [`Theme`] directly onto this avatar, taking missing fields from the base
    /// config. As in PHP, the font resets to the default font and colors are not re-picked.
    ///
    /// PHP equivalent: `Avatar::applyTheme`.
    ///
    /// # Errors
    ///
    /// Returns an error when the theme lists a font that cannot be loaded.
    #[doc(alias = "applyTheme")]
    pub fn apply_theme(mut self, theme: &Theme) -> Result<Self, Error> {
        let fonts = self.resolve_theme_fonts(theme)?;
        self.apply_theme_inner(theme, fonts.as_deref());
        self.rebuild_initials();
        Ok(self)
    }

    /// Selects a registered theme by name and re-runs theme, color, and font selection.
    ///
    /// PHP equivalent: `Avatar::setTheme('name')`. A name that isn't registered is a no-op, exactly
    /// like PHP (that includes `"*"` unless a theme is literally named `*`).
    #[doc(alias = "setTheme")]
    pub fn set_theme(mut self, name: &str) -> Self {
        if self.themes.get(name).is_none() {
            return self;
        }
        self.theme = ThemeSelection::Names(vec![name.to_owned()]);
        self.init_theme();
        self.rebuild_initials();
        self
    }

    /// Selects themes from a list of names and re-runs theme, color, and font selection.
    ///
    /// PHP equivalent: `Avatar::setTheme(['a', 'b'])`. A `"*"` entry adds every registered theme;
    /// an unknown name contributes the base config (no theme) as a candidate.
    #[doc(alias = "setTheme")]
    pub fn set_theme_names<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.theme = ThemeSelection::Names(names.into_iter().map(|s| s.as_ref().to_owned()).collect());
        self.init_theme();
        self.rebuild_initials();
        self
    }

    // -------------------------------------------------------------------------
    // Typed getters (PHP AttributeGetter + Avatar::getInitial)
    // -------------------------------------------------------------------------

    /// Returns the input name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the initials for the current name.
    ///
    /// PHP equivalent: `Avatar::getInitial`. PHP only computes initials when an avatar is rendered
    /// or cached; here they are always current for the name set with `create` or `with_name`.
    #[doc(alias = "getInitial")]
    #[must_use]
    pub fn initials(&self) -> &str {
        &self.initials
    }

    /// Returns the resolved background color. PHP equivalent: `Avatar::getBackground`.
    #[doc(alias = "getBackground")]
    #[must_use]
    pub const fn background(&self) -> &Color {
        &self.background
    }

    /// Returns the resolved foreground color. PHP equivalent: `Avatar::getForeground`.
    #[doc(alias = "getForeground")]
    #[must_use]
    pub const fn foreground(&self) -> &Color {
        &self.foreground
    }

    /// Returns the avatar shape. PHP equivalent: `Avatar::getShape`.
    #[doc(alias = "getShape")]
    #[must_use]
    pub const fn shape(&self) -> Shape {
        self.shape
    }

    /// Returns the avatar width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Returns the avatar height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns the font size.
    #[must_use]
    pub const fn font_size(&self) -> f64 {
        self.font_size
    }

    /// Returns the SVG `font-family`, if set.
    #[must_use]
    pub fn font_family(&self) -> Option<&str> {
        self.font_family.as_deref()
    }

    /// Returns the border configuration.
    #[must_use]
    pub const fn border(&self) -> &Border {
        &self.border
    }

    /// Returns the resolved border color (`foreground`, `background`, or the explicit color).
    #[must_use]
    pub fn resolved_border_color(&self) -> &Color {
        self.border.color.resolve(&self.foreground, &self.background)
    }

    /// Returns the configured initials length (`chars`).
    #[must_use]
    pub const fn chars(&self) -> u32 {
        self.chars
    }

    /// Returns `true` when responsive SVG mode is enabled.
    #[must_use]
    pub const fn is_responsive(&self) -> bool {
        self.responsive
    }

    /// Returns `true` when initials are transliterated to ASCII.
    #[must_use]
    pub const fn is_ascii(&self) -> bool {
        self.ascii
    }

    /// Returns `true` when initials are uppercased.
    #[must_use]
    pub const fn is_uppercase(&self) -> bool {
        self.uppercase
    }

    /// Returns `true` when initials are reversed for RTL display.
    #[must_use]
    pub const fn is_rtl(&self) -> bool {
        self.rtl
    }

    /// Returns the active raster rendering [`Font`], if any.
    #[must_use]
    pub const fn font(&self) -> Option<&Font> {
        self.font.as_ref()
    }

    /// Returns the base [`AvatarConfig`] of the factory that created this avatar.
    #[must_use]
    pub fn config(&self) -> &AvatarConfig {
        &self.factory.config
    }

    // -------------------------------------------------------------------------
    // Outputs (SVG, Gravatar, Raster, Base64, Save)
    // -------------------------------------------------------------------------

    /// Renders the avatar as an SVG string, byte-identical to PHP `Avatar::toSvg()` for valid input.
    ///
    /// The result is well-formed XML: text and attribute values are escaped and colors are validated
    /// [`Color`] values, so it carries no script, event attribute, or external paint reference.
    #[doc(alias = "toSvg")]
    #[must_use]
    pub fn to_svg(&self) -> String {
        render_svg(&SvgParams {
            width: self.width,
            height: self.height,
            responsive: self.responsive,
            shape: self.shape,
            border_size: self.border.size,
            border_color: self.resolved_border_color().as_str(),
            border_radius: self.border.radius,
            background: self.background.as_str(),
            foreground: self.foreground.as_str(),
            font_size: self.font_size,
            font_family: self.font_family.as_deref(),
            initials: &self.initials,
        })
    }

    /// Generates a Gravatar URL: SHA-256 of the trimmed, ASCII-lowercased name, with `s=<width>`
    /// when the width is not zero.
    ///
    /// PHP equivalent: `Avatar::toGravatar()`.
    #[doc(alias = "toGravatar")]
    #[must_use]
    pub fn to_gravatar(&self) -> String {
        plain_gravatar_url(&self.name, self.width)
    }

    /// Generates a Gravatar URL with query parameters sorted as PHP's `ksort()` sorts them. A
    /// caller's `s` overrides the width, and keys and values are percent-encoded where PHP
    /// concatenates them unencoded.
    ///
    /// The parameters stay within two of the [`RenderLimits`](crate::RenderLimits):
    /// [`max_gravatar_params`](crate::RenderLimits::max_gravatar_params) of them, together at
    /// most [`max_gravatar_bytes`](crate::RenderLimits::max_gravatar_bytes) long. The width's
    /// `s` is one of them, alone when the caller passes none.
    ///
    /// PHP equivalent: `Avatar::toGravatar($param)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] when the parameters exceed either limit.
    #[doc(alias = "toGravatar")]
    pub fn to_gravatar_with<I, K, V>(&self, params: I) -> Result<String, Error>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        gravatar_url(&self.name, self.width, &self.factory.config.limits, params)
    }

    /// Checks the name length, the dimensions, the pixel count, the font size and the number of
    /// initials against the configured [`RenderLimits`](crate::RenderLimits).
    ///
    /// [`render`](Self::render) runs it first. [`to_svg`](Self::to_svg) and
    /// [`to_gravatar`](Self::to_gravatar) don't: call it yourself when a name comes from untrusted
    /// input and the avatar only becomes an SVG or a URL.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] or [`Error::Config`] when a check fails.
    pub fn check_limits(&self) -> Result<(), Error> {
        let limits = &self.factory.config.limits;
        limits.check_name(&self.name)?;
        limits.check_dimensions(self.width, self.height)?;
        limits.check_text(self.font_size, self.initials.chars().count())?;
        if u64::from(self.chars) > u64::from(limits.max_chars) {
            return Err(Error::LimitExceeded {
                limit: Limit::Chars,
                actual: u64::from(self.chars),
                max: u64::from(limits.max_chars),
            });
        }
        Ok(())
    }

    /// Renders the avatar into an in-memory RGBA8 image with a transparent canvas.
    ///
    /// PHP equivalent: `Avatar::buildAvatar()` and `Avatar::getImageObject()`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`], [`Error::Config`], or [`Error::NoFont`].
    #[doc(alias = "buildAvatar")]
    #[doc(alias = "getImageObject")]
    pub fn render(&self) -> Result<RenderedImage, Error> {
        self.check_limits()?;
        let font = self.font.as_ref().ok_or(Error::NoFont)?;
        render_avatar(&RasterParams {
            width: self.width,
            height: self.height,
            shape: self.shape,
            background: &self.background,
            foreground: &self.foreground,
            border_size: self.border.size,
            border_color: self.resolved_border_color(),
            font,
            font_size: self.font_size,
            initials: &self.initials,
        })
    }

    /// Renders the avatar as an uncached `data:image/png;base64,...` data URI.
    ///
    /// PHP equivalent: `Avatar::toBase64()` and `Avatar::__toString()`. In a Laravel application,
    /// `AvatarManager::to_base64` adds the cache PHP uses here.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Avatar::render`] or [`Error::Encode`].
    #[doc(alias = "toBase64")]
    #[doc(alias = "__toString")]
    pub fn to_base64(&self) -> Result<String, Error> {
        self.render()?.to_data_uri(ImageFormat::Png)
    }

    /// Renders the avatar and writes it to `path` with quality `90`. The format comes from the file
    /// extension: `png`, `jpg`, `jpeg`, or `webp`.
    ///
    /// PHP equivalent: `Avatar::save($path)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnsupportedFormat`] for any other extension, plus render, encode, and I/O errors.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        self.save_with_quality(path, 90)
    }

    /// Renders the avatar and writes it to `path` with the given JPEG `quality` (`1..=100`).
    ///
    /// PHP equivalent: `Avatar::save($path, $quality)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnsupportedFormat`] for any other extension, plus render, encode, and I/O errors.
    #[doc(alias = "save")]
    pub fn save_with_quality(&self, path: impl AsRef<Path>, quality: u8) -> Result<(), Error> {
        let path = path.as_ref();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
        let format =
            ImageFormat::from_extension(ext).ok_or_else(|| Error::UnsupportedFormat(ext.to_owned()))?;
        self.render()?.encode(format, Some(quality))?.save(path)
    }

    // -------------------------------------------------------------------------
    // HD rendering (pure: no storage)
    // -------------------------------------------------------------------------

    /// Renders a blurred 64×64 PNG data URI for lazy loading, without changing this avatar.
    ///
    /// PHP equivalent: `HDAvatarResponse::toPlaceholder()`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Avatar::render`] or [`Error::Encode`].
    #[doc(alias = "toPlaceholder")]
    pub fn to_placeholder(&self) -> Result<String, Error> {
        self.to_placeholder_sized(64, 64)
    }

    /// Renders a blurred PNG data URI of `width × height` pixels with `font_size = width / 4`.
    ///
    /// PHP equivalent: `HDAvatarResponse::toPlaceholder($width, $height)`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Avatar::render`] or [`Error::Encode`].
    #[doc(alias = "toPlaceholder")]
    pub fn to_placeholder_sized(&self, width: u32, height: u32) -> Result<String, Error> {
        let sized = self
            .clone()
            .set_dimension(width, height)
            .set_font_size(f64::from(width) / 4.0);
        sized.render()?.blur(5)?.to_data_uri(ImageFormat::Png)
    }

    /// Renders the avatar and draws `options.text` over it.
    ///
    /// PHP equivalent: `ImageExport::exportWithWatermark`, which rebuilds the avatar after drawing
    /// the watermark and so loses it.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Avatar::render`], [`Error::LimitExceeded`] for a watermark that is
    /// over the font size limit or longer than 64 characters, or [`Error::NoFont`].
    #[doc(alias = "exportWithWatermark")]
    pub fn render_with_watermark(&self, options: &WatermarkOptions) -> Result<RenderedImage, Error> {
        // The watermark's glyphs are rasterized whole, like the initials: bound them first.
        const WATERMARK_MAX_CHARS: usize = 64;
        let font_size = options
            .font_size
            .unwrap_or_else(|| (f64::from(self.width) * 0.08).floor());
        self.factory.config.limits.check_text(font_size, 0)?;
        let length = options.text.chars().count();
        if length > WATERMARK_MAX_CHARS {
            return Err(Error::LimitExceeded {
                limit: Limit::Chars,
                actual: length as u64,
                max: WATERMARK_MAX_CHARS as u64,
            });
        }
        let mut rendered = self.render()?;
        let font = self.font.as_ref().ok_or(Error::NoFont)?;
        apply_watermark(&mut rendered, font, options)?;
        Ok(rendered)
    }

    /// Checks that `sheet` can be rendered for this avatar within the limits, before anything is
    /// made for it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] for a sheet without variations or whose width overflows, and
    /// [`Error::LimitExceeded`] when the variation count or the sheet's size exceeds the limits.
    pub fn check_sprite_sheet(&self, sheet: &SpriteSheet) -> Result<(), Error> {
        let limits = &self.factory.config.limits;
        if sheet.variations.is_empty() {
            return Err(Error::Config(
                "a sprite sheet needs at least one variation".to_owned(),
            ));
        }
        if sheet.variations.len() > limits.max_sprite_variations {
            return Err(Error::LimitExceeded {
                limit: Limit::SpriteVariations,
                actual: sheet.variations.len() as u64,
                max: limits.max_sprite_variations as u64,
            });
        }
        let slots = sheet.sprite_width.unwrap_or(sheet.variations.len() as u32);
        let total_width = self
            .width
            .checked_mul(slots)
            .ok_or_else(|| Error::Config("sprite sheet width overflow".to_owned()))?;
        limits.check_dimensions(total_width, self.height)
    }

    /// Renders the avatar once per variation and places the frames side by side, left to right.
    ///
    /// PHP equivalent: `ImageExport::exportSpriteSheet`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Avatar::check_sprite_sheet`] and of [`Avatar::render`].
    #[doc(alias = "exportSpriteSheet")]
    pub fn render_sprite_sheet(&self, sheet: &SpriteSheet) -> Result<RenderedImage, Error> {
        self.check_sprite_sheet(sheet)?;
        let slots = sheet.sprite_width.unwrap_or(sheet.variations.len() as u32);
        let total_width = self.width * slots;
        // Only the frames inside the output's width are rendered, one at a time, so the memory
        // follows the sheet, which [`Avatar::check_sprite_sheet`] bounded.
        let drawn = sheet.variations.len().min(slots as usize);

        let frames = sheet
            .variations
            .iter()
            .take(drawn)
            .scan(self.clone(), |current, variation| {
                // Variations carry over to later frames, as in PHP `applyVariation`.
                if let Some(bg) = &variation.background {
                    *current = current.clone().set_background(bg.clone());
                }
                if let Some(fg) = &variation.foreground {
                    *current = current.clone().set_foreground(fg.clone());
                }
                if let Some(shape) = variation.shape {
                    *current = current.clone().set_shape(shape);
                }
                if let Some(border) = &variation.border {
                    current.border = border.clone();
                }
                if let Some(fs) = variation.font_size {
                    *current = current.clone().set_font_size(fs);
                }
                Some(current.render())
            });
        compose_horizontal_sprite(frames, total_width, self.height)
    }

    /// Renders and encodes the avatar with `options`.
    ///
    /// PHP equivalent: `ImageExport::exportImage`, which under Intervention Image 4 writes the file
    /// and then throws a `TypeError` because `save()` returns `void`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Avatar::render`] or [`Error::Encode`].
    #[doc(alias = "exportImage")]
    pub fn export_image(&self, options: &ExportOptions) -> Result<EncodedImage, Error> {
        self.render()?
            .encode(options.format, Some(options.encoder_quality()))
    }

    /// Renders and encodes the avatar at every named size without changing this avatar.
    ///
    /// PHP equivalent: `ImageExport::exportResponsiveSizes` and `HDAvatarResponse::exportResponsive`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] when there are more sizes than
    /// [`RenderLimits::max_batch_size`](crate::RenderLimits::max_batch_size), before anything is
    /// rendered, and the errors of [`Avatar::export_image`] for any size.
    #[doc(alias = "exportResponsiveSizes")]
    #[doc(alias = "exportResponsive")]
    pub fn export_responsive_sizes(
        &self,
        sizes: &ResponsiveSizes,
        options: &ExportOptions,
    ) -> Result<Vec<ResponsiveImage>, Error> {
        self.check_batch(sizes.len())?;
        let mut out = Vec::with_capacity(sizes.len());
        for (name, size) in sizes.iter() {
            let sized = self
                .clone()
                .set_dimension(size.width, size.effective_height())
                .set_font_size(size.effective_font_size());
            out.push(ResponsiveImage {
                name: name.to_owned(),
                size,
                image: sized.export_image(options)?,
            });
        }
        Ok(out)
    }

    /// Refuses more than `limits.max_batch_size` items before any of them is made.
    pub(crate) fn check_batch(&self, count: usize) -> Result<(), Error> {
        let max = self.factory.config.limits.max_batch_size;
        if count > max {
            return Err(Error::LimitExceeded {
                limit: Limit::BatchSize,
                actual: count as u64,
                max: max as u64,
            });
        }
        Ok(())
    }

    /// Lists the supported export formats and PHP's estimated file sizes for the current dimensions.
    ///
    /// PHP equivalent: `ImageExport::getExportStats` and `estimateFileSizes`.
    #[doc(alias = "getExportStats")]
    #[doc(alias = "estimateFileSizes")]
    #[must_use]
    pub fn export_stats(&self) -> ExportStats {
        let pixels = f64::from(self.width) * f64::from(self.height);
        ExportStats {
            formats: ImageFormat::ALL.to_vec(),
            width: self.width,
            height: self.height,
            estimated_bytes: vec![
                (ImageFormat::Png, (pixels * 3.5) as u64),
                (ImageFormat::Jpeg, (pixels * 0.5) as u64),
                (ImageFormat::Webp, (pixels * 0.4) as u64),
            ],
        }
    }

    /// Returns a stable file name for stored copies of this exact avatar, `<hash>.<ext>`.
    ///
    /// PHP equivalent: `HDAvatarResponse::getCachedUrl` (stable file name from `generateContentHash`).
    #[doc(alias = "generateFilename")]
    #[must_use]
    pub fn filename(&self, format: ImageFormat) -> String {
        format!("{}.{}", self.content_hash(), format.extension())
    }

    /// Returns a stable 16-character hash of everything that changes the rendered avatar: name,
    /// initials, shape, chars, font content, font size, dimensions, border, colors, and font family.
    ///
    /// PHP equivalent: `Avatar::generateContentHash` (an 8-character MD5 prefix there).
    #[doc(alias = "generateContentHash")]
    #[must_use]
    pub fn content_hash(&self) -> String {
        self.content_digest()[..16].to_owned()
    }

    /// Returns the SHA-256 of everything that changes the rendered avatar: the 64 hexadecimal
    /// characters that [`Avatar::content_hash`] cuts to 16.
    #[must_use]
    pub fn content_digest(&self) -> String {
        sha256_hex(self.hash_payload().as_bytes())
    }

    /// Returns the cache key for this avatar's base64 image: the configured prefix followed by a
    /// SHA-256 of the same inputs as [`Avatar::content_hash`]. Different names or styles never share
    /// a key (upstream issue 182).
    ///
    /// PHP equivalent: `Avatar::cacheKey`, used by `Avatar::toBase64`.
    #[doc(alias = "cacheKey")]
    #[doc(alias = "toBase64")]
    #[must_use]
    pub fn cache_key(&self) -> String {
        format!(
            "{}{}",
            self.factory.config.cache.key_prefix,
            sha256_hex(self.hash_payload().as_bytes())
        )
    }

    fn hash_payload(&self) -> String {
        // The free-text fields carry their byte length, so no field can be mistaken for part of
        // the next one.
        format!(
            "v2|n={};{}|i={};{}|s={}|c={}|f={}|fs={:x}|w={}|h={}|bs={}|bc={};{}|br={}|bg={};{}|fg={};{}|ff={};{}",
            self.name.len(),
            self.name,
            self.initials.len(),
            self.initials,
            self.shape.as_str(),
            self.chars,
            self.font.as_ref().map_or("", Font::digest),
            self.font_size.to_bits(),
            self.width,
            self.height,
            self.border.size,
            self.resolved_border_color().as_str().len(),
            self.resolved_border_color().as_str(),
            self.border.radius,
            self.background.as_str().len(),
            self.background.as_str(),
            self.foreground.as_str().len(),
            self.foreground.as_str(),
            self.font_family.as_deref().unwrap_or("").len(),
            self.font_family.as_deref().unwrap_or(""),
        )
    }

    // -------------------------------------------------------------------------
    // PHP-exact selection and theme resolution
    // -------------------------------------------------------------------------

    /// PHP `initTheme`: apply a theme chosen by name, then pick foreground, background, and font.
    fn init_theme(&mut self) {
        self.set_random_theme();
        if let Some(fg) = pick_element(&self.name, &self.available_foregrounds) {
            self.foreground = fg.clone();
        }
        if let Some(bg) = pick_element(&self.name, &self.available_backgrounds) {
            self.background = bg.clone();
        }
        if let Some(font) = pick_element(&self.name, &self.available_fonts) {
            self.font = Some(font.clone());
        }
    }

    /// PHP `setRandomTheme` + `resolveTheme`: candidates are keyed by theme name in first-seen
    /// order; `"*"` adds every registered theme; an unknown name contributes the base config.
    fn set_random_theme(&mut self) {
        let names: Vec<String> = match &self.theme {
            ThemeSelection::All => self.themes.names().map(str::to_owned).collect(),
            ThemeSelection::Names(names) => {
                let mut out: Vec<String> = Vec::new();
                for name in names {
                    if name == "*" {
                        for key in self.themes.names() {
                            upsert_name(&mut out, key);
                        }
                    } else {
                        upsert_name(&mut out, name);
                    }
                }
                out
            }
        };
        let Some(name) = pick_element(&self.name, &names) else {
            return;
        };
        let theme = self.themes.get(name).cloned().unwrap_or_default();
        let fonts = self
            .theme_fonts
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, fonts)| fonts.clone());
        self.apply_theme_inner(&theme, fonts.as_deref());
    }

    /// PHP `applyTheme`: theme values over base config; the font resets to the default font.
    fn apply_theme_inner(&mut self, theme: &Theme, theme_fonts: Option<&[Font]>) {
        let base = &self.factory.config;
        self.shape = theme.shape.unwrap_or(base.shape);
        self.chars = theme.chars.unwrap_or(base.chars);
        self.available_backgrounds = theme
            .backgrounds
            .clone()
            .unwrap_or_else(|| base.backgrounds.clone());
        self.available_foregrounds = theme
            .foregrounds
            .clone()
            .unwrap_or_else(|| base.foregrounds.clone());
        self.available_fonts = match theme_fonts {
            Some(fonts) => fonts.to_vec(),
            None => self.factory.fonts.clone(),
        };
        self.font = self.factory.default_font.clone();
        self.font_size = theme.font_size.unwrap_or(base.font_size);
        self.width = theme.width.unwrap_or(base.width);
        self.height = theme.height.unwrap_or(base.height);
        self.responsive = theme.responsive.unwrap_or(base.responsive);
        self.ascii = theme.ascii.unwrap_or(base.ascii);
        self.uppercase = theme.uppercase.unwrap_or(base.uppercase);
        self.rtl = theme.rtl.unwrap_or(base.rtl);
        self.border = match (&theme.border, &theme.partial_border) {
            (Some(border), _) => border.clone(),
            (None, Some(partial)) => partial.apply_onto(&base.border),
            (None, None) => base.border.clone(),
        };
    }

    fn resolve_theme_fonts(&self, theme: &Theme) -> Result<Option<Vec<Font>>, Error> {
        let Some(sources) = &theme.fonts else {
            return Ok(None);
        };
        let limits = &self.factory.config.limits;
        let mut fonts = Vec::with_capacity(sources.len());
        for source in sources {
            if let Some(font) = source.resolve(limits)? {
                fonts.push(font);
            }
        }
        Ok(Some(fonts))
    }

    fn rebuild_initials(&mut self) {
        let options = InitialsOptions::new(self.chars)
            .uppercase(self.uppercase)
            .ascii(self.ascii)
            .rtl(self.rtl);
        self.initials = self.factory.generator.make(&self.name, &options);
    }
}

/// PHP `getRandomElement`: the sum of the name's UTF-8 bytes modulo the list length. PHP draws a
/// random `A`–`Z` for an empty name; this port uses `0`, so an empty name always picks the first
/// entry.
fn pick_element<'a, T>(name: &str, items: &'a [T]) -> Option<&'a T> {
    if items.is_empty() {
        return None;
    }
    let sum: usize = name.bytes().map(usize::from).sum();
    Some(&items[sum % items.len()])
}

fn upsert_name(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|n| n == name) {
        names.push(name.to_owned());
    }
}

fn upsert(entries: &mut Vec<(String, Vec<Font>)>, name: &str, fonts: Vec<Font>) {
    for (key, existing) in entries.iter_mut() {
        if key == name {
            *existing = fonts;
            return;
        }
    }
    entries.push((name.to_owned(), fonts));
}
