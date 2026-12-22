# Cookbook

Each recipe solves one task from start to finish. They assume the provider is registered, as [Getting started](getting-started.md) shows.

## Try Gravatar before rendering initials

Enable the feature in an application that registers `AvatarServiceProvider`.

```toml
[dependencies]
laravel-rust-avatar = { version = "0.5", features = ["gravatar"] }
```

Call the manager inside a handler or application scope. Pass the email from the user's profile
when the user has opted in to Gravatar, along with the name to render on fallback.

```rust
use laravel_rust_avatar::{AvatarManager, ResolvedAvatar};

async fn profile_avatar(
    avatars: &AvatarManager,
    email: &str,
    name: &str,
) -> laravel::Result<ResolvedAvatar> {
    Ok(avatars.resolve_gravatar_or_base64(email, name).await?)
}
```

Use the string from `GravatarUrl` or `LocalBase64` as an image's `src`. For inline markup,
call `resolve_gravatar_or_svg` and inline the SVG from `LocalSvg`. Both helpers render locally
after a confirmed miss, timeout, or other probe failure. The base64 helper needs a raster font for
its fallback and renders that fallback independently of the cache.

The existence cache keeps hits for a day and misses for 15 minutes by default. Failed probes
go uncached, so the next call can try again. See
[Configuration](configuration.md#environment-variables) for the group and TTL settings.

## An avatar route

**Goal.** Serve avatars from a URL that holds the name, so browsers and proxies can cache the image for a year.

**Setup.** None beyond the provider.

```rust
use laravel::axum::extract::Path;
use laravel::container::Inject;
use laravel::http::Response;
use laravel_rust_avatar::{AvatarManager, ImageFormat, ResponseOptions};

async fn avatar(
    Path(name): Path<String>,
    avatars: Inject<AvatarManager>,
) -> laravel::Result<Response> {
    let avatar = avatars.create(name)?;
    Ok(avatars
        .to_response(&avatar, &ResponseOptions::public_for_one_year())
        .await?)
}
```

```rust
use laravel::Application;
use laravel_rust_avatar::AvatarServiceProvider;

fn main() -> std::process::ExitCode {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AvatarServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/avatars/{name}", avatar);
            });
        })
        .run()
}
```

**How it works.** `public_for_one_year()` is PHP's `toResponse()` contract: `Cache-Control: public,
max-age=31536000`, a matching `Expires` and an `ETag` of the image bytes. It is only correct when
the URL changes whenever the image does. Here the name is in the path, and the settings rarely
change; if they do, add their version to the path too.

The `{name}` segment must be valid in a URL: use the user's name, ID or slug, not free text with
slashes or spaces. An image for the same name is byte for byte the same, so its `ETag` is stable.

## A custom initials generator

**Goal.** Draw initials by your own rule, for example two letters from the end of the name.

**Setup.** Register the provider with a generator. Any closure or type that implements
`InitialsGenerator` works:

```rust
use laravel::Application;
use laravel_rust_avatar::{AvatarServiceProvider, InitialsOptions};

fn main() -> std::process::ExitCode {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AvatarServiceProvider::new().generator(
                |name: &str, options: &InitialsOptions| {
                    let count = options.length as usize;
                    name.chars().rev().take(count).collect::<String>()
                },
            ));
        })
        .run()
}
```

**How it works.** The closure receives the name and the initials options of the settings (`length`,
`uppercase`, `ascii`, `rtl`) and returns the initials; the settings for uppercase, ASCII and
right-to-left are yours to apply. Every avatar of the application uses the generator, in the
manager and in the template functions. For `Andi Budiman` and `length = 2` this one draws `na`.

Without the framework, pass the generator to `AvatarFactory::with_generator` instead.

## A cleanup job

**Goal.** Keep the stored avatars within their age and size limits.

**Setup.** A public disk for the stored files, and limits in the settings:

```dotenv
AVATAR_STORAGE_DISK=public
AVATAR_MAX_AGE_DAYS=30
AVATAR_MAX_STORAGE_MB=500
```

```rust
use laravel::container::Inject;
use laravel_rust_avatar::{CleanupReport, Error, HdAvatarService};

async fn cleanup(avatars: Inject<HdAvatarService>) -> Result<CleanupReport, Error> {
    avatars.perform_cleanup().await
}
```

**How it works.** `perform_cleanup` removes files older than the maximum age, then the largest
files over the quota, then duplicates; the report lists what it removed. Run the function from a
scheduled task or a console command, as often as your traffic needs. Storing a file never cleans up
by itself, so a busy site needs this job.

## A JSON API for an avatar

**Goal.** Give a client everything it needs to show an avatar at one size: the URL, a small
placeholder to show first, and the URLs of the other sizes.

**Setup.** A public disk, as in the previous recipe.

```rust
use laravel::axum::extract::Path;
use laravel::container::Inject;
use laravel::http::Json;
use laravel_rust_avatar::{ExportOptions, HdAvatarService, ImageFormat};

async fn avatar(
    Path(name): Path<String>,
    avatars: Inject<HdAvatarService>,
) -> laravel::Result<Json<serde_json::Value>> {
    let options = ExportOptions::new(ImageFormat::Png);
    let response = avatars.api_response(&name, &options, None).await?;
    Ok(Json(serde_json::to_value(response)?))
}
```

**How it works.** `api_response` stores the avatar at the requested size (`medium` when `None`) and
at every responsive size, caches the main URL for seven days, draws the placeholder on every call,
and returns a struct that serializes to
PHP's keys: `success`, `data.avatar` (`name`, `initials`, `url`, `placeholder`, `responsive_urls`),
`data.metadata` (`size`, `format`, `dimensions`, `hash`, `cache_key`) and `timestamp`.

The first call for a name draws every size and takes longest; later calls read the cache and return
the same URLs.

[`InitialsOptions`]: https://docs.rs/laravel-rust-avatar/latest/laravel_rust_avatar/struct.InitialsOptions.html
