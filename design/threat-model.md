# Threat model: `laravel-rust-avatar`

This package turns user-supplied names, styling values, and font assets into embeddable SVG, raster images (PNG, JPEG, WebP), Gravatar URLs, and cached or stored files. It is classified `security_sensitive = true` per `STANDARDS.md` §9.

## Assets and trust boundaries

1. **Untrusted inputs** (may come directly from end users, profile fields, or HTTP query parameters):
   - `name` (display names, emails, arbitrary UTF-8 strings, potentially huge or containing XML/HTML/control characters)
   - Runtime styling parameters exposed via templates or HTTP routes (`background`, `foreground`, `border_color`, `font_family`, `shape`, `width`, `height`, `font_size`, `border_size`, `border_radius`, `chars`, `theme`)
   - Gravatar query parameter keys and values
2. **Trusted application configuration** (must never be controlled directly by untrusted users):
   - Filesystem font paths (`AvatarConfig::fonts`, `Font::from_path`)
   - Storage disk name and directory prefix (`StorageConfig::disk`, `StorageConfig::directory`)
   - Cache store name and prefix (`AvatarSettings::cache_store`, `CacheConfig::key_prefix`)
3. **Protected surfaces**:
   - Browser DOM when SVG output is embedded inline (including via MiniJinja `avatar_svg` returning a safe string)
   - Server CPU, memory, and request worker threads during font parsing and raster rendering
   - Application storage disk (preventing path traversal or deletion outside the configured avatar prefix)
   - Cache integrity (preventing cross-avatar cache poisoning or collisions)
   - External URL integrity (preventing Gravatar query-string injection or SSRF-like SVG external paint references)

## Threats and mitigations

