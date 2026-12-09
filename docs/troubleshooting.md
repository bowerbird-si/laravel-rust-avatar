# Troubleshooting

Each entry starts from what you see: an error message, a failed template, or an image that isn't what you expected.

## `no font is available for raster rendering`

**Cause.** PNG, JPEG and WebP need a font, and none is configured: the `bundled-fonts` feature is
off and `avatar.fonts` is empty. SVG images don't need a font and still work.

**Fix.** Turn the feature on (`bundled-fonts` is a default feature) or name font files in
`avatar.fonts`:

```rust
use laravel_rust_avatar::{AvatarSettings, FontSource};

let settings = config.section_mut::<AvatarSettings>();
settings.avatar.fonts = vec![FontSource::Path("resources/fonts/Inter-Bold.ttf".into())];
```

## `too many avatars are being rendered; try again shortly` (503)

**Cause.** Every render slot was taken for 10 seconds. The package rasterizes at most
`max_renders` images at a time, one per processor by default, so a burst of uncached raster
requests queues up.

**Fix.** Cache base64 images (`AvatarManager::to_base64` does), serve `avatar_svg` where a vector
image is enough, or raise `AVATAR_MAX_RENDERS` on a machine with spare capacity.

## `name bytes limit exceeded: 16385 > 16384` (422)

**Cause.** A limit of `avatar.limits` was crossed: the name's length, a dimension, the pixel
count, a font file, or a batch. The message names the limit and both numbers.

**Fix.** Pass shorter names or smaller sizes, or raise the limit in `avatar.limits`. A name is
limited in bytes, so an emoji counts for four.

## `invalid color` or `invalid shape` (422)

**Cause.** A color or shape that came from user input. PHP accepted any string and drew nothing
for it; the port refuses it.

**Fix.** Map the input to a known value before you call the package: colors are hex, `rgb()`,
`rgba()` or a CSS color name, and the shapes are `Shape::Circle` and `Shape::Square`.

## A template fails with `unknown keyword argument`

**Cause.** `avatar_svg` or `avatar_base64` got an option they don't have.

**Fix.** Use one of `width`, `height`, `shape`, `background`, `foreground`, `border_size`,
`border_color`, `border_radius`, `chars`, `font_size`, `font_family`, `theme` and `responsive`.
`avatar_gravatar` passes every other keyword on to Gravatar.

## A template fails with `` `name` is missing ``

**Cause.** The name argument was undefined or `none`, for example `avatar_svg(user.name)` for a
user without a name.

**Fix.** Pass a value, such as `avatar_svg(user.name if user.name else "Anonymous")`.

## `avatar storage failed` with `this disk has no public URL`

**Cause.** The storage disk has no URL for its files. The default `local` disk is mounted
privately in Laravel for Rust.

**Fix.** Store on a public disk: `AVATAR_STORAGE_DISK=public`, or a disk with a public URL such as
an S3 disk.

## The application doesn't start

The provider checks its settings when the application boots, and the error names the problem:

| Message contains | Cause and fix |
| --- | --- |
| ``cache store `…` isn't defined`` | `cache_store` or `AVATAR_CACHE_STORE` names a store that isn't configured. |
| ``the avatar storage directory `…` must be a relative path`` | `hd.storage.directory` is absolute, empty or has `..` or `.` segments. |
| ``the avatar export path `…` must be a relative path`` | The same for `hd.export_path`. |
| `the avatar settings are invalid` | A value in `avatar` is invalid; the message says which. |
| ``the environment is invalid: `AVATAR_…` is set to `` | An environment variable has a value that doesn't fit its setting. |

## The PNG differs from PHP's

**Cause.** Expected. Raster images are drawn in pure Rust, with anti-aliasing, where PHP draws
with GD or ImageMagick. The format, the size, the colors and the placement of the initials match.

**Fix.** Compare the SVG when you need byte equality; for the same settings it is byte for byte
PHP's. To compare raster images, compare decoded pixels.

## The SVG differs from PHP's

**Cause.** The SVG depends on the settings: the theme, the palettes and the font size. PHP's
published config and the port's defaults are the same, but an application that changed
`config/laravolt/avatar.php` must change `AvatarSettings.avatar` the same way.

**Fix.** Compare the settings on both sides, then the name's bytes.

## An avatar is rendered again although the cache is on

**Cause.** The default cache store keeps values in the process's memory: each process has its own,
and they're gone after a restart. The keys also differ from PHP's, so a cache that PHP filled is
not reused.

**Fix.** Use a shared store, such as `redis` or `database`, in every process that renders, and set
it with `AVATAR_CACHE_STORE` if it isn't the application's default store.

## Questions

**How do I show a Gravatar when there is one, and initials otherwise?**
Build the Gravatar URL with `avatar.to_gravatar_with([("d", "404")])`. Gravatar answers `404` when
it has no image for the hash; the package never calls Gravatar itself.

**How do I get initials for a right-to-left name?**
With `avatar.rtl` on, every name is reversed before the initials are taken. When only some names
are right-to-left, set a generator that decides per name; see
[Custom initials](cookbook.md#a-custom-initials-generator).

**Can I use another font?**
Yes: list font files in `avatar.fonts`. Each name picks one of them, always the same, for its
raster image.
