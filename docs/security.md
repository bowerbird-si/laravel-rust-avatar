# Security

This page explains what the avatar package guards against when it draws names that users typed, and what is left to the application.

The package draws text into images, runs no external program and
writes files only to the disk you name. The assets that can be attacked are the process's memory
and CPU, the files on that disk, and the pages that show the avatar.

## Trust boundaries

| Input | Where it comes from | What the package does with it |
| --- | --- | --- |
| The name | Your users, usually | Draws its initials, escaped, inside the SVG or onto pixels. |
| Colors, shapes and sizes | Your code, or mapped user input | Validates them, and refuses what isn't valid. |
| Font files | Your configuration | Reads them from paths you name, up to a size limit; a font that doesn't parse is an error. |
| The cache store and the storage disk | Your configuration | Reads and writes keys and files under fixed prefixes. |

A name never reaches a file path, a template or a URL unescaped.

## What the package enforces

- **Limits before allocation.** A name longer than `limits.max_name_bytes`, a side over
  `limits.max_dimension`, more pixels than `limits.max_pixels`, a font size over
  `limits.max_font_size`, more initials than `limits.max_chars`, a font file over
  `limits.max_font_bytes`, a sprite sheet with more variations than
  `limits.max_sprite_variations`, Gravatar parameters past `limits.max_gravatar_params` or
  `limits.max_gravatar_bytes`, and a batch longer than `limits.max_batch_size` are refused with
  `Error::LimitExceeded` before anything is drawn. In a handler they answer `422`.
- **Checked entry points.** `AvatarManager::create`, the template functions and the HD service
  check a name's length before anything is copied or computed for it, and check a count of
  initials before the initials are made. A template option may be 128 bytes of text (256 for
  `font_family`), an integer option must be a number, and a Gravatar parameter's value is bounded
  before it is copied. The core's `AvatarFactory::create` and `Avatar::with_name` don't check:
  use `try_create` and `try_with_name`, or `Avatar::check_limits`, for a name that isn't trusted.
  A template error fails the template; it has no HTTP status of its own.
- **A glyph stays within budget.** A glyph is drawn only when its pixel box meets the canvas,
  covers no more than nine em squares, and no more than 4,194,304 pixels whatever the font's own
  scale.
- **Bounded rendering.** At most `max_renders` images are rasterized at a time, on the blocking
  thread pool, so one request can't take every thread. A render that waits 10 seconds for a slot
  fails with `Error::Busy` (`503`) instead of queueing without end. The template function
  `avatar_base64` draws on the thread that renders the template, and fails the template at once
  when every slot is taken.
- **SVG that is safe to inline.** Colors are parsed, so nothing but a color can enter an attribute;
  the shape is one of two values; the initials are escaped as XML text; control characters that XML
  forbids are removed. That is why `avatar_svg` marks its result safe.
- **Storage paths that stay inside their directories.** The export path and the storage directory
  must be relative and free of `..` segments: the provider refuses them when the application
  starts, and a service built directly checks them at the first operation that uses them. Stored
  files are named after a sanitized name and a hash, so a name can't choose where a file lands.
  The cleanup methods list only those two directories, and they remove every file in them that
  is old enough, too large for the quota, or a duplicate: keep nothing else there. The core's
  `Avatar::save` writes to the path the caller gives it, as PHP's `save()` does.
- **Hashes are SHA-256.** File names, cache keys and the `ETag` of an image response use SHA-256.
  A stored file's identity is the avatar's full digest with the format and the quality the encoder
  receives; the cache holds the file's path, never a URL, and the URL is built from the disk for
  each request.

## What the application must still do

- **Escape everything else.** The package escapes the SVG. A name that you print elsewhere, in a
  page, a header or a log, needs the escaping that place requires.
- **Allow data URIs in your CSP.** `avatar_base64` and `AvatarManager::to_base64` return `data:`
  URIs for `<img src>`. A Content-Security-Policy needs `img-src data:` for them, and inline SVG
  needs no special permission.
- **Limit who can ask for a raster image.** The render limit bounds concurrency, not the total
  work. A route that rasterizes a different image for every request, such as one that takes the
  name from the URL, should be rate-limited and cached. An SVG costs far less than a raster image.
- **Use a public disk only for public avatars.** A stored file's URL is public and its name is
  derived from the name you passed: `jane_doe_<hash>_<date>.png`. Anyone who can guess the name can
  find the file. Pass an opaque ID as the name when the real name is sensitive.
- **Pick a shared cache store.** The default store is the process's memory. With several
  processes, each renders and caches on its own; a shared store such as `redis` or `database`
  avoids that. Treat the store as you treat any other cache: values are not signed.
- **Rate-limit and authenticate** avatar routes as you would any other route. The package adds no
  routes of its own.

## Gravatar

`to_gravatar()` builds a URL and calls nothing. The URL holds a SHA-256 of the trimmed, ASCII-
lowercased name, so the name itself isn't in the URL, but a hash of an email address can be
matched against a list of known addresses. Don't use Gravatar for a person who didn't ask for it.

The optional `gravatar` feature sends a HEAD request to a Gravatar HTTPS host through
`laravel-rust-gravatar`. The request contains the address hash. The destination comes from the
selected group and redirects are disabled. The cache stores boolean results under a digest of
the group and probe URL. Confirmed hits and misses have their own TTLs. Probe failures fall back
to local rendering and leave the existence cache untouched.

## How the input handling is checked

The conformance suite compares the port's output with fixtures that PHP itself generated. The
code that takes names and option values is fuzzed as well: the color, shape, initials, SVG,
Gravatar and file-name paths, and the font loader. `fuzz/corpus/` holds the seed inputs; the
README in `fuzz/` says how to run a target.

## Reporting a vulnerability

See [SECURITY.md](../SECURITY.md) for how to report one privately.
