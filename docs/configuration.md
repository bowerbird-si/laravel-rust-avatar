# Configuration

The package reads one settings section, `AvatarSettings`, and the environment variables that PHP's config files read.

## Change the settings

In the application's `with_config` callback, change the fields you need. A field keeps the rest of
its defaults:

```rust
use laravel::Application;
use laravel_rust_avatar::AvatarSettings;

let builder = Application::configure().with_config(|config, _| {
    let settings = config.section_mut::<AvatarSettings>();
    settings.avatar.shape = laravel_rust_avatar::Shape::Square;
    settings.avatar.width = 64;
    settings.hd.storage.disk = Some("public".into());
});
```

## The settings

`avatar` is what PHP's `config/laravolt/avatar.php` holds, and
`hd` what `config/laravolt/avatar-hd.php` holds.

### `avatar`

| Field | Default | What it sets |
| --- | --- | --- |
| `shape` | `Circle` | The outline. |
| `width`, `height` | `100`, `100` | The size in pixels. |
| `chars` | `2` | How many initials, at most. |
| `font_size` | `48` | The font size of the initials, in pixels. It doesn't change with the size, so set it together with `width` and `height`. |
| `font_family` | `None` | A `font-family` for the SVG text. |
| `uppercase`, `ascii`, `rtl` | `false`, `false`, `false` | The initials rules; see [Avatars](avatars.md#initials). |
| `responsive` | `false` | An SVG with only a `viewBox`. |
| `backgrounds`, `foregrounds` | the `colorful` theme's lists | The colors picked from by name. |
| `fonts` | Open Sans Bold | The fonts picked from by name. |
| `border` | 1 pixel in the background color | The border. |
| `theme` | `colorful` | The theme or themes to use. |
| `themes` | the built-in themes | The named themes that `set_theme` accepts. |
| `cache` | on, prefix `avatar_`, 86,400 seconds | The base64 cache; see [Avatars](avatars.md#caching-base64-images). |
| `limits` | see below | What stops oversized work. |

`limits` is a `RenderLimits`:

| Limit | Default |
| --- | --- |
| `max_dimension` | `2048` pixels |
| `max_pixels` | `4_194_304` (2048 × 2048) |
| `max_name_bytes` | `16_384` |
| `max_font_size` | `1024` pixels; a glyph is drawn whole before it is clipped |
| `max_chars` | `16` initials |
| `max_font_bytes` | `16_777_216` (16 MiB per font file) |
| `max_sprite_variations` | `64` |
| `max_batch_size` | `1000` items: names in a batch, responsive sizes, or formats |
| `max_gravatar_params` | `32` parameters; they are sorted |
| `max_gravatar_bytes` | `4096` bytes in the Gravatar keys and values together |

### `hd`

| Field | Default | What it sets |
| --- | --- | --- |
| `enabled` | `true` | Whether a new HD avatar is 512 × 512 with font size 192. |
| `width`, `height`, `font_size` | `512`, `512`, `192.0` | The HD size. |
| `quality` | PNG 95, JPEG 90, WebP 85 | The encoder quality per format. Only JPEG uses it: PNG and WebP are written lossless. |
| `export_path` | `avatars` | Where `HdAvatar::export` writes, relative to the disk's root. |
| `responsive_sizes` | `thumbnail` 64, `small` 128, `medium` 256, `large` 512, `xl` 768, `xxl` 1024 | The named sizes of the HD functions. |
| `storage` | see [HD storage](hd-storage.md) | The disk, the directory and the quotas of the stored files. |

### `cache_store` and `max_renders`

| Field | Default | What it sets |
| --- | --- | --- |
| `cache_store` | `None` | The cache store of the base64 images and the stored-file URLs. `None` is the application's default store. |
| `max_renders` | `0` | How many images are rasterized at once. `0` is one per processor. |

The application answers `503` ([`Error::Busy`]) to a render that waits longer than 10 seconds for a
free slot.

[`Error::Busy`]: https://docs.rs/laravel-rust-avatar/latest/laravel_rust_avatar/enum.Error.html#variant.Busy

## Environment variables

PHP's config files read these variables, and the port reads them with the same names. A value set in
the environment replaces the setting; an unset variable keeps the default.

| Variable | Sets | Example |
| --- | --- | --- |
| `AVATAR_CACHE_ENABLED` | `avatar.cache.enabled` | `false` |
| `AVATAR_CACHE_DURATION` | `avatar.cache.duration`, in seconds | `3600` |
| `AVATAR_HD_ENABLED` | `hd.enabled` | `false` |
| `AVATAR_HD_WIDTH`, `AVATAR_HD_HEIGHT` | `hd.width`, `hd.height` | `256` |
| `AVATAR_HD_FONT_SIZE` | `hd.font_size` | `96` |
| `AVATAR_HD_PNG_QUALITY`, `AVATAR_HD_JPG_QUALITY`, `AVATAR_HD_WEBP_QUALITY` | `hd.quality` | `80` |
| `AVATAR_EXPORT_PATH` | `hd.export_path` | `exports/avatars` |
| `AVATAR_MAX_AGE_DAYS` | `hd.storage.max_age_days` | `7` |
| `AVATAR_MAX_STORAGE_MB` | `hd.storage.max_storage_mb` | `0` for no limit |
| `AVATAR_STORAGE_DISK` | `hd.storage.disk` | `public` |

The package also reads these variables:

| Variable | Sets | Example |
| --- | --- | --- |
| `AVATAR_CACHE_STORE` | `cache_store` | `redis` |
| `AVATAR_MAX_RENDERS` | `max_renders` | `4` |

With the `gravatar` feature enabled:

| Variable | Field | Default |
| --- | --- | --- |
| `AVATAR_GRAVATAR_GROUP` | `gravatar_group` | `default` |
| `AVATAR_GRAVATAR_POSITIVE_TTL` | `gravatar_positive_ttl` | 86,400 seconds (one day) |
| `AVATAR_GRAVATAR_NEGATIVE_TTL` | `gravatar_negative_ttl` | 900 seconds (15 minutes) |

The two TTLs use `cache_store`. A TTL of zero disables caching for that result.
The group controls both the request to Gravatar and the displayed image. To define a group,
edit `GravatarConfig` from `laravel-rust-gravatar` in the application configuration. The avatar
provider loads this section when the feature is enabled. An unknown group yields local initials.

`IMAGE_DRIVER` has no effect: there is one renderer, and the `avatar` setting `driver` is accepted
and ignored.

A variable with a value that doesn't fit, such as `AVATAR_HD_WIDTH=wide`, stops the application
from starting and names the variable.

## Cargo features

| Feature | Default | What it adds |
| --- | --- | --- |
| `bundled-fonts` | on | Open Sans Bold, the font of raster images. Without it, set `avatar.fonts` or every raster image fails with `Error::NoFont`. |
| `minijinja` | on | The template functions `avatar_svg`, `avatar_base64` and `avatar_gravatar`. |
| `hd` | on | `HdAvatarService` and `HdAvatar`. |
| `gravatar` | off | [Gravatar-first lookup](cookbook.md#try-gravatar-before-rendering-initials) with local SVG or PNG fallback. |

## Errors

The crate's methods return [`Error`]. In a handler, `?` turns it into an HTTP error with the status
of its variant:

| Variant | Status | When |
| --- | --- | --- |
| `InvalidColor`, `InvalidShape`, `UnsupportedFormat` | `422` | A color, a shape or a format that doesn't exist. |
| `Config` | `422` | A setting or an override is invalid. |
| `LimitExceeded` | `422` | A name, a size, a font size, a count, a font file, the Gravatar parameters or a batch is over `limits`. |
| `UnknownResponsiveSize` | `422` | No responsive size has that name. |
| `Busy` | `503` | Every render slot was taken for 10 seconds. |
| `NoFont`, `Font` | `500` | Raster rendering without a usable font. |
| `Encode`, `Render`, `Io` | `500` | Drawing, encoding or a file failed. |
| `Cache` | `500` | The cache store couldn't be read or written. |
| `Storage` | `500` | The disk couldn't be read, written or listed, or it has no public URL. |

[`Error`]: https://docs.rs/laravel-rust-avatar/latest/laravel_rust_avatar/enum.Error.html
