# laravel-rust-avatar

Initials avatars for Laravel for Rust, a port of [`laravolt/avatar`](https://github.com/laravolt/avatar): SVG, PNG, JPEG, WebP, base64 data URIs and Gravatar URLs.

Community package, not affiliated with Laravel.

The package turns a name or an email address into an avatar image: the initials on a colored circle
or square. Its SVG is byte for byte what the PHP package writes. Raster images come from a
pure-Rust renderer, so they differ from GD's pixel by pixel while keeping the format, the size, the
colors and the placement of the initials; the conformance suite compares both with fixtures that
PHP itself generated.

| If you want to… | Read |
| --- | --- |
| Install the package and render a first avatar | [Getting started](getting-started.md) |
| Understand initials, themes, output formats, caching and the template functions | [Avatars](avatars.md) |
| Store avatars on a disk and manage the files | [HD storage](hd-storage.md) |
| Solve a concrete task, such as an avatar route or a cleanup job | [Cookbook](cookbook.md) |
| Look up a setting, an environment variable or an error | [Configuration](configuration.md) |
| Move code from the PHP package | [Migrating from PHP](migrating-from-php.md) |
| Find out why an avatar doesn't render | [Troubleshooting](troubleshooting.md) |
| Know what the package guards against, and what is left to the application | [Security](security.md) |
