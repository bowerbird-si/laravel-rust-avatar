//! Configuration, themes, borders, shapes, cache settings, and resource limits.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::color::Color;
use crate::error::{Error, Limit, truncate_for_error};
use crate::font::FontSource;

/// Avatar geometry shape.
///
/// PHP equivalent: `shape` (`'circle'` or `'square'`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Shape {
    /// Circular avatar (`<circle>` in SVG).
    #[default]
    Circle,
    /// Square/rectangular avatar (`<rect>` in SVG, supports `border.radius`).
    Square,
}

impl Shape {
    /// Returns the lowercase PHP name (`"circle"` or `"square"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Square => "square",
        }
    }
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Shape {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "circle" => Ok(Self::Circle),
            "square" => Ok(Self::Square),
            _ => Err(Error::InvalidShape(truncate_for_error(s))),
        }
    }
}

impl Serialize for Shape {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Shape {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_str(&s).map_err(serde::de::Error::custom)
    }
}

/// Border stroke color selection.
///
/// PHP equivalent: `border.color` (`'foreground'`, `'background'`, or any valid color).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BorderColor {
    /// Uses the avatar's resolved foreground color.
    Foreground,
    /// Uses the avatar's resolved background color.
    Background,
    /// Uses an explicit validated [`Color`].
    Color(Color),
}

impl BorderColor {
    /// Resolves this border color against the avatar's foreground and background colors.
    #[must_use]
    pub fn resolve<'a>(&'a self, foreground: &'a Color, background: &'a Color) -> &'a Color {
        match self {
            Self::Foreground => foreground,
            Self::Background => background,
            Self::Color(c) => c,
        }
    }

    /// What colors the border: `foreground`, `background`, or an explicit color's own text.
    #[must_use]
    pub fn identity(&self) -> &str {
        match self {
            Self::Foreground => "foreground",
            Self::Background => "background",
            Self::Color(color) => color.as_str(),
        }
    }
}

impl From<Color> for BorderColor {
    fn from(color: Color) -> Self {
        Self::Color(color)
    }
}

impl FromStr for BorderColor {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed == "foreground" {
            return Ok(Self::Foreground);
        }
        if trimmed == "background" {
            return Ok(Self::Background);
        }
        Color::parse(trimmed).map(Self::Color)
    }
}

impl fmt::Display for BorderColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Foreground => f.write_str("foreground"),
            Self::Background => f.write_str("background"),
            Self::Color(c) => f.write_str(c.as_str()),
        }
    }
}

impl Serialize for BorderColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for BorderColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_str(&s).map_err(serde::de::Error::custom)
    }
}

/// Border styling for an avatar.
///
/// PHP equivalent: `config['border']` (`size`, `color`, `radius`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    /// Border stroke width in pixels (`0` draws no border).
    pub size: u32,
    /// Border color (`foreground`, `background`, or an explicit [`Color`]).
    pub color: BorderColor,
    /// SVG rectangle corner radius (`rx`, an integer like PHP's `int $borderRadius`); ignored by
    /// circle shape and the raster renderer.
    pub radius: u32,
}

impl Border {
    /// Creates a border with `radius = 0`.
    #[must_use]
    pub fn new(size: u32, color: impl Into<BorderColor>) -> Self {
        Self {
            size,
            color: color.into(),
            radius: 0,
        }
    }

    /// Sets the SVG corner radius (`rx`).
    #[must_use]
    pub const fn radius(mut self, radius: u32) -> Self {
        self.radius = radius;
        self
    }
}

/// Partial border overrides used in [`Theme`] and serde merging.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PartialBorder {
    pub size: Option<u32>,
    pub color: Option<BorderColor>,
    pub radius: Option<u32>,
}

impl PartialBorder {
    pub(crate) fn apply_onto(&self, base: &Border) -> Border {
        Border {
            size: self.size.unwrap_or(base.size),
            color: self.color.clone().unwrap_or_else(|| base.color.clone()),
            radius: self.radius.unwrap_or(base.radius),
        }
    }
}

impl Serialize for Border {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Helper<'a> {
            size: u32,
            color: &'a BorderColor,
            radius: u32,
        }
        Helper {
            size: self.size,
            color: &self.color,
            radius: self.radius,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Border {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let partial = PartialBorder::deserialize(deserializer)?;
        Ok(partial.apply_onto(&Border::new(1, BorderColor::Background)))
    }
}

/// Theme selection rule.
///
/// PHP equivalent: `config['theme']` (`'*'`, a theme name string, or an array of theme names).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeSelection {
    /// Use all registered themes (`'*'` or `['*']`), selected deterministically by name bytes.
    All,
    /// Use one or more named themes, selected deterministically by name bytes.
    Names(Vec<String>),
}

impl ThemeSelection {
    /// Empty selection (no theme applied on top of base config).
    #[must_use]
    pub const fn none() -> Self {
        Self::Names(Vec::new())
    }
}

