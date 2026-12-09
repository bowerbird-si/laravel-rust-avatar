//! Pure-Rust raster avatar renderer, encoders (PNG/JPEG/WebP), blur placeholder, watermark, and sprite sheet.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use ab_glyph::{Font as AbFont, FontArc, PxScale, ScaleFont, point};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ColorType, ImageEncoder, Rgba, RgbaImage};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::color::Color;
use crate::config::Shape;
use crate::error::{Error, truncate_for_error};
use crate::font::Font;
use crate::hd::{WatermarkOptions, calculate_watermark_position};

/// Supported raster image export formats.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// Lossless PNG (`image/png`).
    Png,
    /// Baseline JPEG (`image/jpeg`; transparent background composited onto white).
    Jpeg,
    /// Lossless WebP (`image/webp`, `image` 0.25 encoder).
    Webp,
}

impl ImageFormat {
    /// All supported raster formats.
    pub const ALL: &'static [Self] = &[Self::Png, Self::Jpeg, Self::Webp];

    /// Parses a file extension (`png`, `jpg`, `jpeg`, `webp`, case-insensitive).
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    /// Returns the MIME content type (`image/png`, `image/jpeg`, or `image/webp`).
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    /// Returns the canonical lowercase file extension (`png`, `jpg`, or `webp`).
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

impl fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

impl FromStr for ImageFormat {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_extension(s).ok_or_else(|| Error::UnsupportedFormat(truncate_for_error(s)))
    }
}

impl Serialize for ImageFormat {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.extension())
    }
}

impl<'de> Deserialize<'de> for ImageFormat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_str(&s).map_err(serde::de::Error::custom)
    }
}

/// An in-memory rendered RGBA8 avatar image.
///
/// PHP equivalent: `Avatar::getImageObject()` (returned without exposing third-party image crate types).
/// To interoperate with the `image` crate, use `image::RgbaImage::from_raw(img.width(), img.height(), img.into_rgba())`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl RenderedImage {
    pub(crate) fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self { width, height, rgba }
    }

    /// Image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Row-major RGBA8 pixel buffer (`width * height * 4` bytes).
    #[must_use]
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Consumes this image and returns the row-major RGBA8 pixel buffer.
    #[must_use]
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }

    /// Encodes the image into `format` with optional `quality` (`1..=100` for JPEG).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Encode`] if image encoding fails.
    pub fn encode(&self, format: ImageFormat, quality: Option<u8>) -> Result<EncodedImage, Error> {
        let mut buf = Vec::new();
        match format {
            ImageFormat::Png => {
                let encoder = PngEncoder::new(&mut buf);
                encoder
                    .write_image(&self.rgba, self.width, self.height, ColorType::Rgba8.into())
                    .map_err(|e| Error::Encode(e.to_string()))?;
            }
            ImageFormat::Jpeg => {
                // Composite RGBA onto white matte (matching GD JPEG output for transparent corners).
                let rgb = rgba_to_white_matted_rgb(&self.rgba);
                let q = jpeg_quality(quality);
                let mut encoder = JpegEncoder::new_with_quality(&mut buf, q);
                encoder
                    .encode(&rgb, self.width, self.height, ColorType::Rgb8.into())
                    .map_err(|e| Error::Encode(e.to_string()))?;
            }
            ImageFormat::Webp => {
                let encoder = WebPEncoder::new_lossless(&mut buf);
                encoder
                    .write_image(&self.rgba, self.width, self.height, ColorType::Rgba8.into())
                    .map_err(|e| Error::Encode(e.to_string()))?;
            }
        }
        Ok(EncodedImage {
            format,
            width: self.width,
            height: self.height,
            bytes: buf,
        })
    }

    /// Encodes the image and returns a `data:<mime>;base64,...` data URI.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Encode`] if image encoding fails.
    pub fn to_data_uri(&self, format: ImageFormat) -> Result<String, Error> {
        Ok(self.encode(format, None)?.to_data_uri())
    }

    /// Applies a 3×3 gaussian blur `passes` times on straight (non-premultiplied) colors.
    ///
    /// PHP equivalent: Intervention Image's `blur($amount)`, which runs GD's gaussian blur `$amount` times.
    pub(crate) fn blur(&self, passes: u32) -> Result<Self, Error> {
        let len_ok = self.rgba.len() == (self.width as usize) * (self.height as usize) * 4;
        if !len_ok {
            return Err(Error::Encode("invalid RGBA buffer dimensions".to_owned()));
        }
        let mut current = self.rgba.clone();
        for _ in 0..passes.min(32) {
            current = gaussian_blur_pass(&current, self.width, self.height);
        }
        Ok(Self::from_rgba(self.width, self.height, current))
    }
}

