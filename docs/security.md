# Security

This page explains what the avatar package guards against when it draws names that users typed, and what is left to the application.

The package draws text into images. It makes no network request, runs no external program and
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
  `limits.max_sprite_variations`, and a batch longer than `limits.max_batch_size` are refused with
  `Error::LimitExceeded` before anything is drawn. They answer `422`. A name is checked before
  anything is computed for it, and a glyph is drawn only when its pixel box meets the canvas and
  covers no more than nine em squares.
- **Bounded rendering.** At most `max_renders` images are rasterized at a time, on the blocking
  thread pool, so one request can't take every thread. A render that waits 10 seconds for a slot
  fails with `Error::Busy` (`503`) instead of queueing without end.
- **SVG that is safe to inline.** Colors are parsed, so nothing but a color can enter an attribute;
  the shape is one of two values; the initials are escaped as XML text; control characters that XML
  forbids are removed. That is why `avatar_svg` marks its result safe.
- **Storage paths that stay inside their directories.** The export path and the storage directory
  must be relative and free of `..` segments, or the application doesn't start. Stored files are
  named after a sanitized name and a hash, so a name can't choose where a file lands. The cleanup
  methods list only those two directories.
- **Hashes are SHA-256.** File names, cache keys and the `ETag` of an image response use SHA-256.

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

## How the input handling is checked

The conformance suite compares the port's output with fixtures that PHP itself generated. The
code that takes names and option values is fuzzed as well: the color, shape, initials, SVG,
Gravatar and file-name paths, and the font loader. `fuzz/corpus/` holds the seed inputs; the
README in `fuzz/` says how to run a target.

## Reporting a vulnerability

See [SECURITY.md](../SECURITY.md) for how to report one privately.