impl From<&str> for ThemeSelection {
    fn from(s: &str) -> Self {
        if s == "*" {
            Self::All
        } else {
            Self::Names(vec![s.to_owned()])
        }
    }
}

impl From<String> for ThemeSelection {
    fn from(s: String) -> Self {
        if s == "*" { Self::All } else { Self::Names(vec![s]) }
    }
}

impl<const N: usize> From<[&str; N]> for ThemeSelection {
    fn from(arr: [&str; N]) -> Self {
        if arr.contains(&"*") {
            Self::All
        } else {
            Self::Names(arr.into_iter().map(str::to_owned).collect())
        }
    }
}

impl From<Vec<String>> for ThemeSelection {
    fn from(names: Vec<String>) -> Self {
        if names.iter().any(|s| s == "*") {
            Self::All
        } else {
            Self::Names(names)
        }
    }
}

impl Serialize for ThemeSelection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::All => serializer.serialize_str("*"),
            Self::Names(names) => names.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ThemeSelection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Null,
            One(String),
            Many(Vec<String>),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Null => Ok(Self::none()),
            Raw::One(s) => Ok(Self::from(s)),
            Raw::Many(v) => Ok(Self::from(v)),
        }
    }
}

/// A partial style overlay registered in [`Themes`].
///
/// PHP equivalent: an entry inside `config['themes']` or the argument to `Avatar::addTheme` / `applyTheme`.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct Theme {
    /// Optional shape override.
    pub shape: Option<Shape>,
    /// Optional initials length override.
    pub chars: Option<u32>,
    /// Optional background color palette override.
    pub backgrounds: Option<Vec<Color>>,
    /// Optional foreground color palette override.
    pub foregrounds: Option<Vec<Color>>,
    /// Optional font list override.
    pub fonts: Option<Vec<FontSource>>,
    /// Optional font size override.
    pub font_size: Option<f64>,
    /// Optional width override.
    pub width: Option<u32>,
    /// Optional height override.
    pub height: Option<u32>,
    /// Optional responsive SVG flag override.
    pub responsive: Option<bool>,
    /// Optional ASCII transliteration override.
    pub ascii: Option<bool>,
    /// Optional uppercase flag override.
    pub uppercase: Option<bool>,
    /// Optional RTL flag override.
    pub rtl: Option<bool>,
    /// Optional border override.
    pub border: Option<Border>,
    pub(crate) partial_border: Option<PartialBorder>,
}

/// Themes are equal when they have the same effect: a border given in full equals the same three
/// values given separately.
impl PartialEq for Theme {
    fn eq(&self, other: &Self) -> bool {
        self.shape == other.shape
            && self.chars == other.chars
            && self.backgrounds == other.backgrounds
            && self.foregrounds == other.foregrounds
            && self.fonts == other.fonts
            && self.font_size == other.font_size
            && self.width == other.width
            && self.height == other.height
            && self.responsive == other.responsive
            && self.ascii == other.ascii
            && self.uppercase == other.uppercase
            && self.rtl == other.rtl
            && self.border_parts() == other.border_parts()
    }
}

impl Theme {
    /// The border values this theme sets, each absent when the theme leaves it to the base config.
    fn border_parts(&self) -> (Option<u32>, Option<&BorderColor>, Option<u32>) {
        match (&self.border, &self.partial_border) {
            (Some(border), _) => (Some(border.size), Some(&border.color), Some(border.radius)),
            (None, Some(partial)) => (partial.size, partial.color.as_ref(), partial.radius),
            (None, None) => (None, None, None),
        }
    }

    /// Creates an empty theme with no overrides.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides `shape`.
    #[must_use]
    pub fn shape(mut self, shape: Shape) -> Self {
        self.shape = Some(shape);
        self
    }

    /// Overrides `chars`.
    #[must_use]
    pub fn chars(mut self, chars: u32) -> Self {
        self.chars = Some(chars);
        self
    }

    /// Overrides `backgrounds`.
    #[must_use]
    pub fn backgrounds(mut self, backgrounds: impl IntoIterator<Item = Color>) -> Self {
        self.backgrounds = Some(backgrounds.into_iter().collect());
        self
    }

    /// Overrides `foregrounds`.
    #[must_use]
    pub fn foregrounds(mut self, foregrounds: impl IntoIterator<Item = Color>) -> Self {
        self.foregrounds = Some(foregrounds.into_iter().collect());
        self
    }

    /// Overrides `fonts`.
    #[must_use]
    pub fn fonts(mut self, fonts: impl IntoIterator<Item = FontSource>) -> Self {
        self.fonts = Some(fonts.into_iter().collect());
        self
    }

    /// Overrides `font_size`.
    #[must_use]
    pub fn font_size(mut self, font_size: f64) -> Self {
        self.font_size = Some(font_size);
        self
    }

