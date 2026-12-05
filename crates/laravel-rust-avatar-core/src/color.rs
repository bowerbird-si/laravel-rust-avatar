//! Validated paint color preserving original spelling for SVG and RGBA for raster rendering.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, truncate_for_error};

#[derive(Clone, Debug)]
enum Spelling {
    Inline { buf: [u8; 9], len: u8 },
    Heap(Box<str>),
}

impl Spelling {
    const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let buf = [
            b'#',
            HEX[(r >> 4) as usize],
            HEX[(r & 0x0f) as usize],
            HEX[(g >> 4) as usize],
            HEX[(g & 0x0f) as usize],
            HEX[(b >> 4) as usize],
            HEX[(b & 0x0f) as usize],
            0,
            0,
        ];
        Self::Inline { buf, len: 7 }
    }

    const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let buf = [
            b'#',
            HEX[(r >> 4) as usize],
            HEX[(r & 0x0f) as usize],
            HEX[(g >> 4) as usize],
            HEX[(g & 0x0f) as usize],
            HEX[(b >> 4) as usize],
            HEX[(b & 0x0f) as usize],
            HEX[(a >> 4) as usize],
            HEX[(a & 0x0f) as usize],
        ];
        Self::Inline { buf, len: 9 }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Inline { buf, len } => {
                // Inline buffers contain only ASCII hex digits and '#'.
                std::str::from_utf8(&buf[..usize::from(*len)]).unwrap_or("#000000")
            }
            Self::Heap(s) => s,
        }
    }
}

/// A validated paint value.
///
/// Keeps the original spelling for SVG output (so `#FFFFFF`, `#fff`, and `white` round-trip
/// identically to PHP `laravolt/avatar`) and stores parsed RGBA channels for raster rendering.
///
/// Accepts `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (`#` optional), `rgb(...)`, `rgba(...)`,
/// standard CSS named colors, and `transparent`. Rejects everything else so quotes, `;`, `<`,
/// or `url(...)` references can never enter SVG output.
#[derive(Clone, Debug)]
pub struct Color {
    spelling: Spelling,
    rgba: [u8; 4],
}

impl PartialEq for Color {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str() && self.rgba == other.rgba
    }
}

impl Eq for Color {}

impl Hash for Color {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
        self.rgba.hash(state);
    }
}

