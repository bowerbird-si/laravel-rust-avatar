//! Gravatar-first resolution through the provider, the outgoing HTTP fake and Laravel's cache.

#![cfg(feature = "gravatar")]
#![allow(clippy::unwrap_used, reason = "integration tests fail on invalid setup")]

mod support;

use std::time::Duration;

use laravel::Application;
use laravel::cache::MemoryStore;
use laravel::config::cache::StoreConfig;
use laravel::http::client;
use laravel_rust_avatar::{AvatarManager, AvatarSettings, ResolvedAvatar};
use laravel_rust_gravatar::{GravatarConfig, Overrides, Rating, Size};

const NAME: &str = "Jane Van Placeholder";
const EMAIL: &str = "jane@example.com";
const ANOTHER_EMAIL: &str = "another@example.com";
const HOST: &str = "https://secure.gravatar.com/avatar/*";

fn app() -> Application {
    support::app_builder()
        .with_config(|config, _| {
            let settings = config.section_mut::<AvatarSettings>();
            settings.gravatar_group = "profiles".into();
            settings.gravatar_negative_ttl = 10;
            settings.gravatar_positive_ttl = 60;
            config
                .section_mut::<GravatarConfig>()
                .group(
                    "profiles",
                    Overrides::new()
                        .secure(true)
                        .maximum_rating(Rating::Pg)
                        .force_default(true)
                        .size(Size::new(48).unwrap()),
                )
                .unwrap();
        })
        .create()
}