/// An encoded raster image ready to write to disk, send in an HTTP response, or convert to a data URI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedImage {
    format: ImageFormat,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

impl EncodedImage {
    /// Image format.
    #[must_use]
    pub const fn format(&self) -> ImageFormat {
        self.format
    }

    /// Image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Encoded image bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consumes this encoded image and returns its bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// MIME content type (`image/png`, `image/jpeg`, `image/webp`).
    #[must_use]
    pub const fn content_type(&self) -> &'static str {
        self.format.content_type()
    }

    /// Formats as a `data:<mime>;base64,...` URI.
    #[must_use]
    pub fn to_data_uri(&self) -> String {
        let mut uri = String::with_capacity(32 + (self.bytes.len() * 4) / 3);
        uri.push_str("data:");
        uri.push_str(self.content_type());
        uri.push_str(";base64,");
        BASE64_STANDARD.encode_string(&self.bytes, &mut uri);
        uri
    }

    /// Writes the encoded bytes to `path`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Io`] on filesystem failure.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        std::fs::write(path, &self.bytes)?;
        Ok(())
    }
}

pub(crate) struct RasterParams<'a> {
    pub width: u32,
    pub height: u32,
    pub shape: Shape,
    pub background: &'a Color,
    pub foreground: &'a Color,
    pub border_size: u32,
    pub border_color: &'a Color,
    pub font: &'a Font,
    pub font_size: f64,
    pub initials: &'a str,
}

/// Intervention's GD driver draws at `round(size * 0.76)` points and GD renders points at 96 dpi,
/// so PHP's `fontSize` maps to an em of `size * 0.76 * 96 / 72` pixels.
///
/// `ab_glyph` scales a `PxScale` by the font's height (ascent minus descent) rather than by its
/// em square, so the em is converted with the font's own ratio of the two.
fn gd_scale(font: &FontArc, font_size: f32) -> PxScale {
    let em_px = font_size * 0.76 * (96.0 / 72.0);
    let height = font.height_unscaled();
    let em = font.units_per_em().unwrap_or(height);
    if height <= 0.0 || em <= 0.0 {
        return PxScale::from(em_px);
    }
    PxScale::from(em_px * height / em)
}

pub(crate) fn render_avatar(p: &RasterParams<'_>) -> Result<RenderedImage, Error> {
    let mut canvas = RgbaImage::from_pixel(p.width, p.height, Rgba([0, 0, 0, 0]));

    // A circle clips the initials to its outline; PHP draws them over the transparent canvas,
    // where an oversized font leaves glyph parts outside the circle.
    let clip_circle = match p.shape {
        Shape::Circle => {
            draw_circle(&mut canvas, p.background, p.border_color, p.border_size);
            Some((p.width as f32 / 2.0, p.height as f32 / 2.0, p.width as f32 / 2.0))
        }
        Shape::Square => {
            draw_square(&mut canvas, p.background, p.border_color, p.border_size);
            None
        }
    };

    if !p.initials.is_empty() && p.font_size > 0.0 {
        draw_centered_text(
            &mut canvas,
            p.font,
            p.font_size as f32,
            p.foreground.to_rgba(),
            p.initials,
            clip_circle,
        );
    }

    Ok(RenderedImage::from_rgba(p.width, p.height, canvas.into_raw()))
}