impl Color {
    /// Creates an opaque RGB color formatted as lowercase `#rrggbb`.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            spelling: Spelling::from_rgb(r, g, b),
            rgba: [r, g, b, 255],
        }
    }

    /// Creates an RGBA color formatted as lowercase `#rrggbbaa`.
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            spelling: Spelling::from_rgba(r, g, b, a),
            rgba: [r, g, b, a],
        }
    }

    /// Parses a color string while preserving its original spelling for SVG output.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidColor`] when the input is not a valid hex, `rgb()`, `rgba()`,
    /// or CSS named color.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let trimmed = input.trim();
        if trimmed.is_empty() || trimmed.len() > 64 {
            return Err(Error::InvalidColor(truncate_for_error(input)));
        }
        if trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || matches!(b, b'"' | b'\'' | b'<' | b'>' | b';' | b'&'))
        {
            return Err(Error::InvalidColor(truncate_for_error(input)));
        }

        let rgba = parse_rgba(trimmed).ok_or_else(|| Error::InvalidColor(truncate_for_error(input)))?;

        Ok(Self {
            spelling: Spelling::Heap(trimmed.into()),
            rgba,
        })
    }

    /// Returns the original validated spelling (for example, `#f44336` or `white`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.spelling.as_str()
    }

    /// Returns the parsed `[r, g, b, a]` channels (0–255).
    #[must_use]
    pub const fn to_rgba(&self) -> [u8; 4] {
        self.rgba
    }

    pub(crate) fn from_known(spelling: &str, rgba: [u8; 4]) -> Self {
        Self {
            spelling: Spelling::Heap(spelling.into()),
            rgba,
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Color {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<&str> for Color {
    type Error = Error;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl TryFrom<String> for Color {
    type Error = Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

fn parse_rgba(s: &str) -> Option<[u8; 4]> {
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(rgba) = named_css_color(&lower) {
        return Some(rgba);
    }
    if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
        return parse_rgb_func(&lower);
    }
    // Optional '#' hex (only 3, 4, 6, or 8 hex digits)
    if matches!(s.len(), 3 | 4 | 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return parse_hex(s);
    }
    None
}

fn parse_hex(hex: &str) -> Option<[u8; 4]> {
    let b = hex.as_bytes();
    match b.len() {
        3 => {
            let r = hex_digit(b[0])?;
            let g = hex_digit(b[1])?;
            let bl = hex_digit(b[2])?;
            Some([r * 17, g * 17, bl * 17, 255])
        }
        4 => {
            let r = hex_digit(b[0])?;
            let g = hex_digit(b[1])?;
            let bl = hex_digit(b[2])?;
            let a = hex_digit(b[3])?;
            Some([r * 17, g * 17, bl * 17, a * 17])
        }
        6 => Some([
            hex_pair(b[0], b[1])?,
            hex_pair(b[2], b[3])?,
            hex_pair(b[4], b[5])?,
            255,
        ]),
        8 => Some([
            hex_pair(b[0], b[1])?,
            hex_pair(b[2], b[3])?,
            hex_pair(b[4], b[5])?,
            hex_pair(b[6], b[7])?,
        ]),
        _ => None,
    }
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_pair(hi: u8, lo: u8) -> Option<u8> {
    Some((hex_digit(hi)? << 4) | hex_digit(lo)?)
}

fn parse_rgb_func(lower: &str) -> Option<[u8; 4]> {
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?
        .trim();
    if inner.contains('(') || inner.contains(')') {
        return None;
    }

    let (rgb_part, alpha_part) = if let Some((left, right)) = inner.split_once('/') {
        (left.trim(), Some(right.trim()))
    } else {
        (inner, None)
    };

    let parts: Vec<&str> = if rgb_part.contains(',') {
        rgb_part.split(',').map(str::trim).collect()
    } else {
        rgb_part.split_whitespace().collect()
    };

    match (parts.len(), alpha_part) {
        (3, None) => Some([
            parse_channel(parts[0])?,
            parse_channel(parts[1])?,
            parse_channel(parts[2])?,
            255,
        ]),
        (3, Some(a)) => Some([
            parse_channel(parts[0])?,
            parse_channel(parts[1])?,
            parse_channel(parts[2])?,
            parse_alpha(a)?,
        ]),
        (4, None) => Some([
            parse_channel(parts[0])?,
            parse_channel(parts[1])?,
            parse_channel(parts[2])?,
            parse_alpha(parts[3])?,
        ]),
        _ => None,
    }
}

fn parse_channel(s: &str) -> Option<u8> {
    if let Some(pct) = s.strip_suffix('%') {
        let v: f64 = pct.parse().ok()?;
        if !v.is_finite() || !(0.0..=100.0).contains(&v) {
            return None;
        }
        return Some((v * 2.55).round().clamp(0.0, 255.0) as u8);
    }
    let v: f64 = s.parse().ok()?;
    if !v.is_finite() || !(0.0..=255.0).contains(&v) {
        return None;
    }
    Some(v.round().clamp(0.0, 255.0) as u8)
}

fn parse_alpha(s: &str) -> Option<u8> {
    if let Some(pct) = s.strip_suffix('%') {
        let v: f64 = pct.parse().ok()?;
        if !v.is_finite() || !(0.0..=100.0).contains(&v) {
            return None;
        }
        return Some((v * 2.55).round().clamp(0.0, 255.0) as u8);
    }
    let v: f64 = s.parse().ok()?;
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return None;
    }
    Some((v * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn named_css_color(name: &str) -> Option<[u8; 4]> {
    let rgb = match name {
        "transparent" => return Some([0, 0, 0, 0]),
        "aliceblue" => [240, 248, 255],
        "antiquewhite" => [250, 235, 215],
        "aqua" | "cyan" => [0, 255, 255],
        "aquamarine" => [127, 255, 212],
        "azure" => [240, 255, 255],
        "beige" => [245, 245, 220],
        "bisque" => [255, 228, 196],
        "black" => [0, 0, 0],
        "blanchedalmond" => [255, 235, 205],
        "blue" => [0, 0, 255],
        "blueviolet" => [138, 43, 226],
        "brown" => [165, 42, 42],
        "burlywood" => [222, 184, 135],
        "cadetblue" => [95, 158, 160],
        "chartreuse" => [127, 255, 0],
        "chocolate" => [210, 105, 30],
        "coral" => [255, 127, 80],
        "cornflowerblue" => [100, 149, 237],
        "cornsilk" => [255, 248, 220],
        "crimson" => [220, 20, 60],
        "darkblue" => [0, 0, 139],
        "darkcyan" => [0, 139, 139],
        "darkgoldenrod" => [184, 134, 11],
        "darkgray" | "darkgrey" => [169, 169, 169],
        "darkgreen" => [0, 100, 0],
        "darkkhaki" => [189, 183, 107],
        "darkmagenta" => [139, 0, 139],
        "darkolivegreen" => [85, 107, 47],
        "darkorange" => [255, 140, 0],
        "darkorchid" => [153, 50, 204],
        "darkred" => [139, 0, 0],
        "darksalmon" => [233, 150, 122],
        "darkseagreen" => [143, 188, 143],
        "darkslateblue" => [72, 61, 139],
        "darkslategray" | "darkslategrey" => [47, 79, 79],
        "darkturquoise" => [0, 206, 209],
        "darkviolet" => [148, 0, 211],
        "deeppink" => [255, 20, 147],
        "deepskyblue" => [0, 191, 255],
        "dimgray" | "dimgrey" => [105, 105, 105],
        "dodgerblue" => [30, 144, 255],
        "firebrick" => [178, 34, 34],
        "floralwhite" => [255, 250, 240],
        "forestgreen" => [34, 139, 34],
        "fuchsia" | "magenta" => [255, 0, 255],
        "gainsboro" => [220, 220, 220],
        "ghostwhite" => [248, 248, 255],
        "gold" => [255, 215, 0],
        "goldenrod" => [218, 165, 32],
        "gray" | "grey" => [128, 128, 128],
        "green" => [0, 128, 0],
        "greenyellow" => [173, 255, 47],
        "honeydew" => [240, 255, 240],
        "hotpink" => [255, 105, 180],
        "indianred" => [205, 92, 92],
        "indigo" => [75, 0, 130],
        "ivory" => [255, 255, 240],
        "khaki" => [240, 230, 140],
        "lavender" => [230, 230, 250],
        "lavenderblush" => [255, 240, 245],
        "lawngreen" => [124, 252, 0],
        "lemonchiffon" => [255, 250, 205],
        "lightblue" => [173, 216, 230],
        "lightcoral" => [240, 128, 128],
        "lightcyan" => [224, 255, 255],
        "lightgoldenrodyellow" => [250, 250, 210],
        "lightgray" | "lightgrey" => [211, 211, 211],
        "lightgreen" => [144, 238, 144],
        "lightpink" => [255, 182, 193],
        "lightsalmon" => [255, 160, 122],
        "lightseagreen" => [32, 178, 170],
        "lightskyblue" => [135, 206, 250],
        "lightslategray" | "lightslategrey" => [119, 136, 153],
        "lightsteelblue" => [176, 196, 222],
        "lightyellow" => [255, 255, 224],
        "lime" => [0, 255, 0],
        "limegreen" => [50, 205, 50],
        "linen" => [250, 240, 230],
        "maroon" => [128, 0, 0],
        "mediumaquamarine" => [102, 205, 170],
        "mediumblue" => [0, 0, 205],
        "mediumorchid" => [186, 85, 211],
        "mediumpurple" => [147, 112, 219],
        "mediumseagreen" => [60, 179, 113],
        "mediumslateblue" => [123, 104, 238],
        "mediumspringgreen" => [0, 250, 154],
        "mediumturquoise" => [72, 209, 204],
        "mediumvioletred" => [199, 21, 133],
        "midnightblue" => [25, 25, 112],
        "mintcream" => [245, 255, 250],
        "mistyrose" => [255, 228, 225],
        "moccasin" => [255, 228, 181],
        "navajowhite" => [255, 222, 173],
        "navy" => [0, 0, 128],
        "oldlace" => [253, 245, 230],
        "olive" => [128, 128, 0],
        "olivedrab" => [107, 142, 35],
        "orange" => [255, 165, 0],
        "orangered" => [255, 69, 0],
        "orchid" => [218, 112, 214],
        "palegoldenrod" => [238, 232, 170],
        "palegreen" => [152, 251, 152],
        "paleturquoise" => [175, 238, 238],
        "palevioletred" => [219, 112, 147],
        "papayawhip" => [255, 239, 213],
        "peachpuff" => [255, 218, 185],
        "peru" => [205, 133, 63],
        "pink" => [255, 192, 203],
        "plum" => [221, 160, 221],
        "powderblue" => [176, 224, 230],
        "purple" => [128, 0, 128],
        "rebeccapurple" => [102, 51, 153],
        "red" => [255, 0, 0],
        "rosybrown" => [188, 143, 143],
        "royalblue" => [65, 105, 225],
        "saddlebrown" => [139, 69, 19],
        "salmon" => [250, 128, 114],
        "sandybrown" => [244, 164, 96],
        "seagreen" => [46, 139, 87],
        "seashell" => [255, 245, 238],
        "sienna" => [160, 82, 45],
        "silver" => [192, 192, 192],
        "skyblue" => [135, 206, 235],
        "slateblue" => [106, 90, 205],
        "slategray" | "slategrey" => [112, 128, 144],
        "snow" => [255, 250, 250],
        "springgreen" => [0, 255, 127],
        "steelblue" => [70, 130, 180],
        "tan" => [210, 180, 140],
        "teal" => [0, 128, 128],
        "thistle" => [216, 191, 216],
        "tomato" => [255, 99, 71],
        "turquoise" => [64, 224, 208],
        "violet" => [238, 130, 238],
        "wheat" => [245, 222, 179],
        "white" => [255, 255, 255],
        "whitesmoke" => [245, 245, 245],
        "yellow" => [255, 255, 0],
        "yellowgreen" => [154, 205, 50],
        _ => return None,
    };
    Some([rgb[0], rgb[1], rgb[2], 255])
}
