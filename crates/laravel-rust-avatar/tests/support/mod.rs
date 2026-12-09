//! Common setup for the adapter's integration tests. Each test file uses the helpers it needs.
#![allow(dead_code, reason = "each test file uses the helpers it needs")]

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_rust_avatar::{AvatarServiceProvider, AvatarSettings};

/// A testing application with `provider` for the avatars, before any settings, routing or disks.
pub fn app_builder_with(provider: AvatarServiceProvider) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(provider);
        })
        .with_views(|views, _| {
            views.namespace("tests", "tests/views");
        })
}

/// A testing application with the avatar provider, before any settings, routing or disks.
pub fn app_builder() -> ApplicationBuilder {
    app_builder_with(AvatarServiceProvider::new())
}

/// `builder` with the avatar settings changed by `configure`.
pub fn with_settings(
    builder: ApplicationBuilder,
    configure: impl FnOnce(&mut AvatarSettings) + 'static,
) -> ApplicationBuilder {
    builder.with_config(move |config, _| configure(config.section_mut::<AvatarSettings>()))
}
