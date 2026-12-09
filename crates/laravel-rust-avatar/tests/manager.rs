//! The manager inside an application: the base64 cache, image responses, error statuses and
//! concurrent renders.

#![cfg(feature = "bundled-fonts")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid setup"
)]

mod support;

use std::time::Duration;

use laravel::axum::extract::Path;
use laravel::container::Inject;
use laravel::http::Response;
use laravel::testing::prelude::*;
use laravel_rust_avatar::{
    AvatarManager, CacheControl, Color, Error, ExportOptions, ImageFormat, ResponseOptions,
};
use sha2::{Digest, Sha256};

fn app() -> Application {
    support::app_builder()
        .with_routing(|routes, _| {
            routes.routes(|route| {
                route.get("/png", png);
                route.get("/public", public);
                route.get("/no-store", no_store);
                route.get("/busy", busy);
                route.get("/color", color);
                route.get("/limit", limit);
            });
        })
        .create()
}

async fn png(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create("Citra")?;
    Ok(avatars
        .to_response(&avatar, &ResponseOptions::new(ImageFormat::Png))
        .await?)
}

async fn public(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create("Citra")?;
    Ok(avatars
        .to_response(&avatar, &ResponseOptions::public_for_one_year())
        .await?)
}

async fn no_store(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create("Citra")?;
    let options = ResponseOptions::new(ImageFormat::Png).cache_control(CacheControl::NoStore);
    Ok(avatars.to_response(&avatar, &options).await?)
}

async fn busy() -> laravel::Result<Response> {
    Err(Error::Busy.into())
}

async fn color(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create("Citra")?;
    let color = Color::parse("not-a-color").map_err(Error::from)?;
    Ok(avatars
        .to_response(&avatar.set_background(color), &ResponseOptions::default())
        .await?)
}

async fn limit(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create("x".repeat(20_000))?;
    Ok(avatars.to_response(&avatar, &ResponseOptions::default()).await?)
}

/// The application's manager.
async fn manager(app: &Application) -> Inject<AvatarManager> {
    app.resolve::<AvatarManager>().await
}

#[tokio::test]
async fn base64_images_are_cached_under_the_avatar_key_for_the_configured_duration() {
    // PHP: `raster-cache-hit-and-miss` (one put, a hit on the second call, a stored string).
    let app = app();
    app.scope(async || {
        let manager = manager(&app).await;
        let avatar = manager.create("Citra").unwrap();
        assert!(avatar.cache_key().starts_with("avatar_"));
        let cache = laravel::cache::manager().default_store().unwrap();
        assert_eq!(cache.get::<String>(&avatar.cache_key()).await.unwrap(), None);

        let first = manager.to_base64(&avatar).await.unwrap();
        assert!(first.starts_with("data:image/png;base64,"));
        assert_eq!(
            cache.get::<String>(&avatar.cache_key()).await.unwrap().as_deref(),
            Some(first.as_str())
        );

        // The second call is a hit: whatever the store holds comes back.
        cache
            .put(
                &avatar.cache_key(),
                "data:image/png;base64,cached",
                Duration::from_secs(60),
            )
            .await
            .unwrap();
        assert_eq!(
            manager.to_base64(&avatar).await.unwrap(),
            "data:image/png;base64,cached"
        );

        // One second past the default duration the image is rendered again.
        app.travel(Duration::from_secs(86_401));
        assert_eq!(manager.to_base64(&avatar).await.unwrap(), first);
    })
    .await;
}

#[tokio::test]
async fn every_avatar_has_its_own_cache_key() {
    // PHP: `raster-cache-distinct-keys-issue-182`.
    let app = app();
    app.scope(async || {
        let manager = manager(&app).await;
        let citra = manager.create("Citra").unwrap();
        let andi = manager.create("Andi").unwrap();
        let square = citra.clone().set_shape(laravel_rust_avatar::Shape::Square);
        assert_ne!(citra.cache_key(), andi.cache_key());
        assert_ne!(citra.cache_key(), square.cache_key());

        let citra_png = manager.to_base64(&citra).await.unwrap();
        let andi_png = manager.to_base64(&andi).await.unwrap();
        assert_ne!(citra_png, andi_png);
        assert_eq!(manager.to_base64(&citra).await.unwrap(), citra_png);
    })
    .await;
}