pub(crate) fn apply_watermark(
    image: &mut RenderedImage,
    font: &Font,
    options: &WatermarkOptions,
) -> Result<(), Error> {
    if options.text.is_empty() {
        return Ok(());
    }
    let font_size = options
        .font_size
        .unwrap_or_else(|| (f64::from(image.width) * 0.08).floor());
    let (x, y) = calculate_watermark_position(options.position, image.width, image.height, font_size as u32);
    let mut rgba = options.color.to_rgba();
    rgba[3] = (f32::from(rgba[3]) * options.opacity.clamp(0.0, 1.0)).round() as u8;

    let mut canvas = RgbaImage::from_raw(image.width, image.height, std::mem::take(&mut image.rgba))
        .ok_or_else(|| Error::Encode("invalid RGBA buffer".to_owned()))?;
    draw_text_at(
        &mut canvas,
        font,
        font_size as f32,
        rgba,
        &options.text,
        x as f32,
        y as f32,
    );
    image.rgba = canvas.into_raw();
    Ok(())
}

pub(crate) fn compose_horizontal_sprite(
    frames: impl IntoIterator<Item = Result<RenderedImage, Error>>,
    sprite_width_pixels: u32,
    height: u32,
) -> Result<RenderedImage, Error> {
    let mut canvas = RgbaImage::from_pixel(sprite_width_pixels, height, Rgba([0, 0, 0, 0]));
    let mut offset_x = 0u32;
    for frame in frames {
        let frame = frame?;
        let fw = frame.width;
        let fh = frame.height.min(height);
        for y in 0..fh {
            for x in 0..fw {
                let dst_x = offset_x.saturating_add(x);
                if dst_x >= sprite_width_pixels {
                    break;
                }
                let idx = ((y * fw + x) * 4) as usize;
                let px = Rgba([
                    frame.rgba[idx],
                    frame.rgba[idx + 1],
                    frame.rgba[idx + 2],
                    frame.rgba[idx + 3],
                ]);
                canvas.put_pixel(dst_x, y, px);
            }
        }
        offset_x = offset_x.saturating_add(fw);
    }
    Ok(RenderedImage::from_rgba(
        sprite_width_pixels,
        height,
        canvas.into_raw(),
    ))
}

/// Anti-aliased circle matching PHP `Avatar::createCircleShape`:
/// diameter `width - border_size`, centered at `(width / 2, height / 2)`, border width `border_size`.
fn draw_circle(canvas: &mut RgbaImage, bg: &Color, border: &Color, border_size: u32) {
    let w = canvas.width();
    let h = canvas.height();
    let cx = f64::from(w) / 2.0;
    let cy = f64::from(h) / 2.0;
    let b = f64::from(border_size);
    // Outer radius covers the full diameter + half stroke (clamped to width/2).
    let outer_r = (f64::from(w) / 2.0).max(0.0);
    let inner_r = (outer_r - b).max(0.0);

    let bg_rgba = bg.to_rgba();
    let border_rgba = border.to_rgba();

    for y in 0..h {
        let dy = (f64::from(y) + 0.5) - cy;
        for x in 0..w {
            let dx = (f64::from(x) + 0.5) - cx;
            let dist = dx.hypot(dy);
            if dist > outer_r + 0.75 {
                continue;
            }
            let outer_cov = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            if outer_cov <= 0.0 {
                continue;
            }
            let pixel = if border_size > 0 && dist > inner_r - 0.5 {
                let inner_cov = (inner_r + 0.5 - dist).clamp(0.0, 1.0);
                // Blend fill (inner_cov) under border (1 - inner_cov), masked by outer_cov.
                let mut blended = blend_colors(bg_rgba, border_rgba, 1.0 - inner_cov);
                blended[3] = ((f64::from(blended[3]) * outer_cov).round()) as u8;
                blended
            } else {
                let mut c = bg_rgba;
                c[3] = ((f64::from(c[3]) * outer_cov).round()) as u8;
                c
            };
            blend_over(canvas.get_pixel_mut(x, y), pixel);
        }
    }
}

