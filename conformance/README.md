# Conformance

PHP is the oracle. The pinned PHP project in `php/` runs every case in `cases/` through
`laravolt/avatar` `8.0.2` (commit `321bd18587224e50bed9d9964dfb1e0c47663ccf`) and writes the
results to `fixtures/`. Both the Rust port (fixture owner) and the Go port (`kit parity sync`)
consume the exact same fixtures and ability IDs.

```text
conformance/
├── cases/       inputs: executable cases with stable ids and shared ability ids
├── php/         Composer project pinning PHP 8.5, laravolt/avatar 8.0.2, Laravel 13, Intervention 4
├── fixtures/    generated PHP oracle outputs, committed with provenance and SHA-256 manifest
└── generate.sh  deterministic regeneration script (LC_ALL=C.UTF-8, TZ=UTC, precision=14)
```

## Fixture envelope (`format_version = 1`)

Each `fixtures/<suite>.json` contains:
- `format_version`: `1`
- `suite`: group name (`config`, `initials`, `selection`, `svg`, `gravatar`, `raster`, `hd`)
- `generated_by`: generator script, PHP version (`MAJOR.MINOR`), `precision`, `locale`, `timezone`, pinned package versions
- `cases`: ordered list of `{ id, abilities, input, expected, side_effects? }`
  - `expected` is tagged: `{"status": "ok", "value": ...}` or `{"status": "error", "class": "...", "message": "..."}`
  - Non-UTF-8 byte outputs use `{"encoding": "base64", "bytes": "..."}`

`fixtures/manifest.json` records total case count, bundled font digests, and SHA-256 checksums for every generated fixture file.

## Raster comparison contract

Raster outputs depend on FreeType/GD vs pure-Rust/Go font rasterizers, so exact byte equality is not expected. `fixtures/raster.json` and `fixtures/raster_ref/*.png` pin `OpenSans-Bold.ttf` explicitly and record:
- exact decoded format (`image/png`, `image/jpeg`, `image/webp`) and exact `(width, height)`
- opaque-alpha background matte policy (`#FFFFFF` for JPEG, transparent canvas outside circle for PNG/WebP)
- sampled corner, border, and interior RGB values (tolerance: ≤ 4/255 for PNG/WebP fill/border, ≤ 12/255 for JPEG)
- glyph bounding-box presence and centering tolerance (≤ 15% of width/height across rasterizers)

## Regenerate

```sh
scripts/kit parity regenerate
scripts/kit parity check     # fails if committed fixtures differ from what PHP generates
```

Never edit a fixture by hand. See the `php-parity` skill for diff triage and recording divergences.