| Threat | Attack vector | Mitigation |
| --- | --- | --- |
| **SVG XSS / attribute breakout** | Malicious `name`, `background`, `foreground`, `border_color`, or `font_family` containing `"`, `'`, `<`, `>`, `&`, or `onload=...`. | Every SVG text node and attribute is XML-escaped (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`). Paint values (`background`, `foreground`, `border_color`) are parsed into a typed `Color` / `BorderColor` accepting only hex, `rgb()`, `rgba()`, CSS named colors, and `transparent` — quotes, `;`, `<`, and `url(...)` are rejected at construction time. |
| **SVG external paint / fragment reference** | `fill="url(https://attacker.test/x#a)"` or `stroke="url(...)"` via untrusted color string. | `Color::parse` strictly rejects `url(...)` and any non-color CSS expression. |
| **Malformed XML from C0 control characters** | Control bytes U+0000–U+001F (other than `\t`, `\n`, `\r`) embedded in `name` or `font_family`. | Core strips XML 1.0 forbidden C0 control characters before emitting SVG so `to_svg()` always returns well-formed XML safe for inline HTML/MiniJinja rendering. |
| **MiniJinja template injection** | Passing unvalidated keyword arguments or untrusted colors to `avatar_svg` / `avatar_base64`. | All MiniJinja kwargs pass through typed parsers (`Color::parse`, `Shape::from_str`), unknown kwargs fail via `assert_all_used`, `name` is checked against `max_name_bytes`, and only guaranteed-well-formed escaped SVG is wrapped with `Value::from_safe_string`. |
| **Memory exhaustion / OOM DoS** | Huge `width`/`height` (e.g., `65535×65535`), huge `name`, huge sprite sheet variation count, or huge batch size. | `RenderLimits` enforces bounded `max_dimension` (default `2048`), `max_pixels` (default `4_194_304`), `max_name_bytes` (default `16 KiB`), `max_font_bytes` (default `16 MiB`), `max_sprite_variations` (default `64`), and `max_batch_size` (default `1000`). Checked before every raster/batch/adapter allocation. |
| **Async worker starvation** | Heavy concurrent raster renders blocking Tokio executor threads. | `AvatarManager` runs rasterization on `laravel::task::spawn_blocking` gated by a `tokio::sync::Semaphore` (`max_renders`, defaulting to CPU count). MiniJinja sync `avatar_base64` uses non-blocking `try_acquire` and fails fast when saturated. |
| **Unsafe memory corruption in font/image parsing** | Crafted TTF/OTF font bytes or image codecs exploiting C libraries (libgd/ImageMagick). | Pure-Rust stack (`ab_glyph` + `image`) with `#![forbid(unsafe_code)]` across all first-party crates; fonts validated eagerly on load and bounded by `max_font_bytes`. |
| **Storage path traversal / arbitrary file deletion** | Crafted `name` containing `../`, `/`, `\`, `:`, or NUL written to disk or targeted by cleanup. | Every generated filename passes through strict `sanitize_filename` (allowing only safe basename characters, stripping path separators and dots-only segments, bounded length). `AvatarServiceProvider::boot` rejects storage directories containing `..` or leading `/`. Cleanup only inspects `disk.all_files(directory)` and never deletes outside the configured prefix. `laravel::storage::Disk` additionally rejects `..`, absolute paths, and backslashes with `InvalidPath`. |
| **Gravatar query-string injection** | Unencoded `&`, `=`, `#`, or whitespace inside Gravatar `d` (default image URL) or custom params. | `to_gravatar_with` RFC 3986 percent-encodes both query parameter keys and values while keeping unreserved values (`identicon`, `pg`, `100`) byte-identical to PHP. |
| **Cache key collision / stale type poisoning** | Two different names or styles colliding (upstream #182), or non-string cached entries. | Versioned SHA-256 cache keys include resolved initials, raw name, font digest, effective style, dimensions, format, and storage scope. Non-string cache reads are ignored and regenerated cleanly. |
| **Public caching of private avatars** | Accidentally caching user-specific or sensitive avatars in shared CDN caches for 1 year. | `ResponseOptions` defaults to `CacheControl::Private { max_age: 1 day }`. PHP's 1-year `public` cache header is opt-in via `ResponseOptions::public_for_one_year()`. |
| **Proprietary font redistribution** | Upstream `laravolt/avatar` bundles proprietary `rockwell.ttf` (Adobe/Monotype) without an open-source grant. | `rockwell.ttf` is never bundled or committed. Only Apache-2.0 `OpenSans-Bold.ttf` is bundled (with its full licence and `NOTICE`). |

## Verification

- Fuzz targets in `fuzz/` (`fuzz/README.md`) with committed seed corpora exercise color, border and shape parsing, `DefaultGenerator::make`, `to_svg` with its dimension, shape, color, border, count, font size, font family and responsive setters, `to_gravatar_with`, the two filename sanitizers, and `Font::from_bytes` followed by rendering with the font. They check properties of the output; the SVG is not parsed with an XML parser.
- Fuzz runs on 9 Dec 2026 (AddressSanitizer, `nightly-2026-11-15`), none of which crashed. The first runs, before the last fixes: `color` 2.8 M, `filenames` 3.4 M, `font` 7.4 M, `initials` 5.6 M, `svg` 0.79 M and `gravatar` 0.68 M executions; they found two defects, both fixed and covered by a test: a font collection header that tripped the font parser's debug assertion, and Gravatar keys for which PHP sorts numerically where a byte sort gave another URL, and made the standard sort panic. A second run on the final code, with stronger assertions: `color` 5.05 M, `filenames` 6.19 M, `font` 4.59 M, `initials` 4.65 M, `svg` 0.61 M and `gravatar` 0.57 M executions.
- Unit and integration tests verify every `RenderLimits` rejection, SVG escaping and control-char stripping, storage prefix confinement, and `max_storage_mb <= 0` unlimited quota handling.
- The independent `review-port` audit (`gpt-6.2-sol` `xhigh`) and the security review (`gpt-6.2-astra` `xhigh`) of the release candidate, and the audit's rechecks of the fixes, are recorded on the pull requests that fix their findings and prepare the release.
