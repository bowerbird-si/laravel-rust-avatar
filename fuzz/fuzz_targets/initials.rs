#![no_main]

use laravel_rust_avatar_core::{DefaultGenerator, InitialsGenerator, InitialsOptions, Uppercase};
use libfuzzer_sys::fuzz_target;

// `DefaultGenerator::make` for any name and any initials options, with both uppercasing modes.
fuzz_target!(|data: &[u8]| {
    let Some(([length, flags, mode], name)) = data.split_first_chunk::<3>() else {
        return;
    };
    let Ok(name) = std::str::from_utf8(name) else {
        return;
    };
    let ascii = flags & 2 != 0;
    let uppercase = flags & 1 != 0;
    let rtl = flags & 4 != 0;
    let options = InitialsOptions::new(u32::from(*length) % 8)
        .uppercase(uppercase)
        .ascii(ascii)
        .rtl(rtl);
    let generator = if *mode == 0 {
        DefaultGenerator::new()
    } else {
        DefaultGenerator::new().uppercase(Uppercase::Unicode)
    };

    let initials = generator.make(name, &options);
    // The same name and options always give the same initials.
    assert_eq!(initials, generator.make(name, &options));
    if name.is_empty() {
        assert!(initials.is_empty(), "{initials:?}");
    }
    // PHP cuts the initials out of the name: the first `length` characters of one word, or the
    // first character of each of `length` words. (Full Unicode casing may lengthen them.)
    if *mode == 0 {
        assert!(
            initials.chars().count() <= options.length as usize,
            "{initials:?} from {name:?} with length {}",
            options.length
        );
    }
    if !ascii && !uppercase {
        // Nothing is transliterated or recased, so the initials are the name's own characters.
        let source: Vec<char> = if rtl {
            name.chars().rev().collect()
        } else {
            name.chars().collect()
        };
        let mut remaining = &source[..];
        for c in initials.chars() {
            let Some(at) = remaining.iter().position(|n| *n == c) else {
                panic!("{initials:?} from {name:?}");
            };
            remaining = &remaining[at + 1..];
        }
    }
});
