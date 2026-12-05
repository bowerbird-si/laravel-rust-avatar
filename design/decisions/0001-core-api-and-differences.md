# Core API and the differences from PHP

Status: accepted. Date: 2026-12-05.

## Context

`laravolt/avatar` 8.0.2 is one PHP class with fluent setters that mutate shared state, plus an HD
layer (`HDAvatarResponse`, `ImageExport`, `StorageOptimization`) that was written against
Intervention Image 3. The port has to keep PHP's observable behaviour where fixtures can show it and
still be a library that is safe to call from many request handlers at once.

The plan (`Avatar: plan`, GIN-3221) settled the crate split: `laravel-rust-avatar-core` without the
framework, and `laravel-rust-avatar` for the Laravel adapter. This record covers the core.

## Decisions

1. **Values, not a mutable singleton.** `AvatarFactory` holds the validated config, the themes and
   the loaded fonts; `Avatar::create` returns an owned `Avatar`. PHP's `Avatar` keeps every
   attribute as a protected property that each setter mutates.
2. **Initials are computed when the name is set.** PHP fills `initials` only in `buildInitial()`,
   which runs for `toSvg()`, `toBase64()` and `buildAvatar()`. Before that `getInitial()` returns
   the previous avatar's value, and `HDAvatar::getAvatarInfo()` relies on it. The cost is one
   generator call per `create()`.
3. **Selection is PHP's byte sum.** `getRandomElement` adds the bytes of the *raw* name (before the
   email and ASCII transforms) and takes the sum modulo the list length. The empty name uses `0`
   instead of a random letter: the avatar of an empty name is stable and cacheable.
4. **The SVG writer follows PHP's string building exactly.** Attribute order, the space-separated
   pieces, PHP's `precision = 14` float formatting (`1.0E-5`, `1.0E+14`, `-0`) and the
   `ENT_XML1 | ENT_QUOTES` escaping are covered by fixtures.
5. **Border radius is an integer.** PHP stores it in an `int` property, so a fractional radius is
   truncated there; the port's `Border::radius` is `u32`.
6. **`Theme` stores a border either whole or per key.** PHP merges `border` per key over the base
   config (`($config['border'] ?? []) + default + fallback`). Equality compares the effect.
7. **Shapes and colors are types.** `Shape` has two variants, `Color` parses hex, `rgb()`/`rgba()`
   and CSS names and keeps its spelling for SVG. PHP's `toSvg()` emits no geometry for an unknown
   shape and accepts any string as a color.
8. **Email detection mirrors `FILTER_VALIDATE_EMAIL`** as observed on PHP 8.5 (5,751 differential
   inputs agree), and ASCII transliteration embeds the English table of `voku/portable-ascii`
   2.1.1 (1,111,936 scalar values and 6,855 multi-character inputs agree).
9. **Raster geometry follows PHP; pixel output does not try to.** Circle diameter
   `width - border`, text centered on the image with GD's `size * 0.76` points at 96 dpi. GD draws
   without anti-aliasing and with holes in thick borders; the port anti-aliases and clips the
   initials to the circle.
10. **The watermark option is called what it is.** PHP passes `$options['opacity']` (default 0.3)
    to `withTransparency()`, which draws 70% opaque. The port's `opacity` is 0.7 by default, the
    same picture.

## Consequences

- SVG fixtures match byte for byte; raster fixtures compare decoded pixels (solid probes and glyph
  bounds within 3 pixels).
- The adapter keeps a factory per application and never shares an `Avatar` between requests.
- PHP's HD failures under Intervention Image 4 (removed `toPng()` family, `void` `save()`, the
  watermark rebuild) are recorded in `conformance/fixtures/hd.json` and listed as differences.
