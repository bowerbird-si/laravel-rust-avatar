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
| **Malformed XML from forbidden characters** | Control bytes U+0000–U+001F (other than `\t`, `\n`, `\r`) or U+FFFE and U+FFFF embedded in `name` or `font_family`. | Core strips every character that XML 1.0 forbids before emitting SVG, so `to_svg()` always returns well-formed XML safe for inline HTML/MiniJinja rendering. Every other character stays, emoji included. |
| **MiniJinja template injection** | Unvalidated keyword arguments, untrusted colors, or oversized values passed to `avatar_svg` / `avatar_base64` / `avatar_gravatar`. | Every option goes through a typed parser (`Color::parse`, `Shape::from_str`, a number of the right kind), an unknown option fails via `assert_all_used`, and an option may be at most 128 bytes of text (256 for `font_family`), so nothing oversized is copied. The name is checked against `max_name_bytes` before it is copied: as a string it is passed by reference, and a record or sequence is formatted only up to the limit. A Gravatar parameter's value is bounded before it is owned. Only well-formed escaped SVG is wrapped with `Value::from_safe_string`. |
| **Memory exhaustion / OOM DoS** | Huge `width`/`height` (e.g., `65535×65535`), huge `name`, a huge font size, many initials, a huge sprite sheet variation count, very many Gravatar parameters, or a huge batch size. | `RenderLimits` bounds `max_dimension` (`2048`), `max_pixels` (`4_194_304`), `max_name_bytes` (`16 KiB`), `max_font_size` (`1024`), `max_chars` (`16`), `max_font_bytes` (`16 MiB`), `max_sprite_variations` (`64`), `max_gravatar_params` (`32`), `max_gravatar_bytes` (`4 KiB`) and `max_batch_size` (`1000`). The manager, the template functions and the HD service check a name and a count before anything is computed for them; a sprite sheet is checked before it is copied or a render slot is waited for; a batch is checked before its first file. A glyph is rasterized only when its pixel box meets the canvas, covers no more than nine em squares and no more than 4,194,304 pixels. The core's `AvatarFactory::create` and `Avatar::with_name` do not check: `try_create`, `try_with_name` and `Avatar::check_limits` are the checked forms. |
| **Async worker starvation** | Heavy concurrent raster renders blocking Tokio executor threads. | `AvatarManager` runs rasterization and encoding on `laravel::task::spawn_blocking` while holding a `tokio::sync::Semaphore` permit (`max_renders`, defaulting to CPU count). MiniJinja sync `avatar_base64` uses non-blocking `try_acquire` and fails the template at once when saturated. |
| **Unsafe memory corruption in font/image parsing** | Crafted TTF/OTF font bytes or image codecs exploiting C libraries (libgd/ImageMagick). | Pure-Rust stack (`ab_glyph` + `image`) with `#![forbid(unsafe_code)]` across all first-party crates; fonts are bounded by `max_font_bytes` and parsed when they are loaded. A TrueType collection whose offset table doesn't fit in the file is refused before the parser sees it, and a parser assertion in a debug build is turned into `Error::Font` while panics unwind. The package decodes no images: there is no public decoder. |
| **Storage path traversal / arbitrary file deletion** | A crafted `name` containing `../`, `/`, `\`, `:` or NUL written to disk or targeted by cleanup; a directory configuration that reaches outside the package's files. | Stored file names are a sanitized name, a hash, a validated size label and an extension; a name can't choose where a file lands. The export path and the storage directory must be relative and free of `.` and `..` segments: the provider refuses them at boot and the service's public constructors check them at the first operation that uses them, so no cleanup can list a disk's root. Cleanup lists only those two directories and removes every file in them that is old, too large for the quota or a duplicate, so they must hold avatars only. A cached path outside the storage directory is ignored. The core's `Avatar::save` writes to the path its caller gives it, as PHP's `save()` does. |
| **Gravatar query-string injection** | Unencoded `&`, `=`, `#`, or whitespace inside Gravatar `d` (default image URL) or custom params; very many parameters. | `to_gravatar_with` RFC 3986 percent-encodes both query parameter keys and values while keeping unreserved values (`identicon`, `pg`, `100`) byte-identical to PHP, and refuses a set past `max_gravatar_params` keys or `max_gravatar_bytes` bytes before it is materialized or sorted. It makes no request. |
| **Cache key collision / stale type poisoning** | Two different names or styles colliding (upstream #182), non-string cached entries, or a cached URL from another host. | Versioned SHA-256 cache keys include resolved initials, raw name, font digest, effective style, dimensions, format, and storage scope; a stored file's identity is the avatar's full digest with the format and the quality the encoder receives. Non-string cache reads are ignored and regenerated cleanly. The HD cache holds a file's path, never a URL: the URL is built from the disk for each request. |
| **Public caching of private avatars** | Accidentally caching user-specific or sensitive avatars in shared CDN caches for 1 year. | `ResponseOptions` defaults to `CacheControl::Private { max_age: 1 day }`. PHP's 1-year `public` cache header is opt-in via `ResponseOptions::public_for_one_year()`. |
| **Proprietary font redistribution** | Upstream `laravolt/avatar` bundles proprietary `rockwell.ttf` (Adobe/Monotype) without an open-source grant. | `rockwell.ttf` is never bundled or committed. Only Apache-2.0 `OpenSans-Bold.ttf` is bundled (with its full licence and `NOTICE`). |

## Gravatar existence lookup

The opt-in manager helpers pass email validation and URL construction to `laravel-rust-gravatar`,
which fixes the HTTPS destination to the public or secure Gravatar hostname (`www.gravatar.com` or
`secure.gravatar.com`). The adapter exposes no endpoint override and sends the `HEAD` probe through
a dedicated HTTP client that disables proxies, redirects and retries and validates DNS resolution
so only IANA globally routable public IP addresses (`2000::/3` excluding special-purpose blocks for
IPv6, public IPv4, or public embedded addresses for IPv4-mapped/NAT64/6to4) are accepted (any
non-public, empty, or mixed answer causes the probe to fail closed before connecting). The selected
group's host, size, extension and rating apply to both the probe and result URL. The probe uses
`d=404` with forced defaults disabled and sends the normalized address hash.

The versioned existence key hashes the group and probe URL (including the address hash and
effective probe settings). The cache holds booleans. Raw addresses are excluded from cache keys
and the adapter emits no probe errors or addresses in logs. The hash is still pseudonymous data
and the cache must be writable only by trusted services.

Confirmed hits and misses use separate TTLs, with shorter negative caching so new avatars appear
sooner. Timeouts, non-public IP refusals, refused or failed connections, redirects and unexpected
statuses trigger local rendering and leave the existence cache untouched. When caching is enabled,
cache store resolution and read failures fall back to local initials immediately without probing,
and cache write failures fall back to local initials rather than emitting an uncached remote URL
(a degraded store that answers misses on reads and fails only on writes still probes before seeing
the write failure); setting both TTLs to zero disables caching explicitly. Applications control
access and request rates for any route that triggers a probe.

## Verification

- Fuzz targets in `fuzz/` (`fuzz/README.md`) with committed seed corpora exercise color, border and shape parsing, `DefaultGenerator::make`, `to_svg` with its dimension, shape, color, border, count, font size, font family and responsive setters, `to_gravatar_with`, the two filename sanitizers, and `Font::from_bytes` followed by rendering with the font. They check properties of the output; the SVG is not parsed with an XML parser.
- Fuzz runs on 9 Dec 2026 (AddressSanitizer, `nightly-2026-11-15`). The first runs found two defects, both fixed and covered by a test: a font collection header that tripped the font parser's debug assertion, and Gravatar keys for which PHP sorts numerically where a byte sort gave another URL, and made the standard sort panic. A second run with stronger assertions crashed on none. A third run, on the code with the Gravatar parameter budget, found a third defect in the Gravatar key comparison: a key such as `9-` overflowed a byte subtraction. It is fixed with a test; the run repeated on the fixed code crashed on none: `color` 6.25 M, `filenames` 7.05 M, `font` 5.94 M, `initials` 5.68 M, `svg` 0.77 M and `gravatar` 0.77 M executions.
- Unit and integration tests verify every `RenderLimits` rejection, SVG escaping and control-char stripping, storage prefix confinement, and `max_storage_mb <= 0` unlimited quota handling.
- The independent `review-port` audit (`gpt-6.2-sol` `xhigh`) and the security review (`gpt-6.2-astra` `xhigh`) of the release candidate, and their rechecks of the fixes, are recorded on the pull requests that fix their findings and prepare the release.