/// Square/rectangle matching PHP `Avatar::createSquareShape`.
fn draw_square(canvas: &mut RgbaImage, bg: &Color, border: &Color, border_size: u32) {
    let w = canvas.width();
    let h = canvas.height();
    let bg_rgba = bg.to_rgba();
    let border_rgba = border.to_rgba();

    for y in 0..h {
        for x in 0..w {
            let on_border = border_size > 0
                && (x < border_size
                    || y < border_size
                    || x >= w.saturating_sub(border_size)
                    || y >= h.saturating_sub(border_size));
            let px = if on_border { border_rgba } else { bg_rgba };
            blend_over(canvas.get_pixel_mut(x, y), px);
        }
    }
}

/// The quality the JPEG encoder is given: the caller's, or 90, kept to `1..=100`.
pub(crate) const fn jpeg_quality(quality: Option<u8>) -> u8 {
    let quality = match quality {
        Some(quality) => quality,
        None => 90,
    };
    if quality < 1 {
        1
    } else if quality > 100 {
        100
    } else {
        quality
    }
}

/// How many em squares a glyph's pixel box may cover before it is skipped.
const GLYPH_AREA_EMS: f32 = 9.0;
/// The most pixels one glyph's box may cover, whatever the font size or the font's own scale:
/// the default budget of a whole image.
const MAX_GLYPH_PIXELS: f32 = 4_194_304.0;

/// Whether the glyph with pixel box `bb`, moved so that its floor is at (`left`, `top`), is
/// drawn on the `w × h` canvas: the box must be a positive number of pixels that meets the
/// canvas, and rasterizing it must stay within budget.
///
/// A glyph is rasterized whole before it is clipped, so its pixel box is the memory it takes. An
/// ordinary glyph covers about one em square; one that covers more than [`GLYPH_AREA_EMS`] em
/// squares comes from a font whose outline coordinates reach far outside its em square, and
/// [`MAX_GLYPH_PIXELS`] bounds what a large scale can add to that.
fn rasterizable(left: i32, top: i32, bb: ab_glyph::Rect, scale: ab_glyph::PxScale, w: i32, h: i32) -> bool {
    let width = bb.max.x.ceil() - bb.min.x.floor();
    let height = bb.max.y.ceil() - bb.min.y.floor();
    if !(width.is_finite() && height.is_finite() && bb.min.x.is_finite() && bb.min.y.is_finite())
        || width <= 0.0
        || height <= 0.0
    {
        return false;
    }
    // `left` and `top` already hold the box's floor. The sums saturate, so no box overflows.
    let (x, y) = (i64::from(left), i64::from(top));
    let (w, h) = (i64::from(w), i64::from(h));
    if x.saturating_add(width as i64) <= 0 || y.saturating_add(height as i64) <= 0 || x >= w || y >= h {
        return false;
    }
    let area = width * height;
    area.is_finite() && area <= MAX_GLYPH_PIXELS && area <= GLYPH_AREA_EMS * scale.x * scale.y
}

/// Draws `text` with its ink centered on the canvas. `clip_circle` is `(cx, cy, radius)`:
/// nothing is drawn outside it.
fn draw_centered_text(
    canvas: &mut RgbaImage,
    font: &Font,
    font_size: f32,
    color: [u8; 4],
    text: &str,
    clip_circle: Option<(f32, f32, f32)>,
) {
    let ab_font = font.font_arc();
    let scale = gd_scale(ab_font, font_size);
    let scaled = ab_font.as_scaled(scale);

    let mut glyphs = Vec::new();
    let mut caret_x = 0.0f32;
    let mut prev_id = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = prev_id {
            caret_x += scaled.kern(prev, id);
        }
        glyphs.push(id.with_scale_and_position(scale, point(caret_x, 0.0)));
        caret_x += scaled.h_advance(id);
        prev_id = Some(id);
    }

    // Compute tight pixel bounding box of outlined glyphs so text centers accurately.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut outlined = Vec::with_capacity(glyphs.len());
    for g in glyphs {
        if let Some(og) = ab_font.outline_glyph(g) {
            let bb = og.px_bounds();
            min_x = min_x.min(bb.min.x);
            min_y = min_y.min(bb.min.y);
            max_x = max_x.max(bb.max.x);
            max_y = max_y.max(bb.max.y);
            outlined.push(og);
        }
    }
    if outlined.is_empty() || !min_x.is_finite() {
        return;
    }

    let text_cx = (min_x + max_x) / 2.0;
    let text_cy = (min_y + max_y) / 2.0;
    let target_cx = (canvas.width() as f32) / 2.0;
    let target_cy = (canvas.height() as f32) / 2.0;
    let dx = (target_cx - text_cx).round() as i32;
    let dy = (target_cy - text_cy).round() as i32;

    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    for og in outlined {
        let bb = og.px_bounds();
        let left = bb.min.x.floor() as i32 + dx;
        let top = bb.min.y.floor() as i32 + dy;
        if !rasterizable(left, top, bb, scale, w, h) {
            continue;
        }
        let ox = left;
        let oy = top;
        og.draw(|gx, gy, cov| {
            let px = ox + gx as i32;
            let py = oy + gy as i32;
            let inside_clip =
                clip_circle.is_none_or(|(cx, cy, r)| (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) <= r);
            if px >= 0 && py >= 0 && px < w && py < h && inside_clip {
                let a = ((f32::from(color[3]) * cov.clamp(0.0, 1.0)).round()) as u8;
                if a > 0 {
                    blend_over(
                        canvas.get_pixel_mut(px as u32, py as u32),
                        [color[0], color[1], color[2], a],
                    );
                }
            }
        });
    }
}

