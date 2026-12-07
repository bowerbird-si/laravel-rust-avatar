# Getting started

Add the package, render a first avatar from a name, then register the provider in a Laravel for Rust application.

## Prerequisites

- Rust 1.99 or newer.
- Laravel for Rust 0.2, when the avatars are rendered inside an application.
- No PHP, GD or ImageMagick: images are rendered in pure Rust. The default feature `bundled-fonts`
  embeds Open Sans Bold for raster images.

## Install

```toml
[dependencies]
laravel-rust-avatar = { git = "https://github.com/bowerbird-si/laravel-rust-avatar" }
```

The package isn't released to crates.io yet, so it comes from git until the first release.

## A first avatar

The crate re-exports its framework-free core, `laravel-rust-avatar-core`, so the same code works
with and without Laravel for Rust. This program is the crate's `quickstart` example, which CI builds
and runs:

```rust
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
```

A factory holds the settings; `create` returns an avatar for one name, with its initials, colors and
font chosen. The same name always gives the same avatar.

## Register the provider

In a Laravel for Rust application, register `AvatarServiceProvider` once. It adds the package's
settings, one `AvatarManager` for the whole application, and the template functions. This part needs
an application, so the crate's documentation tests compile it but it doesn't run on its own:

```rust
use std::process::ExitCode;

use laravel::container::Inject;
use laravel::http::Response;
use laravel::Application;
use laravel_rust_avatar::{AvatarManager, AvatarServiceProvider, ImageFormat, ResponseOptions};

fn main() -> ExitCode {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AvatarServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/avatar", avatar);
            });
        })
        .run()
}

async fn avatar(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create("Andi Budiman")?;
    Ok(avatars.to_response(&avatar, &ResponseOptions::new(ImageFormat::Png)).await?)
}
```

`GET /avatar` now answers a PNG with the headers that let a browser cache it for a day.

In a template, the functions print the avatar directly. `avatar_svg` returns markup that is safe to
print, and takes the same keyword options as the setters:

```jinja
{{ avatar_svg(user.name) }}
{{ avatar_svg(user.name, width=32, height=32, shape="square") }}
<img src="{{ avatar_base64(user.name) }}" alt="{{ user.name }}">
```

## Next

- [Avatars](avatars.md) explains initials, themes, the output formats, caching and every template
  option.
- [Configuration](configuration.md) lists the settings, the environment variables and the errors.
- [HD storage](hd-storage.md) stores avatars as files on a disk.
- [Cookbook](cookbook.md) has complete recipes.
