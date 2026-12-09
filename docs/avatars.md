# Avatars

An avatar is a name turned into an image: its initials on a colored circle or square. This page explains how the initials, the colors and the size are chosen, how each output format behaves, and what the template functions accept.

## From a name to an avatar

`AvatarFactory` holds the settings. Its `create` method returns an `Avatar` for one name, with the
initials, the colors and the font already chosen:

```rust
use laravel_rust_avatar_core::{AvatarConfig, AvatarFactory, Shape};

fn main() -> Result<(), laravel_rust_avatar_core::Error> {
    let avatars = AvatarFactory::new(AvatarConfig::laravel_defaults())?;
    let avatar = avatars
        .create("Joko Widodo")
        .set_shape(Shape::Square)
        .set_dimension(64, None);

    assert_eq!(avatar.initials(), "JW");
    let svg = avatar.to_svg();
    assert!(svg.starts_with("<svg "));
    Ok(())
}
```

Inside an application, don't build a factory: take the application's `AvatarManager` and call its
`create` method. It uses the configured settings and checks the name against the limits.

The setters return the avatar, so calls chain. Each one changes one thing:

| Setter | Changes |
| --- | --- |
| `set_dimension(width, height)` | The size in pixels. `height` may be `None` or `Some(0)` for a square. |
| `set_shape(Shape::Circle \| Shape::Square)` | The outline. |
| `set_background(color)`, `set_foreground(color)` | The fill and the initials' color. |
| `set_border(size, color)`, `set_border_radius(radius)` | A border and, for a square, its corner radius. |
| `set_chars(count)`, `set_font_size(size)`, `set_font_family(family)`, `set_font(font)` | The initials and the font. |
| `set_theme(name)` | A named theme from the settings. |
| `set_responsive(bool)` | Whether the SVG has only a `viewBox`, so it scales to its container, instead of fixed dimensions. |

## Initials

The default generator follows PHP's rules. With the published settings (`chars = 2`, uppercase off):

- One word gives its first letters: `Fulan` gives `Fu`.
- Several words give the first letter of each, up to `chars`: `Bayu Hendra` gives `BH`, and
  `Fulan John Doe` gives `FJ`.
- An email address gives the initials of the part before the `@`, split on dots: the local part
  `adi.budi` gives `ab`.
- With `ascii` on, accented letters become ASCII first: `Élodie Müller` gives `EM`.
- With `rtl` on, the initials are reversed, so `sabil karim` gives `ks`.

An empty name has no initials and still gets a color. The same name always gives the same avatar:
the background, the foreground and the font are picked by a sum of the name's bytes, as in PHP.