fn draw_text_at(
    canvas: &mut RgbaImage,
    font: &Font,
    font_size: f32,
    color: [u8; 4],
    text: &str,
    anchor_x: f32,
    anchor_y: f32,
) {
    let ab_font = font.font_arc();
    let scale = gd_scale(ab_font, font_size);
    let scaled = ab_font.as_scaled(scale);

    let mut caret_x = 0.0f32;
    let mut prev_id = None;
    let mut outlined = Vec::new();
    let mut max_x = 0.0f32;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = prev_id {
            caret_x += scaled.kern(prev, id);
        }
        let g = id.with_scale_and_position(scale, point(caret_x, 0.0));
        if let Some(og) = ab_font.outline_glyph(g) {
            max_x = max_x.max(og.px_bounds().max.x);
            outlined.push(og);
        }
        caret_x += scaled.h_advance(id);
        prev_id = Some(id);
    }

    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    // Clamp so right-edge watermarks stay visible inside the canvas.
    let origin_x = if anchor_x + max_x > canvas.width() as f32 {
        (anchor_x - max_x).max(0.0)
    } else {
        anchor_x
    };
    let ox_base = origin_x.round() as i32;
    let oy_base = anchor_y.round() as i32;

    for og in outlined {
        let bb = og.px_bounds();
        let left = bb.min.x.floor() as i32 + ox_base;
        let top = bb.min.y.floor() as i32 + oy_base;
        if !rasterizable(left, top, bb, scale, w, h) {
            continue;
        }
        let ox = left;
        let oy = top;
        og.draw(|gx, gy, cov| {
            let px = ox + gx as i32;
            let py = oy + gy as i32;
            if px >= 0 && py >= 0 && px < w && py < h {
                let a = ((f32::from(color[3]) * cov.clamp(0.0, 1.0)).round()) as u8;
                if a > 0 {
                    blend_over(
                        canvas.get_pixel_mut(px as u32, py as u32),
                        [color[0], color[1], color[2], a],
                    );
                }
            }
        });
    }
}

