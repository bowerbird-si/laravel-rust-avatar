//! The provider: settings from the config and the environment, a custom generator, startup
//! checks, and the helpers outside an application.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid setup"
)]

mod support;

use std::time::Duration;

use laravel::config::cache::StoreConfig;
use laravel::testing::prelude::*;
use laravel_rust_avatar::{AvatarManager, AvatarServiceProvider, InitialsOptions};

#[cfg(feature = "hd")]
use laravel::config::filesystems::LocalDisk;
#[cfg(feature = "hd")]
use laravel_rust_avatar::ImageFormat;

#[tokio::test]
async fn the_manager_follows_the_settings() {
    let app = support::with_settings(support::app_builder(), |settings| {
        settings.avatar.shape = laravel_rust_avatar::Shape::Square;
        settings.avatar.cache.duration = Duration::from_secs(3_600);
        settings.avatar.limits.max_name_bytes = 8;
        settings.max_renders = 2;
    })
    .create();
    app.scope(async || {
        let manager = app.resolve::<AvatarManager>().await;
        assert_eq!(manager.config().shape, laravel_rust_avatar::Shape::Square);
        assert_eq!(manager.config().cache.duration, Duration::from_secs(3_600));
        assert_eq!(manager.cache_store_name(), None);
        assert!(manager.create("Andi Budiman").is_err());
        assert!(manager.create("Andi").is_ok());
    })
    .await;
}

#[tokio::test]
async fn settings_default_to_the_published_php_config() {
    let app = support::app_builder().create();
    app.scope(async || {
        let manager = app.resolve::<AvatarManager>().await;
        assert_eq!(
            manager.config(),
            &laravel_rust_avatar::AvatarConfig::laravel_defaults()
        );
        let settings = app.config().section::<laravel_rust_avatar::AvatarSettings>();
        assert_eq!(settings.cache_store, None);
        assert_eq!(settings.max_renders, 0);
    })
    .await;
}

#[tokio::test]
async fn php_environment_variables_reach_the_settings() {
    let app = support::app_builder()
        .with_envs([
            ("AVATAR_CACHE_ENABLED", "false"),
            ("AVATAR_CACHE_DURATION", "3600"),
            ("AVATAR_HD_ENABLED", "false"),
            ("AVATAR_HD_WIDTH", "256"),
            ("AVATAR_HD_HEIGHT", "128"),
            ("AVATAR_HD_FONT_SIZE", "48.5"),
            ("AVATAR_HD_PNG_QUALITY", "80"),
            ("AVATAR_EXPORT_PATH", "exports"),
            ("AVATAR_MAX_AGE_DAYS", "7"),
            ("AVATAR_MAX_STORAGE_MB", "10"),
            ("AVATAR_STORAGE_DISK", "public"),
            ("AVATAR_MAX_RENDERS", "3"),
        ])
        .create();
    app.scope(async || {
        let manager = app.resolve::<AvatarManager>().await;
        assert!(!manager.config().cache.enabled);
        assert_eq!(manager.config().cache.duration, Duration::from_secs(3_600));

        #[cfg(feature = "hd")]
        {
            let service = app.resolve::<laravel_rust_avatar::HdAvatarService>().await;
            let hd = service.config();
            assert!(!hd.enabled);
            assert_eq!((hd.width, hd.height, hd.font_size), (256, 128, 48.5));
            assert_eq!(hd.quality.get(ImageFormat::Png), 80);
            assert_eq!(hd.export_path, "exports");
            assert_eq!(hd.storage.max_age_days, 7);
            assert_eq!(hd.storage.max_storage_mb, 10);
            assert_eq!(hd.storage.disk.as_deref(), Some("public"));

            // HD off: the base size, as PHP's `hd_avatar_info_and_health` shows.
            let avatar = service.create("Technical User").unwrap();
            assert_eq!((avatar.avatar().width(), avatar.avatar().height()), (100, 100));
            assert_eq!(avatar.avatar().initials(), "TU");
        }
    })
    .await;
}