To use your own rule, implement `InitialsGenerator` or pass a closure, and set it when you register
the provider. The [Cookbook](cookbook.md#a-custom-initials-generator) has a recipe.

## SVG

`to_svg()` returns a string. For every name, theme, border and size the PHP-generated fixtures
cover, it is byte for byte what PHP's `toSvg()` returns:
the same attributes in the same order, with PHP's number formatting and escaping. The SVG is safe
to inline in HTML: colors are validated, the shape is one of two values, initials are escaped, and
control characters that XML forbids are removed.

An invalid color, an unknown shape or a name over the limit is an error, not a broken image. See
[Configuration](configuration.md#errors) for the error variants.

## PNG, JPEG and WebP

`render()` draws the avatar and returns the RGBA pixels; `to_base64()`, `save(path)` and
`export_image(options)` encode them. Raster images need a font: the `bundled-fonts` feature embeds
Open Sans Bold, and `AvatarConfig::fonts` names other files.

The pixels differ from PHP's, because PHP draws with GD or ImageMagick and the port draws in pure
Rust with anti-aliasing. The format, the size, the colors, the transparent corners and the position
of the initials match within 3 pixels; the conformance suite checks that against PHP's own renders.
The port writes non-interlaced PNG, baseline JPEG and lossless WebP.

In an application, rendering runs on the blocking thread pool, at most `AVATAR_MAX_RENDERS` images at
a time. A request that waits longer than 10 seconds for a free slot gets [`Error::Busy`], a `503`.

[`Error::Busy`]: https://docs.rs/laravel-rust-avatar/latest/laravel_rust_avatar/enum.Error.html#variant.Busy

## Caching base64 images

`AvatarManager::to_base64` returns the avatar as a `data:image/png;base64,…` URI. With caching on
(the default), it stores the URI in the application's cache store under the avatar's `cache_key()`
and returns the stored one on later calls, until `cache.duration` passes. Only strings are trusted:
any other stored value is replaced. A duration of zero stores nothing, as PHP's
`put($key, $value, 0)` does. The cache store is the application's default store, or the one that
`cache_store` names.

```rust
use laravel::container::Inject;
use laravel_rust_avatar::AvatarManager;

async fn card(avatars: Inject<AvatarManager>) -> laravel::Result<String> {
    let avatar = avatars.create("Citra")?;
    Ok(avatars.to_base64(&avatar).await?)
}
```

The template function `avatar_base64` doesn't use the cache: it draws on the thread that renders
the template, under the same render limit. When every slot is taken it fails the template at
once, where the manager waits up to ten seconds and then answers `503`. For a page with many
avatars, or for caching, pass the manager's result to the view.

## Image responses

`AvatarManager::to_response` returns the encoded image as a response with `Content-Type`,
`Cache-Control`, `Expires`, `Last-Modified` and an `ETag`; a `no-store` response has no `Expires`.
`ResponseOptions` sets the format, the JPEG quality and the caching:

| Options | `Cache-Control` | Use |
| --- | --- | --- |
| `ResponseOptions::new(format)` | `private, max-age=86400` | The default: the browser keeps it for a day. |
| `ResponseOptions::public_for_one_year()` | `public, max-age=31536000` | PHP's `toResponse()`. Only for a URL that changes when the image does. |
| `.cache_control(CacheControl::NoStore)` | `no-store` | Avatars that must not be kept. |

An avatar route that should be cacheable for long needs a URL that contains the image's inputs, for
example the name and the size. See the [Cookbook](cookbook.md#an-avatar-route).

## Gravatar

`to_gravatar()` returns the Gravatar URL of the name: `https://www.gravatar.com/avatar/<hash>`, where
the hash is the SHA-256 of the trimmed, ASCII-lowercased name, as PHP 8 does. A width other than
zero adds `?s=<width>`. `to_gravatar_with([("d", "identicon"), ("r", "pg")])` adds parameters and
returns a `Result`: a parameter named `s` replaces the width. Keys are sorted as PHP's `ksort()`
sorts them, numbers as numbers (exactly when both are integers of `i64` range), and keys and
values are percent-encoded where PHP writes them raw. A set past
`limits.max_gravatar_params` keys or `limits.max_gravatar_bytes` bytes is an `Error::LimitExceeded`,
because sorting grows with the square of the count.

Gravatar never sees a name of yours that you don't put in the URL's hash. To use Gravatar only when
it has an image for the address, call `to_gravatar_with([("d", "404")])` and check for a `404` yourself.

## Template functions

With the `minijinja` feature, the provider registers three functions. They build the avatar from
the application's settings, like the manager does.

| Function | Returns |
| --- | --- |
| `avatar_svg(name, …)` | The SVG, marked safe, so it prints as markup. |
| `avatar_base64(name, …)` | A PNG data URI. It is drawn on the calling thread and not cached. |
| `avatar_gravatar(name, …)` | The Gravatar URL. It is escaped like any string. |

`name` is a string; other values are shown as MiniJinja displays them, where PHP casts values to
strings. A name is checked against `limits.max_name_bytes` before anything is copied for it.

`avatar_svg` and `avatar_base64` take keyword options named after the setters: `width`, `height`,
`shape`, `background`, `foreground`, `border_size`, `border_color`, `border_radius`, `chars`,
`font_size`, `font_family`, `theme` and `responsive`. `avatar_gravatar` applies those options to the
avatar and passes every other keyword on as a Gravatar parameter.

```jinja
{{ avatar_svg(user.name, width=96, height=48, shape="square", background="#123456") }}
{{ avatar_gravatar(user.email, width=64, d="identicon") }}
```

An unknown option, a value of the wrong type, or an unknown color or shape fails the template with
a message that names the option, or the value for a color or shape. The `theme` option is applied
first, so an explicit option wins, and `height` on its own keeps the width.

An option may be at most 128 bytes of text (256 for `font_family`), and `width`, `height`,
`border_size`, `border_radius` and `chars` must be numbers, not `true` or `false`. Gravatar
parameters are limited to `limits.max_gravatar_params` keys and `limits.max_gravatar_bytes` bytes,
as `to_gravatar_with` limits them.
