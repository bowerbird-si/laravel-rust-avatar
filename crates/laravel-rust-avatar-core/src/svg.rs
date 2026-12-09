//! Byte-exact PHP `Avatar::toSvg()` renderer and PHP `precision=14` float formatter.

use std::fmt::Write as _;

use crate::config::Shape;

pub(crate) struct SvgParams<'a> {
    pub width: u32,
    pub height: u32,
    pub responsive: bool,
    pub shape: Shape,
    pub border_size: u32,
    pub border_color: &'a str,
    pub border_radius: u32,
    pub background: &'a str,
    pub foreground: &'a str,
    pub font_size: f64,
    pub font_family: Option<&'a str>,
    pub initials: &'a str,
}

pub(crate) fn render_svg(p: &SvgParams<'_>) -> String {
    let w = f64::from(p.width);
    let bs = f64::from(p.border_size);
    let xy = bs / 2.0;
    let inner_dim = w - bs;
    let radius = (w - bs) / 2.0;
    let center = w / 2.0;

    let mut svg = String::with_capacity(384);
    svg.push_str(r#"<svg xmlns="http://www.w3.org/2000/svg""#);
    if !p.responsive {
        let _ = write!(svg, r#" width="{}" height="{}""#, p.width, p.height);
    }
    let _ = write!(svg, r#" viewBox="0 0 {} {}">"#, p.width, p.height);

    match p.shape {
        Shape::Square => {
            svg.push_str(r#"<rect x=""#);
            svg.push_str(&format_php_float(xy));
            svg.push_str(r#"" y=""#);
            svg.push_str(&format_php_float(xy));
            svg.push_str(r#"" width=""#);
            svg.push_str(&format_php_float(inner_dim));
            svg.push_str(r#"" height=""#);
            svg.push_str(&format_php_float(inner_dim));
            svg.push_str(r#"" stroke=""#);
            escape_svg_into(p.border_color, &mut svg);
            let _ = write!(svg, r#"" stroke-width="{}""#, p.border_size);
            // Opens `rx="`; the next piece starts with its closing quote.
            let _ = write!(svg, r#" rx="{}"#, p.border_radius);
            svg.push_str(r#"" fill=""#);
            escape_svg_into(p.background, &mut svg);
            svg.push_str(r#"" />"#);
        }
        Shape::Circle => {
            svg.push_str(r#"<circle cx=""#);
            svg.push_str(&format_php_float(center));
            svg.push_str(r#"" cy=""#);
            svg.push_str(&format_php_float(center));
            svg.push_str(r#"" r=""#);
            svg.push_str(&format_php_float(radius));
            svg.push_str(r#"" stroke=""#);
            escape_svg_into(p.border_color, &mut svg);
            let _ = write!(svg, r#"" stroke-width="{}""#, p.border_size);
            svg.push_str(r#" fill=""#);
            escape_svg_into(p.background, &mut svg);
            svg.push_str(r#"" />"#);
        }
    }

    svg.push_str(r#"<text font-size=""#);
    svg.push_str(&format_php_float(p.font_size));

    // PHP: `if ($this->fontFamily)` omits null, "", and "0".
    if let Some(family) = p.font_family
        && !family.is_empty()
        && family != "0"
    {
        svg.push_str(r#"" font-family=""#);
        escape_svg_into(family, &mut svg);
    }

    svg.push_str(r#"" fill=""#);
    escape_svg_into(p.foreground, &mut svg);
    svg.push_str(
        r#"" x="50%" y="50%" dy=".1em" style="line-height:1" alignment-baseline="middle" text-anchor="middle" dominant-baseline="central">"#,
    );
    escape_svg_into(p.initials, &mut svg);
    svg.push_str("</text></svg>");
    svg
}

/// Escapes text or a double-quoted attribute value per PHP `ENT_XML1 | ENT_QUOTES`, and strips
/// every character XML 1.0 doesn't allow as a `Char`: the C0 controls other than `\t`, `\n` and
/// `\r`, and U+FFFE and U+FFFF. PHP keeps them, which makes its SVG invalid XML.
pub(crate) fn escape_svg_into(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if !is_xml_char(c) => {}
            c => out.push(c),
        }
    }
}

/// Whether `ch` is an XML 1.0 `Char`: tab, line feed and carriage return, U+0020 to U+FFFD,
/// and every character beyond the BMP. U+FFFE and U+FFFF are not.
fn is_xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r')
        || ('\u{20}'..='\u{FFFD}').contains(&ch)
        || ('\u{10000}'..='\u{10FFFF}').contains(&ch)
}

/// Formats an `f64` identically to PHP `(string) $float` with `precision = 14`.
///
/// Key PHP rules verified against PHP 8.5 (`precision = 14`):
/// - `-0.0` → `"-0"`, `0.0` → `"0"`
/// - `NaN` → `"NAN"`, `±Inf` → `"INF"` / `"-INF"`
/// - `1e-4` (`0.0001`) uses fixed notation; `|v| < 1e-4` or `|v| >= 1e14` uses scientific notation
///   with uppercase `E`, explicit `+`/`-` sign, no leading zeros on exponent, and at least one
///   fractional digit (e.g., `1.0E-5`, `1.0E+14`, `1.0E+20`).
/// - Fixed notation rounds to 14 significant digits and trims trailing fractional zeros.
pub(crate) fn format_php_float(v: f64) -> String {
    if v.is_nan() {
        return "NAN".to_owned();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() {
            "-INF".to_owned()
        } else {
            "INF".to_owned()
        };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }

    let neg = v.is_sign_negative();
    let abs = v.abs();

    // Format with 13 fractional digits in scientific notation (= 14 significant digits).
    let sci = format!("{abs:.13E}");
    let (mantissa_raw, exp_raw) = sci.split_once('E').unwrap_or(("0", "0"));
    let exp: i32 = exp_raw.parse().unwrap_or(0);

    // Strip decimal point to get the 14 significant digits.
    let mut digits = String::with_capacity(14);
    for ch in mantissa_raw.chars() {
        if ch != '.' {
            digits.push(ch);
        }
    }
    let trimmed = digits.trim_end_matches('0');

    let mut out = String::new();
    if neg {
        out.push('-');
    }

    if !(-4..14).contains(&exp) {
        // Scientific notation: PHP always includes at least one digit after '.' (e.g. "1.0E-5").
        out.push_str(&trimmed[..1]);
        out.push('.');
        if trimmed.len() > 1 {
            out.push_str(&trimmed[1..]);
        } else {
            out.push('0');
        }
        out.push('E');
        if exp >= 0 {
            let _ = write!(out, "+{exp}");
        } else {
            let _ = write!(out, "{exp}");
        }
        return out;
    }

    // Fixed notation
    if exp >= 0 {
        let int_digits = (exp as usize) + 1;
        if trimmed.len() <= int_digits {
            out.push_str(trimmed);
            for _ in 0..(int_digits - trimmed.len()) {
                out.push('0');
            }
        } else {
            out.push_str(&trimmed[..int_digits]);
            out.push('.');
            out.push_str(&trimmed[int_digits..]);
        }
    } else {
        out.push_str("0.");
        let leading_zeros = (-exp - 1) as usize;
        for _ in 0..leading_zeros {
            out.push('0');
        }
        out.push_str(trimmed);
    }

    out
}
