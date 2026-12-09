# Migrating from PHP

This page maps each laravolt/avatar call and config key to its Rust equivalent, lists every deliberate difference, and names the traps.

The package follows laravolt/avatar 8.0.2. Its SVG is byte for byte PHP's for every input the
PHP-generated fixtures cover (names in every script, themes, borders, sizes, Gravatar URLs); raster
images keep the format, size, colors and the placement of the initials. Every ability of the PHP
package is in [`parity.toml`](https://github.com/bowerbird-si/laravel-rust-avatar/blob/main/parity.toml),
covered by a test or listed as a difference.

## Setup

PHP resolves an `Avatar` from the container and mutates it:

```php
$avatar = Avatar::create('Andi Budiman')->setShape('square')->toSvg();
```

Rust registers a provider once and gives every handler the application's `AvatarManager`. An
avatar is a value: setters return a changed copy.

```rust
use laravel::container::Inject;
use laravel_rust_avatar::{AvatarManager, Shape};

async fn card(avatars: Inject<AvatarManager>) -> laravel::Result<String> {
    let avatar = avatars.create("Andi Budiman")?;
    let avatar = avatar.set_shape(Shape::Square);
    Ok(avatar.to_svg())
}
```

## Calls

| PHP | Rust |
| --- | --- |
| `Avatar::create($name)` | `manager.create(name)?` in a handler; `laravel_rust_avatar::create(name).await?` anywhere in the application; `factory.create(name)` on a factory |
| `->setDimension($width, $height)` | `avatar.set_dimension(width, height)`; `set_dimension(width, None)` for a square |
| `->setShape('square')` | `avatar.set_shape(Shape::Square)` |
| `->setBackground($color)`, `->setForeground($color)` | `avatar.set_background(Color::parse(color)?)`, `set_foreground(..)` |
| `->setBorder($size, $color, $radius)` | `avatar.set_border_with_radius(size, Color::parse(color)?, radius)` |
| `->setChars($n)`, `->setFontSize($size)`, `->setFontFamily($family)` | `set_chars(n)`, `set_font_size(size)`, `set_font_family(family)` |
| `->setFont($path)` | `avatar.set_font(Font::from_path(path, &limits)?)` |
| `->setTheme($name)`, `->setTheme(['*'])` | `avatar.set_theme(name)`, `avatar.set_theme_names(["*"])` |
| `->setResponsive()` | `avatar.set_responsive(true)` |
| `->getInitial()`, `->getBackground()`, `->getForeground()`, `->getShape()` | `avatar.initials()`, `background()`, `foreground()`, `shape()`; `width()`, `height()`, `border()`, `font_size()` and `font_family()` are the port's own |
| `->toSvg()` | `avatar.to_svg()`; in a template `{{ avatar_svg(name) }}` |
| `->toBase64()`, `(string) $avatar` | `manager.to_base64(&avatar).await?`, which caches; `avatar.to_base64()?` on a bare avatar doesn't |
| `->save($path)` | `avatar.save(path)?`; the format comes from the extension |
| `->getImageObject()` | `avatar.render()?`, the RGBA pixels; `.encode(format, quality)?` gives PNG, JPEG or WebP bytes |
| `->toGravatar()`, `->toGravatar(['d' => 'mp'])` | `avatar.to_gravatar()`, `avatar.to_gravatar_with([("d", "mp")])` |
| `Avatar::create($name)->toGravatar()` in a template | `{{ avatar_gravatar(user.email, d="identicon") }}` |
| `->setGenerator(new MyGenerator)` | `AvatarServiceProvider::new().generator(..)` when the provider is registered |

`Color::parse` accepts hex, `rgb()`, `rgba()` and CSS color names, and fails on anything else, where
PHP accepted every string.

## HD storage

PHP's HD classes take a config array and return arrays or throw. Rust has one service,
`HdAvatarService`, with typed results. Take it in a handler with `Inject<HdAvatarService>`.

| PHP | Rust |
| --- | --- |
| `new HDAvatarResponse($config)`, `->createHD($name)` | `service.create(name)?`, an `HdAvatar` |
| `->setHDMode(false)`, `->setQuality('jpg', 80)`, `->setResponsiveSize('tiny', 32, 32, 12)` | `hd.set_hd_mode(false)`, `hd.set_quality(ImageFormat::Jpeg, 80)`, `hd.set_responsive_size("tiny", ResponsiveSize::new(32).font_size(12.0))` |
| `->export('png')`, `->exportMultiple(['png', 'jpg'])` | `hd.export(ImageFormat::Png).await?`, `hd.export_multiple(&[..]).await?`, returning the stored files |
| `->exportResponsive('png')` | `hd.export_responsive(ImageFormat::Png).await?` |
| `->getExportedFiles()`, `->clearExportedFiles()` | `hd.exported_files()`, `hd.clear_exported_files()` |
| `->getCachedUrl('png', 'small')` | `hd.cached_url(ImageFormat::Png, Some("small")).await?` |
| `->toResponse('png')` | `manager.to_response(&avatar, &ResponseOptions::public_for_one_year()).await?` |
| `->toPlaceholder()` | `hd.to_placeholder().await?` |
| `->batchExport($names, 'png', 'small')` | `service.batch_export(&names, &sizes, &options, Some("small")).await?` |
| `->cleanup(30)`, `->getStorageStats()` | `service.cleanup(Duration::from_secs(30 * 86_400)).await?`, `service.storage_stats().await?` |
| `new HDAvatar($config)`, `->createAndExport($name, 'png')` | `service.create_and_export(name, &options).await?` |
| `->batchCreateAndExport($names, 'png')` | `service.batch_create_and_export(&names, &options).await?` |
| `->exportAllFormats($name)` | `service.export_all_formats(&avatar).await?` |
| `->createSpriteSheet($name, $variations, 'png')` | `service.create_sprite_sheet(&avatar, &sheet, &options).await?` |
| `->storeOptimized($name, 'png')` | `service.store_optimized(&avatar, &options).await?`, then `service.stored_url(&file).await?` |
| `->getCachedOrGenerate($name, 'png')` | `service.cached_or_generate(&avatar, &options).await?` |
| `->configureStorage($disk, $dir, $mb)`, `->setMaxFileAge($days)` | The `hd.storage` settings: `disk`, `directory`, `max_storage_mb`, `max_age_days` |
| `->performCleanup()` | `service.perform_cleanup().await?` |
| `->getStorageStatistics()` | `service.storage_stats().await?` |
| `->getAvatarInfo($name)` | `service.create(name)?.info()` |
| `->optimizeStorage()` | `service.optimize_storage().await?` |
| `->healthCheck()` | `service.health_check().await` |
| `->apiResponse($name, 'png', 'small')` | `service.api_response(name, &options, Some("small")).await?` |

## Config keys

`config/laravolt/avatar.php` becomes `AvatarSettings.avatar` and `config/laravolt/avatar-hd.php`
becomes `AvatarSettings.hd`. The keys keep their names, in snake case: `fontSize` is `font_size`,
`backgrounds` stays `backgrounds`. PHP's environment variables keep their names too;
[Configuration](configuration.md#environment-variables) lists them.

| PHP config | Rust setting |
| --- | --- |
| `laravolt.avatar.shape`, `width`, `height`, `chars`, `fontSize`, `fontFamily` | `avatar.shape`, `avatar.width`, `avatar.height`, `avatar.chars`, `avatar.font_size`, `avatar.font_family` |
| `laravolt.avatar.ascii`, `uppercase`, `rtl`, `responsive` | `avatar.ascii`, `avatar.uppercase`, `avatar.rtl`, `avatar.responsive` |
| `laravolt.avatar.fonts`, `backgrounds`, `foregrounds`, `border` | `avatar.fonts`, `avatar.backgrounds`, `avatar.foregrounds`, `avatar.border` |
| `laravolt.avatar.theme`, `themes` | `avatar.theme`, `avatar.themes` |
| `laravolt.avatar.generator` | `AvatarServiceProvider::generator(..)` |
| `laravolt.avatar.cache.enabled`, `key_prefix`, `duration` | `avatar.cache.enabled`, `avatar.cache.key_prefix`, `avatar.cache.duration` |
| `laravolt.avatar.hd.enabled`, `width`, `height`, `fontSize`, `quality` | `hd.enabled`, `hd.width`, `hd.height`, `hd.font_size`, `hd.quality` |
| `laravolt.avatar.hd.responsive_sizes`, `export.path` | `hd.responsive_sizes`, `hd.export_path` |
| `laravolt.avatar.hd.storage.disk`, `directory`, `max_storage_mb`, `max_age_days` | `hd.storage.disk`, `hd.storage.directory`, `hd.storage.max_storage_mb`, `hd.storage.max_age_days` |

The port adds two settings PHP doesn't have: `cache_store` (the cache store of the base64 images) and
`max_renders` (how many images are rasterized at once).

## Deliberate differences

Every `diverged` row of `parity.toml`, with what to do instead:

- **HD methods that throw in PHP return images.** With Intervention Image 4, PHP's `toResponse()`,
  `toPlaceholder()`, `export()`, `exportResponsive()`, `batchExport()` and `exportImage()` fail.
  Code that caught those errors can call the Rust methods and use the result.
- **The watermark stays on the image**; `opacity` keeps PHP's meaning and default (`0.3`).
- **Colors and shapes are validated.** `Color::parse` and `Shape` reject what PHP drew as an
  empty or broken image. Map user input before you pass it.
- **Gravatar parameters are percent-encoded.** A value with `&` or `=` can no longer add a
  parameter.
- **Batches are bounded** by `limits.max_batch_size`, and names, sizes and fonts by the other
  limits. Raise them in `avatar.limits` if you need more.
- **`getAttribute($key)` becomes typed getters**, and initials are current right after `create`.
- **The initials generator is set in code**, not by a config class name.
- **HD storage returns files.** `store_optimized` returns a `StoredFile`; call `stored_url` for the
  URL. The disk, directory and quota are settings.
- **A store doesn't run the cleanup.** Call `perform_cleanup` from a scheduled task. Nothing is
  compressed, and `getStorageMetrics()` has no equivalent: `storage_stats` counts the files.
- **`healthCheck()` really checks** the disk and the cache store, and can answer `degraded` or
  `unhealthy`. `getAvatarInfo()` returns the current initials.
- **Hashes are SHA-256, not MD5**: file names (16 hex characters instead of 8), cache keys and the
  `ETag`.
- **Image responses are private by default.** PHP's HD `toResponse()` sends
  `Cache-Control: public, max-age=31536000`; the port sends `private, max-age=86400` unless you
  choose `ResponseOptions::public_for_one_year()`.
- **HD files live on one disk.** `cleanup()`, `export_stats()` and the storage methods all use the
  configured storage disk (`hd.storage.disk`), where PHP's `cleanup()` and `getStorageStats()` read
  the export path on the default disk.
- **Bulk and responsive exports are separate methods.** `bulkExport()` becomes
  `batch_store_optimized` (files under the storage directory, as `storeOptimized()` writes them,
  not in a directory of your choice) or `batch_create_and_export`; `exportResponsiveSizes()`
  becomes `export_responsive_sizes`, which returns the images, or `export_responsive`, which
  writes them under the export path.
- **The URL cache holds a path.** PHP's `getCachedOrGenerate()` caches the URL string; the port
  caches the file's path and builds the URL from the disk for each request, so each host gets
  its own.
- **A font that can't be read is an error.** PHP's `setFont()` silently keeps the previous font
  when the path isn't a file; `Font::from_path` returns the error.
- **Only Open Sans Bold is bundled.** laravolt/avatar's `rockwell.ttf` is proprietary. Configure
  fonts with `avatar.fonts` if you need another one.
- **The `driver` is ignored**: there is one renderer, so `gd` and `imagick` give the same image.
- **Lumen is PHP-only**; the port has one provider.
- **config-hd.php's unused keys are ignored**, as they are in PHP, `hd_themes` included.
  `info()` and the other HD payloads keep PHP's keys, with the differences the README lists.

## Traps

- **A cache filled by PHP is not reused.** The cache keys differ, so after the switch every base64
  avatar is rendered once more. Plan for that, or flush the old keys.
- **Files written by PHP are not recognized.** Stored files are named after a different hash, so
  the port writes its own files next to PHP's. Run `perform_cleanup` once to remove the duplicates.
- **The default disk has no public URL.** PHP's HD layer uses the `local` disk too, and
  `Storage::url()` there returns a path that isn't served. Set `AVATAR_STORAGE_DISK` to a public
  disk before you use a method that returns a URL.
- **Rendering is asynchronous.** PHP's `toBase64()` blocks; the manager's `to_base64` is `async`
  and must be awaited.
- **Raster bytes differ from GD's.** Tests that compare PNG bytes with a stored image fail. Compare
  the SVG, or decoded pixels.
- **Uppercasing stays ASCII-only**, as PHP's `strtoupper()` does. For full Unicode casing, set a
  `DefaultGenerator::new().uppercase(Uppercase::Unicode)` generator.
