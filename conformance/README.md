# Conformance

PHP is the oracle. The pinned PHP project in `php/` runs every case in `cases/` through
`laravolt/avatar` `8.0.2` (commit `321bd18587224e50bed9d9964dfb1e0c47663ccf`) and writes the
results to `fixtures/`. The Rust port (the fixture owner) and the Go port (`kit parity sync`) read the
same fixtures and ability IDs.

```text
conformance/
├── cases/       inputs: executable cases with stable ids and shared ability ids
├── php/         Composer project pinning PHP 8.5, laravolt/avatar 8.0.2, Laravel 13, Intervention 4
├── fixtures/    generated PHP output, committed with provenance and SHA-256 checksums
└── generate.sh  the regeneration script (LC_ALL=C.UTF-8, TZ=UTC, precision=14)
```

## Fixture envelope (`format_version = 1`)

Each `fixtures/<suite>.json` holds:

- `format_version`: `1`
- `suite`: `config`, `initials`, `selection`, `svg`, `gravatar`, `raster` or `hd`
- `generated_by`: the generator, the PHP version, `precision`, locale, timezone and the pinned
  package versions
- `cases`: an ordered list of `{ id, abilities, input, expected }`

`expected` is tagged: `{"status": "ok", "value": ...}` or
`{"status": "error", "class": "...", "message": "..."}`, with `side_effects` where the PHP call
changed something before it failed. `fixtures/manifest.json` records the case count, the SHA-256 of
both bundled fonts and of every fixture file.

## What is compared

| Suite | Comparison |
| --- | --- |
| `initials`, `selection` | Exact strings and values, including theme resolution and the colors PHP picks by name |
| `svg` | Bytes: `to_svg()` must equal PHP's `toSvg()` |
| `gravatar` | Exact URL for PHP's unreserved parameters |
| `raster` | Decoded pixels (below) |
| `hd`, `config` | Exact values for the helpers PHP implements; the errors for the methods that do not work under Intervention Image 4 |

## Raster comparison contract

GD/FreeType and `ab_glyph` rasterize the same glyphs differently, so raster fixtures never compare
encoded bytes. `inspectImageBytes()` in the generator probes the decoded image:

- the MIME type (`getimagesizefromstring()`) and the exact width and height;
- `corner`, `corner_opposite`, `center`, `border` (when there is one), `fill` and `fill_left` as
  RGBA; GD reports fully transparent pixels as white with alpha 0, and only the alpha of such a
  pixel is compared;
- glyph ink: opaque pixels in the middle band, inside the shape and clear of the border band, whose
  color is more than 60 (sum of channel differences) away from the fill color, with their bounding
  box.

The port must agree on format and size, on transparent corners, on solid fill and border colors (at
most 4 per channel for PNG and WebP, 16 for GD's lossy JPEG and WebP), on whether there is glyph
ink, and on the glyph bounding box within 3 pixels per side. `fixtures/raster_ref/*.png` keeps PHP's
own renders for visual comparison.

## Regenerate

```sh
scripts/kit parity regenerate
scripts/kit parity check     # fails if committed fixtures differ from what PHP generates
```

Only the pinned image is normative: glyph metrics depend on its FreeType build, so fixtures generated
with another PHP are not committed. Never edit a fixture by hand. The `php-parity` skill describes
cases, diffs and how a difference from PHP is recorded.