    /// Overrides `width`.
    #[must_use]
    pub fn width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    /// Overrides `height`.
    #[must_use]
    pub fn height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }

    /// Overrides `responsive`.
    #[must_use]
    pub fn responsive(mut self, responsive: bool) -> Self {
        self.responsive = Some(responsive);
        self
    }

    /// Overrides `ascii`.
    #[must_use]
    pub fn ascii(mut self, ascii: bool) -> Self {
        self.ascii = Some(ascii);
        self
    }

    /// Overrides `uppercase`.
    #[must_use]
    pub fn uppercase(mut self, uppercase: bool) -> Self {
        self.uppercase = Some(uppercase);
        self
    }

    /// Overrides `rtl`.
    #[must_use]
    pub fn rtl(mut self, rtl: bool) -> Self {
        self.rtl = Some(rtl);
        self
    }

    /// Overrides `border`.
    #[must_use]
    pub fn border(mut self, border: Border) -> Self {
        self.border = Some(border);
        self.partial_border = None;
        self
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTheme {
    shape: Option<Shape>,
    chars: Option<u32>,
    backgrounds: Option<ColorList>,
    foregrounds: Option<ColorList>,
    fonts: Option<Vec<FontSource>>,
    #[serde(alias = "fontSize")]
    font_size: Option<f64>,
    width: Option<u32>,
    height: Option<u32>,
    responsive: Option<bool>,
    ascii: Option<bool>,
    uppercase: Option<bool>,
    rtl: Option<bool>,
    border: Option<PartialBorder>,
}

/// Accepts either a JSON array of colors or a JSON object map (preserving PHP associative-array insertion order).
#[derive(Clone, Debug)]
struct ColorList(Vec<Color>);

impl<'de> Deserialize<'de> for ColorList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = ColorList;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a sequence or map of color strings")
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(c) = seq.next_element::<Color>()? {
                    out.push(c);
                }
                Ok(ColorList(out))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some((_k, c)) = map.next_entry::<String, Color>()? {
                    out.push(c);
                }
                Ok(ColorList(out))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

impl Serialize for Theme {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Helper<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            shape: Option<Shape>,
            #[serde(skip_serializing_if = "Option::is_none")]
            chars: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            backgrounds: &'a Option<Vec<Color>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            foregrounds: &'a Option<Vec<Color>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            fonts: &'a Option<Vec<FontSource>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            font_size: Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            width: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            height: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            responsive: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            ascii: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            uppercase: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            rtl: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            border: &'a Option<Border>,
        }
        Helper {
            shape: self.shape,
            chars: self.chars,
            backgrounds: &self.backgrounds,
            foregrounds: &self.foregrounds,
            fonts: &self.fonts,
            font_size: self.font_size,
            width: self.width,
            height: self.height,
            responsive: self.responsive,
            ascii: self.ascii,
            uppercase: self.uppercase,
            rtl: self.rtl,
            border: &self.border,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawTheme::deserialize(deserializer)?;
        Ok(Self {
            shape: raw.shape,
            chars: raw.chars,
            backgrounds: raw.backgrounds.map(|c| c.0),
            foregrounds: raw.foregrounds.map(|c| c.0),
            fonts: raw.fonts,
            font_size: raw.font_size,
            width: raw.width,
            height: raw.height,
            responsive: raw.responsive,
            ascii: raw.ascii,
            uppercase: raw.uppercase,
            rtl: raw.rtl,
            border: None,
            partial_border: raw.border,
        })
    }
}

/// Ordered map of theme names to [`Theme`] definitions (preserves PHP associative-array insertion order).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Themes {
    entries: Vec<(String, Theme)>,
}

impl Themes {
    /// Creates an empty theme map.
    #[must_use]
    pub const fn new() -> Self {
        Self { entries: Vec::new() }
    }

    /// Inserts or replaces a theme, preserving insertion position when replacing an existing name.
    pub fn insert(&mut self, name: impl Into<String>, theme: Theme) -> Option<Theme> {
        let name = name.into();
        for (existing_name, existing_theme) in &mut self.entries {
            if existing_name == &name {
                return Some(std::mem::replace(existing_theme, theme));
            }
        }
        self.entries.push((name, theme));
        None
    }

