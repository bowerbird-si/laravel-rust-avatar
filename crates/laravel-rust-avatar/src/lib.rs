//! Rust port of [`laravolt/avatar`](https://github.com/laravolt/avatar) (8.0.2, MIT) for
//! [Laravel for Rust](https://github.com/laravel/rust-framework): initials avatars as SVG, PNG,
//! JPEG, WebP and base64 data URIs, Gravatar URLs, themes, cached rendering and HD file export.
//! Community package, not affiliated with Laravel.
//!
//! The framework-free half is [`laravel_rust_avatar_core`], whose types this crate re-exports.
//! Register the provider once; every handler shares one [`AvatarManager`]:
//!
//! ```no_run
//! use std::process::ExitCode;
//!
//! use laravel::container::Inject;
//! use laravel::http::Response;
//! use laravel::Application;
//! use laravel_rust_avatar::{AvatarManager, AvatarServiceProvider, ImageFormat, ResponseOptions};
//!
//! fn main() -> ExitCode {
//!     Application::configure()
//!         .with_providers(|providers| {
//!             providers.add(AvatarServiceProvider::new());
//!         })
//!         .with_routing(|routing, _| {
//!             routing.routes(|route| {
//!                 route.get("/avatar", avatar);
//!             });
//!         })
//!         .run()
//! }
//!
//! async fn avatar(avatars: Inject<AvatarManager>) -> laravel::Result<Response> {
//!     let avatar = avatars.create("Andi Budiman")?;
//!     Ok(avatars.to_response(&avatar, &ResponseOptions::new(ImageFormat::Png)).await?)
//! }
//! ```
//!
//! # Template functions
//!
//! With the `minijinja` feature: `{{ avatar_svg("Andi Budiman") }}`, which prints the SVG as
//! PHP's `Avatar::create($name)->toSvg()` does, with the same keyword options as the setters:
//!
//! ```jinja
//! {{ avatar_svg(user.name, width=64, height=64, shape="square") }}
//! {{ avatar_base64(user.name) }}
//! {{ avatar_gravatar(user.email, d="identicon", r="pg") }}
//! ```
//!
//! # HD file export
//!
//! With the `hd` feature, [`HdAvatarService`] stores images on a filesystem disk and manages
//! them: [`HdAvatarService::create_and_export`], [`HdAvatarService::cached_url`] and
//! [`HdAvatarService::perform_cleanup`].
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod config;
mod error;
#[cfg(feature = "gravatar")]
mod gravatar;
#[cfg(feature = "hd")]
mod hd;
mod manager;
mod provider;
#[cfg(feature = "minijinja")]
mod views;

pub use crate::config::AvatarSettings;
pub use crate::error::Error;
#[cfg(feature = "gravatar")]
pub use crate::gravatar::ResolvedAvatar;
#[cfg(feature = "hd")]
pub use crate::hd::{
    ApiResponse, AvatarData, AvatarExport, AvatarInfo, AvatarSummary, BorderInfo, CleanupReport, Dimensions,
    ExportMetadata, ExportPathStats, FormatExport, HdAvatar, HdAvatarService, HealthReport, HealthStatus,
    InfoConfiguration, OptimizationReport, OptimizationSummary, Performance, ResponseMetadata,
    ResponsiveSizeInfo, StorageStats, StoredFile, Styling,
};
pub use crate::manager::{AvatarManager, CacheControl, ResponseOptions};
pub use crate::provider::AvatarServiceProvider;
pub use laravel_rust_avatar_core::*;

use laravel::container::Inject;
use laravel::http::Response;

/// The version of this crate.
///
/// ```
/// assert_eq!(laravel_rust_avatar::version(), env!("CARGO_PKG_VERSION"));
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The application's avatar manager, for the methods on it.
///
/// # Errors
///
/// The provider is not registered, or its settings are invalid.
pub async fn manager() -> laravel::Result<Inject<AvatarManager>> {
    laravel::resolve::<AvatarManager>().await
}

/// An avatar for `name`. PHP: `Avatar::create($name)`.
///
/// # Errors
///
/// The name is longer than the configured limit, or the provider is not registered.
pub async fn create(name: &str) -> laravel::Result<Avatar> {
    Ok(manager().await?.create(name)?)
}

/// The SVG of the avatar for `name`. PHP: `Avatar::create($name)->toSvg()`.
///
/// # Errors
///
/// The same errors as [`create`].
pub async fn svg(name: &str) -> laravel::Result<String> {
    Ok(create(name).await?.to_svg())
}

/// The avatar for `name` as a cached `data:image/png;base64,...` URI.
/// PHP: `Avatar::create($name)->toBase64()`.
///
/// # Errors
///
/// Rendering failed, the cache store failed, or the same errors as [`create`].
pub async fn base64(name: &str) -> laravel::Result<String> {
    let manager = manager().await?;
    Ok(manager.to_base64(&manager.create(name)?).await?)
}

/// The Gravatar URL of `name`. PHP: `Avatar::create($name)->toGravatar()`.
///
/// # Errors
///
/// The same errors as [`create`].
pub async fn gravatar(name: &str) -> laravel::Result<String> {
    Ok(create(name).await?.to_gravatar())
}

/// An image response for the avatar, kept in the browser for a day.
///
/// # Errors
///
/// Rendering failed.
pub async fn response(avatar: &Avatar, format: ImageFormat) -> laravel::Result<Response> {
    Ok(manager()
        .await?
        .to_response(avatar, &ResponseOptions::new(format))
        .await?)
}

/// The application's HD avatar service.
///
/// # Errors
///
/// The provider is not registered, or its settings are invalid.
#[cfg(feature = "hd")]
pub async fn hd() -> laravel::Result<Inject<HdAvatarService>> {
    laravel::resolve::<HdAvatarService>().await
}