#[tokio::test]
async fn confirmed_hits_and_misses_have_separate_cache_lifetimes() {
    let app = app();
    app.freeze_time();
    app.scope(async || {
        let http = client::fake()
            .with(HOST, client::sequence().push(200).push(404).push(200).push(404))
            .prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;

        let hit = manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap();
        assert!(matches!(&hit, ResolvedAvatar::GravatarUrl(url)
            if url.starts_with("https://secure.gravatar.com/avatar/")
                && url.ends_with(".jpg?s=48&d=mp&r=pg")
                && !url.contains(EMAIL)));
        assert_eq!(
            manager.resolve_gravatar_or_base64("JANE@EXAMPLE.COM", NAME).await.unwrap(),
            hit,
        );
        http.assert_sent_count(1);
        http.assert_sent(|probe| {
            probe.method().as_str() == "HEAD"
                && probe.url().ends_with(".jpg?s=48&d=404&r=pg")
                && !probe.url().contains(EMAIL)
        });

        let expected = manager.create(NAME).unwrap().to_svg();
        let miss = manager.resolve_gravatar_or_svg(ANOTHER_EMAIL, NAME).await.unwrap();
        assert_eq!(miss, ResolvedAvatar::LocalSvg(expected));
        assert_eq!(manager.resolve_gravatar_or_svg(ANOTHER_EMAIL, NAME).await.unwrap(), miss);
        #[cfg(feature = "bundled-fonts")]
        {
            let png = manager.resolve_gravatar_or_base64(ANOTHER_EMAIL, NAME).await.unwrap();
            assert!(matches!(png, ResolvedAvatar::LocalBase64(uri) if uri.starts_with("data:image/png;base64,iVBOR")));
        }
        http.assert_sent_count(2);

        app.travel(Duration::from_secs(11));
        assert!(matches!(
            manager.resolve_gravatar_or_svg(ANOTHER_EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::GravatarUrl(_)
        ));
        assert_eq!(manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(), hit);
        http.assert_sent_count(3);

        app.travel(Duration::from_secs(50));
        assert_eq!(manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(), miss);
        http.assert_sent_count(4);
    })
    .await;
}

#[tokio::test]
async fn connection_and_server_errors_fall_back_and_are_retried() {
    let app = app();
    app.scope(async || {
        let http = client::fake()
            .with(
                HOST,
                client::sequence()
                    .push(client::failed_connection())
                    .push(503)
                    .push(200),
            )
            .prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;
        let expected = ResolvedAvatar::LocalSvg(manager.create(NAME).unwrap().to_svg());
        for _ in 0..2 {
            assert_eq!(
                manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
                expected
            );
        }
        assert!(matches!(
            manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::GravatarUrl(_)
        ));
        http.assert_sent_count(3);
    })
    .await;
}

#[tokio::test]
async fn invalid_email_uses_local_initials_without_a_probe() {
    let app = app();
    app.scope(async || {
        let http = client::fake().prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;
        assert!(matches!(
            manager
                .resolve_gravatar_or_svg("invalid email", NAME)
                .await
                .unwrap(),
            ResolvedAvatar::LocalSvg(_)
        ));
        http.assert_nothing_sent();
    })
    .await;
}

#[tokio::test]
async fn an_unavailable_cache_falls_back_to_local_initials_without_probing() {
    let app = support::app_builder()
        .with_config(|config, _| {
            config.cache.default = "unavailable".into();
            config
                .cache
                .add_store("unavailable", StoreConfig::custom("unavailable"));
        })
        .with_services(|app| {
            app.cache().extend("unavailable", |_, _| async {
                Err::<MemoryStore, _>(laravel::abort(503))
            });
        })
        .create();
    app.scope(async || {
        let http = client::fake().with("*", 200).prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;
        #[cfg(feature = "bundled-fonts")]
        assert!(matches!(
            manager.resolve_gravatar_or_base64(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::LocalBase64(_)
        ));
        assert!(matches!(
            manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::LocalSvg(_)
        ));
        http.assert_nothing_sent();
    })
    .await;
}

#[tokio::test]
async fn zero_ttls_bypass_an_unavailable_cache_and_probe_directly() {
    let app = support::app_builder()
        .with_config(|config, _| {
            let settings = config.section_mut::<AvatarSettings>();
            settings.gravatar_positive_ttl = 0;
            settings.gravatar_negative_ttl = 0;
            config.cache.default = "unavailable".into();
            config
                .cache
                .add_store("unavailable", StoreConfig::custom("unavailable"));
        })
        .with_services(|app| {
            app.cache().extend("unavailable", |_, _| async {
                Err::<MemoryStore, _>(laravel::abort(503))
            });
        })
        .create();
    app.scope(async || {
        let http = client::fake()
            .with("*", client::sequence().push(404).push(200))
            .prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;
        assert!(matches!(
            manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::LocalSvg(_)
        ));
        assert!(matches!(
            manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::GravatarUrl(_)
        ));
        http.assert_sent_count(2);
    })
    .await;
}

struct FailingCacheStore {
    fail_get: bool,
    fail_put: bool,
}

impl laravel::cache::Store for FailingCacheStore {
    async fn get(&self, _key: &str) -> laravel::Result<Option<String>> {
        if self.fail_get {
            return Err(laravel::abort(503));
        }
        Ok(None)
    }

    async fn put(&self, _key: &str, _value: String, _ttl: Duration) -> laravel::Result<()> {
        if self.fail_put {
            return Err(laravel::abort(503));
        }
        Ok(())
    }

    async fn add(&self, _key: &str, _value: String, _ttl: Duration) -> laravel::Result<bool> {
        Ok(false)
    }

    async fn increment(&self, _key: &str, _by: i64) -> laravel::Result<Option<i64>> {
        Ok(None)
    }

    async fn forget(&self, _key: &str) -> laravel::Result<bool> {
        Ok(false)
    }

    async fn flush(&self) -> laravel::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn cache_read_errors_fall_back_to_local_initials_without_probing() {
    let app = support::app_builder()
        .with_config(|config, _| {
            config.cache.default = "read_fail".into();
            config
                .cache
                .add_store("read_fail", StoreConfig::custom("read_fail"));
        })
        .with_services(|app| {
            app.cache().extend("read_fail", |_, _| async {
                Ok(FailingCacheStore {
                    fail_get: true,
                    fail_put: false,
                })
            });
        })
        .create();
    app.scope(async || {
        let http = client::fake().with("*", 200).prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;
        assert!(matches!(
            manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::LocalSvg(_)
        ));
        http.assert_nothing_sent();
    })
    .await;
}

#[tokio::test]
async fn cache_write_errors_fall_back_to_local_initials_without_returning_remote_url() {
    let app = support::app_builder()
        .with_config(|config, _| {
            config.cache.default = "write_fail".into();
            config
                .cache
                .add_store("write_fail", StoreConfig::custom("write_fail"));
        })
        .with_services(|app| {
            app.cache().extend("write_fail", |_, _| async {
                Ok(FailingCacheStore {
                    fail_get: false,
                    fail_put: true,
                })
            });
        })
        .create();
    app.scope(async || {
        let http = client::fake().with("*", 200).prevent_stray_requests();
        let manager = app.resolve::<AvatarManager>().await;
        assert!(matches!(
            manager.resolve_gravatar_or_svg(EMAIL, NAME).await.unwrap(),
            ResolvedAvatar::LocalSvg(_)
        ));
        http.assert_sent_count(1);
    })
    .await;
}