    /// Looks up a theme by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Theme> {
        self.entries.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    /// Iterates over `(name, theme)` pairs in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Theme)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Iterates over registered theme names in insertion order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(k, _)| k.as_str())
    }

    /// Number of registered themes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no themes are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the four built-in themes from PHP `config/config.php` in exact PHP order:
    /// `grayscale-light`, `grayscale-dark`, `colorful`, and `pastel`.
    #[must_use]
    pub fn builtin() -> Self {
        let mut themes = Self::new();
        themes.insert(
            "grayscale-light",
            Theme::new()
                .backgrounds([
                    Color::from_known("#edf2f7", [0xed, 0xf2, 0xf7, 255]),
                    Color::from_known("#e2e8f0", [0xe2, 0xe8, 0xf0, 255]),
                    Color::from_known("#cbd5e0", [0xcb, 0xd5, 0xe0, 255]),
                ])
                .foregrounds([Color::from_known("#a0aec0", [0xa0, 0xae, 0xc0, 255])]),
        );
        themes.insert(
            "grayscale-dark",
            Theme::new()
                .backgrounds([
                    Color::from_known("#2d3748", [0x2d, 0x37, 0x48, 255]),
                    Color::from_known("#4a5568", [0x4a, 0x55, 0x68, 255]),
                    Color::from_known("#718096", [0x71, 0x80, 0x96, 255]),
                ])
                .foregrounds([Color::from_known("#e2e8f0", [0xe2, 0xe8, 0xf0, 255])]),
        );
        themes.insert(
            "colorful",
            Theme::new()
                .backgrounds(colorful_backgrounds())
                .foregrounds([Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255])]),
        );
        themes.insert(
            "pastel",
            Theme::new()
                .backgrounds([
                    Color::from_known("#ef9a9a", [0xef, 0x9a, 0x9a, 255]),
                    Color::from_known("#F48FB1", [0xf4, 0x8f, 0xb1, 255]),
                    Color::from_known("#CE93D8", [0xce, 0x93, 0xd8, 255]),
                    Color::from_known("#B39DDB", [0xb3, 0x9d, 0xdb, 255]),
                    Color::from_known("#9FA8DA", [0x9f, 0xa8, 0xda, 255]),
                    Color::from_known("#90CAF9", [0x90, 0xca, 0xf9, 255]),
                    Color::from_known("#81D4FA", [0x81, 0xd4, 0xfa, 255]),
                    Color::from_known("#80DEEA", [0x80, 0xde, 0xea, 255]),
                    Color::from_known("#80CBC4", [0x80, 0xcb, 0xc4, 255]),
                    Color::from_known("#A5D6A7", [0xa5, 0xd6, 0xa7, 255]),
                    Color::from_known("#E6EE9C", [0xe6, 0xee, 0x9c, 255]),
                    Color::from_known("#FFAB91", [0xff, 0xab, 0x91, 255]),
                    Color::from_known("#FFCCBC", [0xff, 0xcc, 0xbc, 255]),
                    Color::from_known("#D7CCC8", [0xd7, 0xcc, 0xc8, 255]),
                ])
                .foregrounds([Color::from_known("#FFF", [0xff, 0xff, 0xff, 255])]),
        );
        themes
    }
}

impl Serialize for Themes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (k, v) in &self.entries {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Themes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Themes;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of theme names to theme definitions")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut themes = Themes::new();
                while let Some((k, v)) = map.next_entry::<String, Theme>()? {
                    themes.insert(k, v);
                }
                Ok(themes)
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

pub(crate) fn colorful_backgrounds() -> Vec<Color> {
    vec![
        Color::from_known("#f44336", [0xf4, 0x43, 0x36, 255]),
        Color::from_known("#E91E63", [0xe9, 0x1e, 0x63, 255]),
        Color::from_known("#9C27B0", [0x9c, 0x27, 0xb0, 255]),
        Color::from_known("#673AB7", [0x67, 0x3a, 0xb7, 255]),
        Color::from_known("#3F51B5", [0x3f, 0x51, 0xb5, 255]),
        Color::from_known("#2196F3", [0x21, 0x96, 0xf3, 255]),
        Color::from_known("#03A9F4", [0x03, 0xa9, 0xf4, 255]),
        Color::from_known("#00BCD4", [0x00, 0xbc, 0xd4, 255]),
        Color::from_known("#009688", [0x00, 0x96, 0x88, 255]),
        Color::from_known("#4CAF50", [0x4c, 0xaf, 0x50, 255]),
        Color::from_known("#8BC34A", [0x8b, 0xc3, 0x4a, 255]),
        Color::from_known("#CDDC39", [0xcd, 0xdc, 0x39, 255]),
        Color::from_known("#FFC107", [0xff, 0xc1, 0x07, 255]),
        Color::from_known("#FF9800", [0xff, 0x98, 0x00, 255]),
        Color::from_known("#FF5722", [0xff, 0x57, 0x22, 255]),
    ]
}

/// Cache settings for base64 avatar rendering.
///
/// PHP equivalent: `config['cache']` (`enabled`, `key_prefix`, `duration`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheConfig {
    /// Whether caching is enabled (default `true`).
    pub enabled: bool,
    /// Prefix prepended to cache keys (default `"avatar_"`).
    pub key_prefix: String,
    /// Cache TTL. `Duration::ZERO` skips writing; PHP `null` resolves to 86,400 seconds (24 hours).
    pub duration: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            key_prefix: "avatar_".to_owned(),
            duration: Duration::from_secs(86_400),
        }
    }
}