#[tokio::test]
async fn a_cached_value_that_is_not_a_string_is_replaced() {
    // PHP: `raster-cache-incomplete-class-recovery`: only strings are trusted.
    let app = app();
    app.scope(async || {
        let manager = manager(&app).await;
        let avatar = manager.create("Citra").unwrap();
        let cache = laravel::cache::manager().default_store().unwrap();
        cache
            .put(
                &avatar.cache_key(),
                serde_json::json!({"incomplete": "class"}),
                Duration::from_secs(60),
            )
            .await
            .unwrap();

        let regenerated = manager.to_base64(&avatar).await.unwrap();
        assert!(regenerated.starts_with("data:image/png;base64,"));
        assert_eq!(
            cache.get::<String>(&avatar.cache_key()).await.unwrap(),
            Some(regenerated)
        );
    })
    .await;
}

#[tokio::test]
async fn a_disabled_cache_is_never_read_or_written() {
    // PHP: `raster-cache-disabled-and-duration`: no cache operation at all.
    let app = support::with_settings(support::app_builder(), |settings| {
        settings.avatar.cache.enabled = false;
    })
    .create();
    app.scope(async || {
        let manager = manager(&app).await;
        let avatar = manager.create("Citra").unwrap();
        let uri = manager.to_base64(&avatar).await.unwrap();
        assert!(uri.starts_with("data:image/png;base64,"));

        let cache = laravel::cache::manager().default_store().unwrap();
        assert_eq!(cache.get::<String>(&avatar.cache_key()).await.unwrap(), None);
        cache
            .put(
                &avatar.cache_key(),
                "data:image/png;base64,ignored",
                Duration::from_secs(60),
            )
            .await
            .unwrap();
        assert_eq!(manager.to_base64(&avatar).await.unwrap(), uri);
    })
    .await;
}

#[tokio::test]
async fn a_zero_duration_removes_the_key_instead_of_storing_it() {
    // PHP: `put($key, $value, 0)` leaves nothing for the next call to hit.
    let app = support::with_settings(support::app_builder(), |settings| {
        settings.avatar.cache.duration = Duration::ZERO;
    })
    .create();
    app.scope(async || {
        let manager = manager(&app).await;
        let avatar = manager.create("Citra").unwrap();
        let cache = laravel::cache::manager().default_store().unwrap();

        let uri = manager.to_base64(&avatar).await.unwrap();
        assert!(uri.starts_with("data:image/png;base64,"));
        assert_eq!(cache.get::<String>(&avatar.cache_key()).await.unwrap(), None);
        assert_eq!(manager.to_base64(&avatar).await.unwrap(), uri);
    })
    .await;
}

#[tokio::test]
async fn a_named_cache_store_holds_the_images() {
    let app = support::app_builder()
        .with_config(|config, _| {
            config
                .cache
                .add_store("avatars", laravel::config::cache::StoreConfig::Memory);
            config
                .section_mut::<laravel_rust_avatar::AvatarSettings>()
                .cache_store = Some("avatars".into());
        })
        .create();
    app.scope(async || {
        let manager = manager(&app).await;
        assert_eq!(manager.cache_store_name(), Some("avatars"));
        let avatar = manager.create("Citra").unwrap();
        manager.to_base64(&avatar).await.unwrap();

        let avatars = laravel::cache::store("avatars").unwrap();
        assert!(
            avatars
                .get::<String>(&avatar.cache_key())
                .await
                .unwrap()
                .is_some()
        );
        let default = laravel::cache::manager().default_store().unwrap();
        assert_eq!(default.get::<String>(&avatar.cache_key()).await.unwrap(), None);
    })
    .await;
}

