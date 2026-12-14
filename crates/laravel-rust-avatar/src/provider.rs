//! The service provider. PHP: `Laravolt\Avatar\ServiceProvider`.

use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel_rust_avatar_core::{AvatarFactory, InitialsGenerator};
use tokio::sync::Semaphore;

use crate::config::{AvatarSettings, render_permits};
#[cfg(feature = "hd")]
use crate::hd::HdAvatarService;
use crate::manager::AvatarManager;

/// Registers the avatar settings, the [`AvatarManager`], the [`HdAvatarService`] (feature `hd`)
/// and the MiniJinja functions (feature `minijinja`).
///
/// ```
/// use laravel::Application;
/// use laravel_rust_avatar::AvatarServiceProvider;
///
/// # let _builder = Application::configure().with_providers(|providers| {
/// providers.add(AvatarServiceProvider::new());
/// # });
/// ```
#[derive(Clone, Default)]
pub struct AvatarServiceProvider {
    generator: Option<Arc<dyn InitialsGenerator>>,
}

impl std::fmt::Debug for AvatarServiceProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvatarServiceProvider")
            .field("custom_generator", &self.generator.is_some())
            .finish()
    }
}

impl AvatarServiceProvider {
    /// The provider with the default initials generator.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Draws initials with another generator. PHP: a `generator` other than the default in the
    /// config, which the container binding `avatar.generator` instantiates.
    #[must_use]
    pub fn generator(self, generator: impl InitialsGenerator) -> Self {
        Self {
            generator: Some(Arc::new(generator)),
        }
    }
}

impl ServiceProvider for AvatarServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
        crate::config::apply_php_env(config, env);
        #[cfg(feature = "gravatar")]
        config.discover("laravel_rust_gravatar", env);
    }

    fn register(&self, app: &mut Registrar) {
        let settings = app.config().section::<AvatarSettings>().clone();
        // The factory is built here because the template functions need it synchronously. An
        // invalid setting surfaces when the manager is resolved, which `boot` does.
        let mut factory = AvatarFactory::new(settings.avatar.clone());
        if let Ok(built) = &mut factory
            && let Some(generator) = &self.generator
        {
            *built = built.clone().with_generator(Arc::clone(generator));
        }
        let factory = Arc::new(factory.map_err(|error| error.to_string()));
        // One pool of render permits for the manager and for the template functions.
        let renders = Arc::new(Semaphore::new(render_permits(settings.max_renders)));
        #[cfg(feature = "minijinja")]
        let for_views = Arc::clone(&renders);

        let for_manager = Arc::clone(&factory);
        let cache_store = settings.cache_store.clone();
        #[cfg(feature = "gravatar")]
        let gravatar = crate::gravatar::GravatarLookup::new(
            &settings,
            app.config().section::<laravel_rust_gravatar::GravatarConfig>(),
        );
        app.singleton(move |_app: Container| {
            let factory = Arc::clone(&for_manager);
            let renders = Arc::clone(&renders);
            let cache_store = cache_store.clone();
            #[cfg(feature = "gravatar")]
            let gravatar = gravatar.clone();
            async move {
                match factory.as_ref() {
                    Ok(factory) => {
                        let manager = AvatarManager::with_permits(factory.clone(), cache_store, renders);
                        #[cfg(feature = "gravatar")]
                        let manager = manager.with_gravatar_lookup(gravatar);
                        Ok(manager)
                    }
                    Err(message) => Err(laravel::abort_with(
                        500,
                        format!("the avatar settings are invalid: {message}"),
                    )),
                }
            }
        });

        #[cfg(feature = "hd")]
        {
            let hd = settings.hd.clone();
            app.singleton(move |app: Container| {
                let hd = hd.clone();
                async move {
                    let manager = app.resolve::<AvatarManager>().await?;
                    Ok(HdAvatarService::new(Arc::unwrap_or_clone(manager), hd))
                }
            });
        }

        #[cfg(feature = "minijinja")]
        {
            let factory = Arc::clone(&factory);
            app.views().minijinja(move |env| {
                crate::views::register(env, Arc::clone(&factory), Arc::clone(&for_views))
            });
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let manager = app.resolve::<AvatarManager>().await?;
        if let Some(name) = manager.cache_store_name() {
            laravel::cache::store(name)?;
        }

        #[cfg(feature = "hd")]
        {
            let service = app.resolve::<HdAvatarService>().await?;
            check_directory("export path", service.export_path())?;
            check_directory("storage directory", &service.storage().directory)?;
        }
        Ok(())
    }
}

/// A directory that cleanup lists must be a relative path inside the disk.
#[cfg(feature = "hd")]
fn check_directory(what: &str, path: &str) -> laravel::Result<()> {
    let inside = !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if inside {
        return Ok(());
    }
    Err(laravel::abort_with(
        500,
        format!("the avatar {what} `{path}` must be a relative path without `.` or `..` segments"),
    ))
}