impl CacheConfig {
    /// Sets `enabled`.
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Sets `key_prefix`.
    #[must_use]
    pub fn key_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.key_prefix = prefix.into();
        self
    }

    /// Sets `duration`.
    #[must_use]
    pub const fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }
}

impl Serialize for CacheConfig {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Helper<'a> {
            enabled: bool,
            key_prefix: &'a str,
            duration: u64,
        }
        Helper {
            enabled: self.enabled,
            key_prefix: &self.key_prefix,
            duration: self.duration.as_secs(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CacheConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            enabled: Option<bool>,
            key_prefix: Option<String>,
            // PHP: `$config['cache']['duration'] ?? 86400` turns `null` into 86400.
            duration: Option<u64>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let defaults = Self::default();
        Ok(Self {
            enabled: raw.enabled.unwrap_or(defaults.enabled),
            key_prefix: raw.key_prefix.unwrap_or(defaults.key_prefix),
            duration: raw.duration.map_or(defaults.duration, Duration::from_secs),
        })
    }
}

/// Resource bounds enforced before allocation, font parsing, rendering, and batch work.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RenderLimits {
    /// Maximum width or height in pixels (default `2048`).
    pub max_dimension: u32,
    /// Maximum total pixels `width * height` (default `4_194_304`, i.e. 2048×2048).
    pub max_pixels: u64,
    /// Maximum input name length in bytes (default `16_384`).
    pub max_name_bytes: usize,
    /// Maximum font file size in bytes (default `16_777_216`, 16 MiB).
    pub max_font_bytes: usize,
    /// Maximum number of variations in a single sprite sheet (default `64`).
    pub max_sprite_variations: usize,
    /// Maximum number of names in a single batch export (default `1000`).
    pub max_batch_size: usize,
    /// Maximum font size in pixels (default `1024`). A glyph is rasterized whole before it is
    /// clipped to the image, so this bounds what one glyph can take.
    pub max_font_size: u32,
    /// Maximum number of initials (default `16`). Each one is a glyph to rasterize.
    pub max_chars: u32,
    /// Maximum number of Gravatar parameters (default `32`), the width's `s` included. They are
    /// sorted, which is work that grows with the square of the count.
    pub max_gravatar_params: usize,
    /// Maximum bytes in the keys and values of the Gravatar parameters together (default
    /// `4096`), the width's `s` included.
    pub max_gravatar_bytes: usize,
}

impl Default for RenderLimits {
    fn default() -> Self {
        Self {
            max_dimension: 2048,
            max_pixels: 4_194_304,
            max_name_bytes: 16 * 1024,
            max_font_bytes: 16 * 1024 * 1024,
            max_sprite_variations: 64,
            max_batch_size: 1000,
            max_font_size: 1024,
            max_chars: 16,
            max_gravatar_params: 32,
            max_gravatar_bytes: 4096,
        }
    }
}

impl RenderLimits {
    /// Lowers or raises the maximum width and height in pixels.
    #[must_use]
    pub const fn max_dimension(mut self, max_dimension: u32) -> Self {
        self.max_dimension = max_dimension;
        self
    }

    /// Lowers or raises the maximum total pixel count.
    #[must_use]
    pub const fn max_pixels(mut self, max_pixels: u64) -> Self {
        self.max_pixels = max_pixels;
        self
    }

    /// Lowers or raises the maximum name length in bytes.
    #[must_use]
    pub const fn max_name_bytes(mut self, max_name_bytes: usize) -> Self {
        self.max_name_bytes = max_name_bytes;
        self
    }

    /// Lowers or raises the maximum font file size in bytes.
    #[must_use]
    pub const fn max_font_bytes(mut self, max_font_bytes: usize) -> Self {
        self.max_font_bytes = max_font_bytes;
        self
    }

    /// Lowers or raises the maximum number of sprite sheet variations.
    #[must_use]
    pub const fn max_sprite_variations(mut self, max_sprite_variations: usize) -> Self {
        self.max_sprite_variations = max_sprite_variations;
        self
    }

    /// Lowers or raises the maximum batch size.
    #[must_use]
    pub const fn max_batch_size(mut self, max_batch_size: usize) -> Self {
        self.max_batch_size = max_batch_size;
        self
    }

    /// Lowers or raises the maximum font size in pixels.
    #[must_use]
    pub const fn max_font_size(mut self, max_font_size: u32) -> Self {
        self.max_font_size = max_font_size;
        self
    }

    /// Lowers or raises the maximum number of initials.
    #[must_use]
    pub const fn max_chars(mut self, max_chars: u32) -> Self {
        self.max_chars = max_chars;
        self
    }

    /// Lowers or raises the maximum number of Gravatar parameters.
    #[must_use]
    pub const fn max_gravatar_params(mut self, max_gravatar_params: usize) -> Self {
        self.max_gravatar_params = max_gravatar_params;
        self
    }