#[cfg(feature = "hd")]
#[tokio::test]
async fn the_jpeg_quality_variable_reaches_the_setting_and_the_bytes() {
    // PHP's `config-hd.php` reads `AVATAR_HD_JPG_QUALITY`.
    let jpeg_bytes = |quality: &'static str| {
        // The file goes to a temporary disk, not to the crate's default storage directory.
        let root = tempfile::TempDir::new().unwrap();
        let directory = root.path().join("public");
        let app = support::app_builder()
            .with_env("AVATAR_HD_JPG_QUALITY", quality)
            .with_config(move |config, _| {
                config
                    .filesystems
                    .add_disk("avatars", LocalDisk::new(directory).public());
                config
                    .section_mut::<laravel_rust_avatar::AvatarSettings>()
                    .hd
                    .storage
                    .disk = Some("avatars".into());
            })
            .create();
        async move {
            let _root = root;
            app.scope(async || {
                let service = app.resolve::<laravel_rust_avatar::HdAvatarService>().await;
                let mut hd = service.create("Jane Doe").unwrap();
                hd.export(ImageFormat::Jpeg).await.unwrap().size_bytes as usize
            })
            .await
        }
    };
    let (soft, sharp) = (jpeg_bytes("20").await, jpeg_bytes("95").await);
    assert!(soft < sharp, "{soft} and {sharp} bytes");
}

#[test]
fn an_invalid_environment_variable_stops_the_application() {
    let error = support::app_builder()
        .with_env("AVATAR_HD_WIDTH", "wide")
        .try_create()
        .err()
        .unwrap();
    assert!(error.to_string().contains("AVATAR_HD_WIDTH"), "{error}");
}

#[tokio::test]
async fn an_unknown_cache_store_stops_the_application() {
    let app = support::with_settings(support::app_builder(), |settings| {
        settings.cache_store = Some("missing".to_owned());
    })
    .create();
    let error = app.boot().await.unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
}

#[tokio::test]
async fn a_discard_cache_store_renders_every_time() {
    let app = support::app_builder()
        .with_config(|config, _| {
            config.cache.add_store("nothing", StoreConfig::Discard);
            config
                .section_mut::<laravel_rust_avatar::AvatarSettings>()
                .cache_store = Some("nothing".into());
        })
        .create();
    app.scope(async || {
        let manager = app.resolve::<AvatarManager>().await;
        let avatar = manager.create("Citra").unwrap();
        let first = manager.to_base64(&avatar).await.unwrap();
        assert_eq!(manager.to_base64(&avatar).await.unwrap(), first);
    })
    .await;
}

#[tokio::test]
async fn a_custom_generator_draws_the_initials() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(
                AvatarServiceProvider::new().generator(|name: &str, options: &InitialsOptions| {
                    let count = options.length as usize;
                    name.chars().rev().take(count).collect::<String>()
                }),
            );
        })
        .create();
    app.scope(async || {
        let avatar = laravel_rust_avatar::create("Andi Budiman").await.unwrap();
        assert_eq!(avatar.initials(), "na");
        assert!(avatar.to_svg().contains(">na<"));
    })
    .await;
}
#[cfg(feature = "hd")]
#[tokio::test]
async fn a_directory_outside_the_disk_stops_the_application() {
    for path in ["/etc/avatars", "../avatars", "avatars/../secrets", "avatars/", ""] {
        let app = support::with_settings(support::app_builder(), move |settings| {
            settings.hd.storage.directory = path.to_owned();
        })
        .create();
        let error = app.boot().await.unwrap_err();
        assert!(
            error.to_string().contains("storage directory"),
            "`{path}`: {error}"
        );
    }
    for path in ["/avatars", "avatars/..", "avatars/."] {
        let app = support::with_settings(support::app_builder(), move |settings| {
            settings.hd.export_path = path.to_owned();
        })
        .create();
        let error = app.boot().await.unwrap_err();
        assert!(error.to_string().contains("export path"), "`{path}`: {error}");
    }
}

#[cfg(feature = "hd")]
#[tokio::test]
async fn invalid_settings_stop_the_application() {
    let app = support::with_settings(support::app_builder(), |settings| {
        settings.avatar.width = 0;
    })
    .create();
    let error = app.boot().await.unwrap_err();
    assert!(error.to_string().contains("avatar settings"), "{error}");
}

#[tokio::test]
async fn helpers_need_a_registered_provider() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();
    app.scope(async || {
        let error = laravel_rust_avatar::svg("Citra").await.err().unwrap();
        assert!(error.to_string().contains("AvatarManager"), "{error}");
    })
    .await;
}

#[test]
fn version_is_the_crate_version() {
    assert_eq!(laravel_rust_avatar::version(), env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn a_font_file_in_the_settings_is_used_for_raster_images() {
    let font = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../laravel-rust-avatar-core/assets/fonts/OpenSans-Bold.ttf");
    let app = support::with_settings(support::app_builder(), move |settings| {
        settings.avatar.fonts = vec![laravel_rust_avatar::FontSource::Path(font)];
    })
    .create();
    app.scope(async || {
        let avatar = laravel_rust_avatar::create("Citra").await.unwrap();
        let png = avatar.to_base64().unwrap();
        assert!(png.starts_with("data:image/png;base64,"));
    })
    .await;
}
