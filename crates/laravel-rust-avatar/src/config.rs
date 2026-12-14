//! The package's configuration section.

use std::time::Duration;

use laravel::config::{Config, Env, Section};
use laravel_rust_avatar_core::{AvatarConfig, HdConfig};

/// The package's settings: PHP's `config/laravolt/avatar.php` and `config/laravolt/avatar-hd.php`.
///
/// Change them in the application's `with_config` callback; a field's `AvatarConfig`/`HdConfig`
/// value keeps the rest of the defaults:
///
/// ```
/// use laravel::Application;
/// use laravel_rust_avatar::AvatarSettings;
///
/// let builder = Application::configure().with_config(|config, _| {
///     let settings = config.section_mut::<AvatarSettings>();
///     settings.avatar.shape = laravel_rust_avatar::Shape::Square;
///     settings.avatar.width = 64;
///     settings.hd.storage.disk = Some("public".into());
/// });
/// ```
///
/// PHP's environment variables keep their names: `AVATAR_CACHE_ENABLED`,
/// `AVATAR_CACHE_DURATION`, `AVATAR_HD_ENABLED`, `AVATAR_HD_WIDTH`, `AVATAR_HD_HEIGHT`,
/// `AVATAR_HD_FONT_SIZE`, `AVATAR_HD_PNG_QUALITY`, `AVATAR_HD_JPG_QUALITY`,
/// `AVATAR_HD_WEBP_QUALITY`, `AVATAR_EXPORT_PATH`, `AVATAR_MAX_AGE_DAYS`,
/// `AVATAR_MAX_STORAGE_MB` and `AVATAR_STORAGE_DISK`. `IMAGE_DRIVER` has no effect: there is one
/// renderer. `AVATAR_CACHE_STORE` and `AVATAR_MAX_RENDERS` are the port's own.
#[derive(Clone, Debug, Section)]
#[non_exhaustive]
pub struct AvatarSettings {
    /// What PHP's `config/laravolt/avatar.php` holds: shape, size, colors, fonts, themes, the
    /// base64 cache and the limits.
    #[section(default = AvatarConfig::laravel_defaults())]
    pub avatar: AvatarConfig,

    /// What PHP's `config/laravolt/avatar-hd.php` holds and reads: HD dimensions and quality,
    /// the export path, responsive sizes and storage management.
    #[section(default = HdConfig::laravel_defaults())]
    pub hd: HdConfig,

    /// The cache store for base64 avatars, stored-file URLs and Gravatar existence checks. `None` is the application's
    /// default store, which PHP's `Avatar` uses too.
    #[env("AVATAR_CACHE_STORE")]
    pub cache_store: Option<String>,

    /// How many avatars are rasterized at the same time. `0` is one per processor. PHP has no
    /// limit.
    #[env("AVATAR_MAX_RENDERS", default = 0)]
    pub max_renders: usize,

    /// The Gravatar configuration group used for both probing and generating URLs.
    #[cfg(feature = "gravatar")]
    #[env("AVATAR_GRAVATAR_GROUP", default = "default".to_owned())]
    pub gravatar_group: String,

    /// How long a confirmed Gravatar hit is cached, in seconds. Zero disables caching hits.
    #[cfg(feature = "gravatar")]
    #[env("AVATAR_GRAVATAR_POSITIVE_TTL", default = 86_400)]
    pub gravatar_positive_ttl: u64,

    /// How long a confirmed Gravatar miss is cached, in seconds. Zero disables caching misses.
    #[cfg(feature = "gravatar")]
    #[env("AVATAR_GRAVATAR_NEGATIVE_TTL", default = 900)]
    pub gravatar_negative_ttl: u64,
}

/// The number of avatars that may be rasterized at once.
#[must_use]
pub fn render_permits(max_renders: usize) -> usize {
    if max_renders == 0 {
        std::thread::available_parallelism().map_or(1, usize::from)
    } else {
        max_renders
    }
}

/// Reads the environment variables PHP's config files read onto the settings, after the
/// `AvatarSettings` fields were read.
pub(crate) fn apply_php_env(config: &mut Config, env: &Env) {
    let settings = config.section_mut::<AvatarSettings>();
    if let Some(enabled) = env.get::<bool>("AVATAR_CACHE_ENABLED") {
        settings.avatar.cache.enabled = enabled;
    }
    // PHP's `env('AVATAR_CACHE_DURATION', 86400)`: an unset variable keeps the default.
    if let Some(seconds) = env.get::<u64>("AVATAR_CACHE_DURATION") {
        settings.avatar.cache.duration = Duration::from_secs(seconds);
    }

    let hd = &mut settings.hd;
    if let Some(enabled) = env.get::<bool>("AVATAR_HD_ENABLED") {
        hd.enabled = enabled;
    }
    if let Some(width) = env.get::<u32>("AVATAR_HD_WIDTH") {
        hd.width = width;
    }
    if let Some(height) = env.get::<u32>("AVATAR_HD_HEIGHT") {
        hd.height = height;
    }
    if let Some(size) = env.get::<f64>("AVATAR_HD_FONT_SIZE") {
        hd.font_size = size;
    }
    for (name, format) in [
        (
            "AVATAR_HD_PNG_QUALITY",
            laravel_rust_avatar_core::ImageFormat::Png,
        ),
        (
            "AVATAR_HD_JPG_QUALITY",
            laravel_rust_avatar_core::ImageFormat::Jpeg,
        ),
        (
            "AVATAR_HD_WEBP_QUALITY",
            laravel_rust_avatar_core::ImageFormat::Webp,
        ),
    ] {
        if let Some(quality) = env.get::<u8>(name) {
            hd.quality.set(format, quality);
        }
    }
    if let Some(path) = env.get::<String>("AVATAR_EXPORT_PATH") {
        hd.export_path = path;
    }
    if let Some(days) = env.get::<u32>("AVATAR_MAX_AGE_DAYS") {
        hd.storage.max_age_days = days;
    }
    if let Some(megabytes) = env.get::<i64>("AVATAR_MAX_STORAGE_MB") {
        hd.storage.max_storage_mb = megabytes;
    }
    if let Some(disk) = env.get::<String>("AVATAR_STORAGE_DISK") {
        hd.storage.disk = Some(disk);
    }
}
