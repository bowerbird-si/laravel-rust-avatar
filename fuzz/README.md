# Fuzz targets

`cargo fuzz` runs the code that takes names, colors, shapes, parameters and font files on random
input and fails on a panic, a hang or a sanitizer report. The targets are in `fuzz_targets/`:

| Target | Runs | Fails when |
| --- | --- | --- |
| `color` | `Color::parse`, `BorderColor` and `Shape` parsing | an accepted color can carry markup or a CSS function, or doesn't parse again |
| `filenames` | `sanitize_filename` and `sanitize_storage_name` | a separator, a `..` segment or a control character survives, or the result is empty |
| `initials` | `DefaultGenerator::make`, with ASCII and full Unicode casing | the same input gives different initials, an accepted name gives more initials than `length`, or, without transliteration or casing, the initials aren't the name's own characters in order |
| `svg` | `Avatar::to_svg` for dimensions, shape, colors, border, `chars`, font size, `font-family` and `responsive`, with the input as the name and as the `font-family` | the SVG isn't the avatar's own markup (a stray `<`), or holds a character XML 1.0 forbids |
| `gravatar` | `to_gravatar_with` with any name and any parameters whose keys need no encoding, up to the parameter limits | the URL leaves `gravatar.com`, a value can add, replace or cut a parameter, or a value in the URL isn't the one that was passed |
| `font` | `Font::from_bytes`, then rendering with the font | the font parser panics or reads out of bounds |

These targets check properties of the output. They don't parse the SVG with an XML parser, and they
cover the theme setter only through the conformance suite.

## Running

```sh
mkdir -p fuzz/findings/<target>
cargo +nightly fuzz run <target> fuzz/findings/<target> fuzz/corpus/<target> -- -max_total_time=120
```

`fuzz/corpus/<target>/` holds the seed inputs, one file each, and is committed. libFuzzer writes
the inputs it finds to the first directory, `fuzz/findings/<target>/`, which is not committed. A
failing input is written to `fuzz/artifacts/<target>/`, which is not committed either; run the
target on that file to see the stack trace:

```sh
cargo +nightly fuzz run <target> fuzz/artifacts/<target>/crash-…
```

Fonts come from the application's configuration, so the `font` target guards the parser's boundary
rather than an input users control.
