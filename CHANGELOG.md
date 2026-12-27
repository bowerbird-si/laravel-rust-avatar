# Changelog

All notable changes to this package. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow the package standards'
versioning rules: while the version is `0.x`, a minor release may break, a patch never does.

## [Unreleased]

## [0.6.0] - 2026-12-27

Requires `laravel-rust` 0.7 (was 0.5) and, with the `gravatar` feature, `laravel-rust-gravatar` 0.5 (was 0.4).

### Changed

- **Breaking:** requires `laravel-rust` 0.7 (was 0.5) and, with the `gravatar` feature, `laravel-rust-gravatar` 0.5 (was 0.4).

### Migration from 0.5
Update your dependencies in `Cargo.toml`.
Before:

```toml
[dependencies]
laravel-rust = "0.5"
laravel-rust-avatar = "0.5"
```

After:

```toml
[dependencies]
laravel-rust = "0.7"
laravel-rust-avatar = "0.6"
```

If you use only `laravel-rust-avatar-core`, update it to `"0.6"`. The core crate remains independent of Laravel.

## [0.5.0] - 2026-12-23

Requires `laravel-rust` 0.5 (was 0.4) and, with the `gravatar` feature, `laravel-rust-gravatar` 0.4 (was 0.3).

### Changed

- **Breaking:** requires `laravel-rust` 0.5 (was 0.4) and, with the `gravatar` feature, `laravel-rust-gravatar` 0.4 (was 0.3).

### Added

- A Discord community badge, a "Questions and help" contact in the issue chooser and `SUPPORT.md`.

### Fixed

- The install commands in the README and the guides name the current version.

### Migration from 0.4

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust = "0.4"
laravel-rust-avatar = "0.4"
```

After:

```toml
[dependencies]
laravel-rust = "0.5"
laravel-rust-avatar = "0.5"
```

If you use only `laravel-rust-avatar-core`, update it to `"0.5"`. The core crate remains independent of Laravel.

## [0.4.0] - 2026-12-17

Requires `laravel-rust` 0.4 (was 0.3).

### Changed

- **Breaking:** requires `laravel-rust` 0.4 (was 0.3).

### Migration from 0.3

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust = "0.3"
laravel-rust-avatar = "0.3"
```

After:

```toml
[dependencies]
laravel-rust = "0.4"
laravel-rust-avatar = "0.4"
```

If you use only `laravel-rust-avatar-core`, update it to `"0.4"`. The core crate remains independent of Laravel.

## [0.3.0] - 2026-12-14

### Added

- Optional `gravatar` feature with `AvatarManager::resolve_gravatar_or_svg` and
  `AvatarManager::resolve_gravatar_or_base64`. Confirmed hits return a Gravatar URL. Misses and
  probe failures use a local initials avatar.
- Gravatar group selection and separate TTLs for confirmed hits and misses. Existence cache keys
  contain a digest of the group and probe URL.

### Upgrade from 0.2

Bump `laravel-rust-avatar` and any direct `laravel-rust-avatar-core` dependency to `0.3`.
Enable `gravatar` to use the new helpers with `AvatarServiceProvider`.

## [0.2.1] - 2026-12-12

### Added

- PHP conformance fixtures for calling `setTheme` after attribute setters and for SVG output at invalid dimensions.

## [0.2.0] - 2026-12-11

Requires `laravel-rust` 0.3 (was 0.2).

### Changed

- **Breaking:** requires `laravel-rust` 0.3 (was 0.2).

### Migration from 0.1

Update both dependencies in `Cargo.toml`. Keep any existing feature flags.

Before

```toml
[dependencies]
laravel-rust = "0.2"
laravel-rust-avatar = "0.1"
```

After

```toml
[dependencies]
laravel-rust = "0.3"
laravel-rust-avatar = "0.2"
```

No changes to the service provider or rendering calls are needed.

## [0.1.0] - 2026-12-09

### Added

- `laravel-rust-avatar-core`, the framework-free half: initials, themes, byte-identical SVG,
  PNG, JPEG and WebP rendering, base64 data URIs, Gravatar URLs, watermarks, sprite sheets and the
  HD helpers of laravolt/avatar 8.0.2. A conformance suite compares it with 154 fixtures that PHP
  generated.
- `AvatarServiceProvider`, which registers the package settings, one `AvatarManager` per
  application, `HdAvatarService` (feature `hd`) and the MiniJinja functions `avatar_svg`,
  `avatar_base64` and `avatar_gravatar` (feature `minijinja`).
- `AvatarManager`: cached base64 images, rendering on the blocking thread pool with a bound on how
  many images are drawn at once, image responses with cache headers (private for a day by default;
  PHP's public year is opt-in), and placeholders.
- `HdAvatarService` and `HdAvatar`: file export, responsive sizes, cached URLs, storage statistics,
  cleanup by age, quota and duplicates, an API payload and a health check.
- The helper functions `create`, `svg`, `base64`, `gravatar`, `response` and `hd`.
- PHP's environment variables keep their names. `AVATAR_CACHE_STORE` and `AVATAR_MAX_RENDERS` are
  the port's own.
- `RenderLimits`, which refuse oversized work before it allocates: a long name, a large image, a
  big font size, many initials, a big font file, a wide sprite sheet, too many Gravatar
  parameters and a long batch are an `Error::LimitExceeded` (a `422`). The manager, the template
  functions and the HD service check a name before anything is computed for it.
- Fuzz targets for everything that takes names, colors, shapes, parameters and font files, under
  `fuzz/`, with their seed inputs.

### Changed

- `laravel-rust-avatar-core` declares `license = "MIT AND Apache-2.0"`: its code is MIT and the
  bundled Open Sans Bold font is Apache-2.0, with the licence text in `LICENSES/Apache-2.0.txt`.