    /// Lowers or raises the maximum bytes in the Gravatar keys and values.
    #[must_use]
    pub const fn max_gravatar_bytes(mut self, max_gravatar_bytes: usize) -> Self {
        self.max_gravatar_bytes = max_gravatar_bytes;
        self
    }

    /// Validates `width`, `height`, and total pixel count against these limits.
    pub(crate) fn check_dimensions(&self, width: u32, height: u32) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Err(Error::Config(format!(
                "dimensions must be positive, got {width}x{height}"
            )));
        }
        if width > self.max_dimension {
            return Err(Error::LimitExceeded {
                limit: Limit::Dimension,
                actual: u64::from(width),
                max: u64::from(self.max_dimension),
            });
        }
        if height > self.max_dimension {
            return Err(Error::LimitExceeded {
                limit: Limit::Dimension,
                actual: u64::from(height),
                max: u64::from(self.max_dimension),
            });
        }
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        if pixels > self.max_pixels {
            return Err(Error::LimitExceeded {
                limit: Limit::Pixels,
                actual: pixels,
                max: self.max_pixels,
            });
        }
        Ok(())
    }

    /// Validates `name` length in bytes.
    pub(crate) fn check_name(&self, name: &str) -> Result<(), Error> {
        if name.len() > self.max_name_bytes {
            return Err(Error::LimitExceeded {
                limit: Limit::NameBytes,
                actual: name.len() as u64,
                max: self.max_name_bytes as u64,
            });
        }
        Ok(())
    }

    /// Validates `font_size` and the number of initials that are drawn.
    pub(crate) fn check_text(&self, font_size: f64, chars: usize) -> Result<(), Error> {
        if !font_size.is_finite() || font_size < 0.0 {
            return Err(Error::Config(format!(
                "font_size must be finite and non-negative, got {font_size}"
            )));
        }
        if font_size > f64::from(self.max_font_size) {
            return Err(Error::LimitExceeded {
                limit: Limit::FontSize,
                actual: font_size as u64,
                max: u64::from(self.max_font_size),
            });
        }
        if chars as u64 > u64::from(self.max_chars) {
            return Err(Error::LimitExceeded {
                limit: Limit::Chars,
                actual: chars as u64,
                max: u64::from(self.max_chars),
            });
        }
        Ok(())
    }
}

/// Top-level avatar configuration.
///
/// Choose [`AvatarConfig::laravel_defaults`] (matches PHP `config/config.php`) or
/// [`AvatarConfig::standalone_defaults`] (matches standalone `new Avatar()`).
/// There is intentionally no `Default` impl because PHP ships two distinct default profiles.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarConfig {
    /// Image shape (`circle` or `square`).
    pub shape: Shape,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Responsive SVG mode (omits `width` and `height` attributes on `<svg>`).
    pub responsive: bool,
    /// Number of characters used as initials.
    pub chars: u32,
    /// Text font size.
    pub font_size: f64,
    /// Optional SVG `font-family` attribute.
    pub font_family: Option<String>,
    /// Whether to transliterate non-ASCII characters via `voku/portable-ascii`.
    pub ascii: bool,
    /// Whether to uppercase initials.
    pub uppercase: bool,
    /// Whether to reverse initials codepoints for RTL display.
    pub rtl: bool,
    /// Candidate fonts selected deterministically by name bytes.
    pub fonts: Vec<FontSource>,
    /// Candidate foreground colors selected deterministically by name bytes.
    pub foregrounds: Vec<Color>,
    /// Candidate background colors selected deterministically by name bytes.
    pub backgrounds: Vec<Color>,
    /// Border configuration.
    pub border: Border,
    /// Active theme selection (`'*'` or list of theme names).
    pub theme: ThemeSelection,
    /// Named theme registry.
    pub themes: Themes,
    /// Base64 cache configuration.
    pub cache: CacheConfig,
    /// Resource bounds for rendering and batching.
    pub limits: RenderLimits,
}

