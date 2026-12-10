# laravel-rust-avatar

Initials avatars for Laravel for Rust, ported from `laravolt/avatar`: SVG, PNG, JPEG, WebP, base64 URIs and Gravatar.

Community package, not affiliated with Laravel.

The package turns a name or an email address into an avatar image: the initials on a colored circle
or square. Its SVG is byte for byte what the PHP package writes, which a conformance suite checks
against fixtures that PHP itself generated. Raster images come from a pure-Rust renderer, so they
differ from GD's pixel by pixel while keeping the format, the size, the colors and the placement of
the initials.

## Start

| If you want to… | Read |
| --- | --- |
| Install the package and render a first avatar | [Getting started](getting-started.md) |
| Look up settings, environment variables and errors | [Configuration](configuration.md) |

## Guides

| If you want to… | Read |
| --- | --- |
| Customize initials, themes, formats, caching and template functions | [Avatars](avatars.md) |
| Store HD avatars on disk with responsive sizes and cleanup | [HD storage](hd-storage.md) |
| Review SVG safety, limits and application responsibilities | [Security](security.md) |

## Cookbook

| If you want to… | Read |
| --- | --- |
| Follow tested recipes for avatar routes, caching and cleanup jobs | [Cookbook](cookbook.md) |

## Reference

| If you want to… | Read |
| --- | --- |
| Diagnose rendering, cache, font and storage failures | [Troubleshooting](troubleshooting.md) |

## Migrating

| If you want to… | Read |
| --- | --- |
| Move code and configuration from `laravolt/avatar` in PHP | [Migrating from PHP](migrating-from-php.md) |
