//! Quick start: the README shows this program, and CI builds and runs it.
//!
//! It needs no framework: `laravel-rust-avatar` re-exports the framework-free core.

use std::process::ExitCode;

use laravel_rust_avatar::{AvatarConfig, AvatarFactory};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("the avatar couldn't be made: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let factory = AvatarFactory::new(AvatarConfig::laravel_defaults())?;
    let avatar = factory.create("Andi Budiman");

    // Byte for byte PHP's `Avatar::create('Andi Budiman')->toSvg()`.
    println!("{}", avatar.to_svg());
    println!("{}", avatar.to_gravatar());

    // A PNG as a `data:` URI, rasterized with the bundled Open Sans Bold.
    let png = factory.create("Citra").to_base64()?;
    println!("{}…", &png[..64]);
    Ok(())
}