/// One 3×3 gaussian pass (`[1, 2, 1]` separably, normalized by 16) with edge clamping.
fn gaussian_blur_pass(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let at = |x: isize, y: isize, c: usize| -> f32 {
        let cx = x.clamp(0, w as isize - 1) as usize;
        let cy = y.clamp(0, h as isize - 1) as usize;
        f32::from(rgba[(cy * w + cx) * 4 + c])
    };
    let mut out = vec![0u8; rgba.len()];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let (xi, yi) = (x as isize, y as isize);
                let v = (at(xi, yi, c) * 4.0
                    + (at(xi - 1, yi, c) + at(xi + 1, yi, c) + at(xi, yi - 1, c) + at(xi, yi + 1, c)) * 2.0
                    + at(xi - 1, yi - 1, c)
                    + at(xi + 1, yi - 1, c)
                    + at(xi - 1, yi + 1, c)
                    + at(xi + 1, yi + 1, c))
                    / 16.0;
                out[(y * w + x) * 4 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

fn blend_colors(a: [u8; 4], b: [u8; 4], t: f64) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (f64::from(a[0]) * inv + f64::from(b[0]) * t).round() as u8,
        (f64::from(a[1]) * inv + f64::from(b[1]) * t).round() as u8,
        (f64::from(a[2]) * inv + f64::from(b[2]) * t).round() as u8,
        (f64::from(a[3]) * inv + f64::from(b[3]) * t).round() as u8,
    ]
}

fn blend_over(dst: &mut Rgba<u8>, src: [u8; 4]) {
    let sa = f32::from(src[3]) / 255.0;
    if sa <= 0.0 {
        return;
    }
    if sa >= 1.0 {
        *dst = Rgba(src);
        return;
    }
    let da = f32::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        *dst = Rgba([0, 0, 0, 0]);
        return;
    }
    let mix = |s: u8, d: u8| -> u8 {
        ((f32::from(s) * sa + f32::from(d) * da * (1.0 - sa)) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    *dst = Rgba([
        mix(src[0], dst[0]),
        mix(src[1], dst[1]),
        mix(src[2], dst[2]),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]);
}

fn rgba_to_white_matted_rgb(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    let (pixels, _remainder) = rgba.as_chunks::<4>();
    for px in pixels {
        let a = u16::from(px[3]);
        let inv = 255 - a;
        rgb.push(((u16::from(px[0]) * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((u16::from(px[1]) * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((u16::from(px[2]) * a + 255 * inv + 127) / 255) as u8);
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::{GLYPH_AREA_EMS, rasterizable};

    fn rect(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> ab_glyph::Rect {
        ab_glyph::Rect {
            min: ab_glyph::point(min_x, min_y),
            max: ab_glyph::point(max_x, max_y),
        }
    }

    #[test]
    fn a_glyph_is_drawn_only_when_it_meets_the_canvas_and_fits_the_budget() {
        let scale = ab_glyph::PxScale { x: 48.0, y: 48.0 };
        let one_em = 48.0 * 48.0;
        // On the canvas, about one em square.
        assert!(rasterizable(10, 10, rect(0.0, 0.0, 40.0, 50.0), scale, 100, 100));
        // Wholly outside, on every side.
        for (left, top) in [(-50, 10), (100, 10), (10, -60), (10, 100)] {
            let on_canvas = rasterizable(left, top, rect(0.0, 0.0, 40.0, 50.0), scale, 100, 100);
            assert!(!on_canvas, "{left},{top}");
        }
        // More than the budget of em squares, and bounds that aren't numbers.
        let too_tall = GLYPH_AREA_EMS * one_em / 40.0 + 1.0;
        assert!(!rasterizable(
            0,
            0,
            rect(0.0, 0.0, 40.0, too_tall),
            scale,
            100,
            100
        ));
        // Within nine em squares of a huge scale, but over the absolute ceiling.
        let huge = ab_glyph::PxScale { x: 1.0e6, y: 1.0e6 };
        assert!(!rasterizable(
            0,
            0,
            rect(0.0, 0.0, 4096.0, 4096.0),
            huge,
            100,
            100
        ));
        // A box so far out and so wide that plain `i32` sums would overflow, and an empty one.
        assert!(!rasterizable(
            i32::MAX,
            0,
            rect(0.0, 0.0, 1.0e30, 50.0),
            scale,
            100,
            100
        ));
        assert!(!rasterizable(0, 0, rect(10.0, 10.0, 10.0, 10.0), scale, 100, 100));
        assert!(!rasterizable(
            0,
            0,
            rect(0.0, 0.0, f32::NAN, 50.0),
            scale,
            100,
            100
        ));
        assert!(!rasterizable(
            0,
            0,
            rect(0.0, 0.0, 40.0, f32::INFINITY),
            scale,
            100,
            100
        ));
    }
}