impl AvatarConfig {
    /// Configuration matching PHP `config/config.php` (`border.color = background`,
    /// `theme = ['colorful']`, all four built-in themes, and bundled Apache-2.0 `OpenSans-Bold.ttf`).
    ///
    /// Note: upstream `config/config.php` also lists proprietary `rockwell.ttf`, which is never bundled.
    #[must_use]
    pub fn laravel_defaults() -> Self {
        Self {
            shape: Shape::Circle,
            width: 100,
            height: 100,
            responsive: false,
            chars: 2,
            font_size: 48.0,
            font_family: None,
            ascii: false,
            uppercase: false,
            rtl: false,
            fonts: vec![FontSource::Bundled],
            foregrounds: vec![Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255])],
            backgrounds: colorful_backgrounds(),
            border: Border::new(1, BorderColor::Background),
            theme: ThemeSelection::Names(vec!["colorful".to_owned()]),
            themes: Themes::builtin(),
            cache: CacheConfig::default(),
            limits: RenderLimits::default(),
        }
    }

    /// Configuration matching standalone PHP `new Avatar()` (`border.color = foreground`,
    /// `#CCCCCC` background, `#FFFFFF` foreground, no themes registered).
    #[must_use]
    pub fn standalone_defaults() -> Self {
        Self {
            shape: Shape::Circle,
            width: 100,
            height: 100,
            responsive: false,
            chars: 2,
            font_size: 48.0,
            font_family: None,
            ascii: false,
            uppercase: false,
            rtl: false,
            fonts: vec![FontSource::Bundled],
            foregrounds: vec![Color::from_known("#FFFFFF", [0xff, 0xff, 0xff, 255])],
            backgrounds: vec![Color::from_known("#CCCCCC", [0xcc, 0xcc, 0xcc, 255])],
            border: Border::new(1, BorderColor::Foreground),
            theme: ThemeSelection::none(),
            themes: Themes::new(),
            cache: CacheConfig::default(),
            limits: RenderLimits::default(),
        }
    }

    /// Sets `shape`.
    #[must_use]
    pub fn shape(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets `width` and optionally `height` (when `height` is `None` or `Some(0)`, uses `width`).
    #[must_use]
    pub fn dimension(mut self, width: u32, height: impl Into<Option<u32>>) -> Self {
        let h = match height.into() {
            Some(0) | None => width,
            Some(v) => v,
        };
        self.width = width;
        self.height = h;
        self
    }

    /// Sets `width`.
    #[must_use]
    pub fn width(mut self, width: u32) -> Self {
        self.width = width;
        self
    }

    /// Sets `height`.
    #[must_use]
    pub fn height(mut self, height: u32) -> Self {
        self.height = height;
        self
    }

    /// Sets `responsive`.
    #[must_use]
    pub fn responsive(mut self, responsive: bool) -> Self {
        self.responsive = responsive;
        self
    }

    /// Sets `chars`.
    #[must_use]
    pub fn chars(mut self, chars: u32) -> Self {
        self.chars = chars;
        self
    }

    /// Sets `font_size`.
    #[must_use]
    pub fn font_size(mut self, font_size: f64) -> Self {
        self.font_size = font_size;
        self
    }

    /// Sets `font_family`.
    #[must_use]
    pub fn font_family(mut self, font_family: impl Into<String>) -> Self {
        self.font_family = Some(font_family.into());
        self
    }

    /// Sets `ascii`.
    #[must_use]
    pub fn ascii(mut self, ascii: bool) -> Self {
        self.ascii = ascii;
        self
    }

    /// Sets `uppercase`.
    #[must_use]
    pub fn uppercase(mut self, uppercase: bool) -> Self {
        self.uppercase = uppercase;
        self
    }

    /// Sets `rtl`.
    #[must_use]
    pub fn rtl(mut self, rtl: bool) -> Self {
        self.rtl = rtl;
        self
    }

    /// Sets `fonts`.
    #[must_use]
    pub fn fonts(mut self, fonts: impl IntoIterator<Item = FontSource>) -> Self {
        self.fonts = fonts.into_iter().collect();
        self
    }

    /// Sets `foregrounds`.
    #[must_use]
    pub fn foregrounds(mut self, foregrounds: impl IntoIterator<Item = Color>) -> Self {
        self.foregrounds = foregrounds.into_iter().collect();
        self
    }

    /// Sets `backgrounds`.
    #[must_use]
    pub fn backgrounds(mut self, backgrounds: impl IntoIterator<Item = Color>) -> Self {
        self.backgrounds = backgrounds.into_iter().collect();
        self
    }

    /// Sets `border`.
    #[must_use]
    pub fn border(mut self, border: Border) -> Self {
        self.border = border;
        self
    }

    /// Sets `theme`.
    #[must_use]
    pub fn theme(mut self, theme: impl Into<ThemeSelection>) -> Self {
        self.theme = theme.into();
        self
    }

    /// Registers a named theme. PHP equivalent: `Avatar::addTheme`.
    #[doc(alias = "addTheme")]
    #[must_use]
    pub fn add_theme(mut self, name: impl Into<String>, theme: Theme) -> Self {
        self.themes.insert(name, theme);
        self
    }

    /// Sets `cache`.
    #[must_use]
    pub fn cache(mut self, cache: CacheConfig) -> Self {
        self.cache = cache;
        self
    }

    /// Sets `limits`.
    #[must_use]
    pub fn limits(mut self, limits: RenderLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Validates dimensions, font size, and theme overrides against [`RenderLimits`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] or [`Error::LimitExceeded`] if any value is invalid.
    pub fn validate(&self) -> Result<(), Error> {
        self.limits.check_dimensions(self.width, self.height)?;
        if !self.font_size.is_finite() || self.font_size < 0.0 {
            return Err(Error::Config(format!(
                "font_size must be finite and non-negative, got {}",
                self.font_size
            )));
        }
        for (name, theme) in self.themes.iter() {
            let w = theme.width.unwrap_or(self.width);
            let h = theme.height.unwrap_or(self.height);
            self.limits
                .check_dimensions(w, h)
                .map_err(|e| Error::Config(format!("theme `{name}` has invalid dimensions: {e}")))?;
            if let Some(fs) = theme.font_size
                && (!fs.is_finite() || fs < 0.0)
            {
                return Err(Error::Config(format!(
                    "theme `{name}` has invalid font_size {fs}"
                )));
            }
        }
        Ok(())
    }
}

impl Serialize for AvatarConfig {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Helper<'a> {
            shape: Shape,
            width: u32,
            height: u32,
            responsive: bool,
            chars: u32,
            font_size: f64,
            #[serde(skip_serializing_if = "Option::is_none")]
            font_family: &'a Option<String>,
            ascii: bool,
            uppercase: bool,
            rtl: bool,
            fonts: &'a [FontSource],
            foregrounds: &'a [Color],
            backgrounds: &'a [Color],
            border: &'a Border,
            theme: &'a ThemeSelection,
            themes: &'a Themes,
            cache: &'a CacheConfig,
            limits: &'a RenderLimits,
        }
        Helper {
            shape: self.shape,
            width: self.width,
            height: self.height,
            responsive: self.responsive,
            chars: self.chars,
            font_size: self.font_size,
            font_family: &self.font_family,
            ascii: self.ascii,
            uppercase: self.uppercase,
            rtl: self.rtl,
            fonts: &self.fonts,
            foregrounds: &self.foregrounds,
            backgrounds: &self.backgrounds,
            border: &self.border,
            theme: &self.theme,
            themes: &self.themes,
            cache: &self.cache,
            limits: &self.limits,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AvatarConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            // Accepted and ignored for PHP config compatibility (`avatar.config.driver`, diverged).
            #[serde(default)]
            driver: Option<String>,
            // Only the PHP default generator class name is accepted via config data.
            #[serde(default)]
            generator: Option<String>,
            shape: Option<Shape>,
            width: Option<u32>,
            height: Option<u32>,
            responsive: Option<bool>,
            chars: Option<u32>,
            #[serde(alias = "fontSize")]
            font_size: Option<f64>,
            #[serde(alias = "fontFamily")]
            font_family: Option<String>,
            ascii: Option<bool>,
            uppercase: Option<bool>,
            rtl: Option<bool>,
            fonts: Option<Vec<FontSource>>,
            foregrounds: Option<ColorList>,
            backgrounds: Option<ColorList>,
            border: Option<PartialBorder>,
            theme: Option<ThemeSelection>,
            themes: Option<Themes>,
            cache: Option<CacheConfig>,
            limits: Option<RenderLimits>,
        }

        let raw = Raw::deserialize(deserializer)?;
        let _ = raw.driver;
        if let Some(gen_name) = raw.generator {
            let trimmed = gen_name.trim_start_matches('\\');
            if trimmed != "Laravolt\\Avatar\\Generator\\DefaultGenerator" {
                return Err(serde::de::Error::custom(format!(
                    "custom generator `{gen_name}` cannot be instantiated from config; register it with AvatarFactory::with_generator or AvatarServiceProvider::generator"
                )));
            }
        }

        let mut cfg = Self::laravel_defaults();
        if let Some(v) = raw.shape {
            cfg.shape = v;
        }
        if let Some(v) = raw.width {
            cfg.width = v;
        }
        if let Some(v) = raw.height {
            cfg.height = v;
        }
        if let Some(v) = raw.responsive {
            cfg.responsive = v;
        }
        if let Some(v) = raw.chars {
            cfg.chars = v;
        }
        if let Some(v) = raw.font_size {
            cfg.font_size = v;
        }
        if let Some(v) = raw.font_family {
            cfg.font_family = Some(v);
        }
        if let Some(v) = raw.ascii {
            cfg.ascii = v;
        }
        if let Some(v) = raw.uppercase {
            cfg.uppercase = v;
        }
        if let Some(v) = raw.rtl {
            cfg.rtl = v;
        }
        if let Some(v) = raw.fonts {
            cfg.fonts = v;
        }
        if let Some(v) = raw.foregrounds {
            cfg.foregrounds = v.0;
        }
        if let Some(v) = raw.backgrounds {
            cfg.backgrounds = v.0;
        }
        if let Some(partial) = raw.border {
            cfg.border = partial.apply_onto(&cfg.border);
        }
        if let Some(v) = raw.theme {
            cfg.theme = v;
        }
        if let Some(v) = raw.themes {
            cfg.themes = v;
        }
        if let Some(v) = raw.cache {
            cfg.cache = v;
        }
        if let Some(v) = raw.limits {
            cfg.limits = v;
        }
        Ok(cfg)
    }
}