#[tokio::test]
async fn image_responses_carry_phps_headers() {
    let app = app();
    app.travel_to(laravel::time::Timestamp::from_second(1_700_000_000).unwrap());
    let response = app.get("/png").await;
    response
        .assert_ok()
        .assert_header("content-type", "image/png")
        .assert_header("cache-control", "private, max-age=86400")
        .assert_header("last-modified", "Tue, 14 Nov 2023 22:13:20 GMT")
        .assert_header("expires", "Wed, 15 Nov 2023 22:13:20 GMT");
    assert!(
        response.text().starts_with("\u{FFFD}PNG\r\n\u{1A}\n"),
        "not a PNG body"
    );

    // The ETag is the quoted SHA-256 of the bytes.
    let etag = app
        .scope(async || {
            let manager = manager(&app).await;
            let avatar = manager.create("Citra").unwrap();
            let image = manager
                .encode(&avatar, &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            let digest = Sha256::digest(image.bytes());
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("\"{hex}\"")
        })
        .await;
    response.assert_header("etag", &etag);
}

#[tokio::test]
async fn a_public_response_is_kept_for_a_year_and_a_no_store_one_has_no_expires() {
    let app = app();
    app.travel_to(laravel::time::Timestamp::from_second(1_700_000_000).unwrap());
    app.get("/public")
        .await
        .assert_ok()
        .assert_header("cache-control", "public, max-age=31536000")
        .assert_header("expires", "Wed, 13 Nov 2024 22:13:20 GMT");
    app.get("/no-store")
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_header_missing("expires");
}

#[tokio::test]
async fn errors_keep_their_status_in_responses() {
    let app = app();
    app.get("/busy").await.assert_status(503);
    app.get("/color").await.assert_status(422);
    app.get("/limit").await.assert_status(422);
}

#[tokio::test]
async fn concurrent_requests_all_get_their_image() {
    let app = app();
    let (first, second, third, fourth) = tokio::join!(
        async { app.get("/png").await },
        async { app.get("/png").await },
        async { app.get("/public").await },
        async { app.get("/no-store").await },
    );
    for response in [first, second, third, fourth] {
        response.assert_ok();
    }
}

#[tokio::test]
async fn an_avatar_route_with_the_name_in_the_url_is_stable_and_cacheable_for_a_year() {
    let app = support::app_builder()
        .with_routing(|routes, _| {
            routes.routes(|route| {
                route.get("/avatars/{name}", avatar_route);
            });
        })
        .create();
    let citra = app.get("/avatars/Citra.png").await;
    citra
        .assert_ok()
        .assert_header("content-type", "image/png")
        .assert_header("cache-control", "public, max-age=31536000");
    let again = app.get("/avatars/Citra.png").await;
    assert_eq!(again.header("etag"), citra.header("etag"));
    let andi = app.get("/avatars/Andi.png").await;
    andi.assert_ok();
    assert_ne!(andi.header("etag"), citra.header("etag"));
}

async fn avatar_route(Path(name): Path<String>, avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
    let avatar = avatars.create(name)?;
    Ok(avatars
        .to_response(&avatar, &ResponseOptions::public_for_one_year())
        .await?)
}

#[tokio::test]
async fn helper_functions_use_the_application_manager() {
    let app = support::with_settings(support::app_builder(), |settings| {
        settings.avatar.shape = laravel_rust_avatar::Shape::Square;
    })
    .create();
    app.scope(async || {
        let svg = laravel_rust_avatar::svg("Citra").await.unwrap();
        assert!(svg.contains("<rect"));
        assert_eq!(svg, laravel_rust_avatar::create("Citra").await.unwrap().to_svg());

        let base64 = laravel_rust_avatar::base64("Citra").await.unwrap();
        assert!(base64.starts_with("data:image/png;base64,"));
        assert_eq!(base64, laravel_rust_avatar::base64("Citra").await.unwrap());

        assert_eq!(
            laravel_rust_avatar::gravatar("uyab.exe@gmail.com").await.unwrap(),
            "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?s=100"
        );

        let avatar = laravel_rust_avatar::create("Citra").await.unwrap();
        let response = laravel_rust_avatar::response(&avatar, ImageFormat::Webp).await.unwrap();
        assert_eq!(response.headers().get("content-type").unwrap(), "image/webp");
    })
    .await;
}
