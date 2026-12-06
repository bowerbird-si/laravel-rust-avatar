//! The service provider. PHP: `Laravolt\Avatar\ServiceProvider`.

use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel_rust_avatar_core::{AvatarFactory, InitialsGenerator};

use crate::config::AvatarSettings;
use crate::hd::HdAvatarService;
use crate::config::render_permits;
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
#[derive(Clone)]
pub struct AvatarServiceProvider {
    generator: Option<Arc<dyn InitialsGenerator>>,
}

impl Default for AvatarServiceProvider {
    fn default() -> Self {
        Self { generator: None }
    }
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

        let for_manager = Arc::clone(&factory);
        let manager_settings = settings.clone();
        app.singleton(move |_app: Container| {
            let factory = Arc::clone(&for_manager);
            let settings = manager_settings.clone();
            async move {
                match factory.as_ref() {
                    Ok(factory) => Ok(AvatarManager::new(factory.clone(), &settings)),
                    Err(message) => Err(laravel::abort_with(
                        500,
                        format!("the avatar settings are invalid: {message}"),
                    )),
                }
            }
        });

        #[cfg(feature = "hd")]
        app.singleton(move |app: Container| {
            let hd = settings.hd.clone();
            async move {
                let manager: Arc<AvatarManager> = app.resolve::<AvatarManager>().await?.into();
                Ok(HdAvatarService::new(manager.as_ref().clone(), hd))
            }
        });

        #[cfg(feature = "minijinja")]
        {
            let renders = Arc::new(tokio::sync::Semaphore::new(render_permits(settings.max_renders)));
            let factory = Arc::clone(&factory);
            app.views().minijinja(move |env| crate::views::register(env, Arc::clone(&factory), Arc::clone(&renders)));
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let manager: Arc<AvatarManager> = app.resolve::<AvatarManager>().await?.into();
        if let Some(name) = &manager.cache_store_name() {
            laravel::cache::store(name)?;
        }

        #[cfg(feature = "hd")]
        {
            let service: Arc<HdAvatarService> = app.resolve::<HdAvatarService>().await?.into();
            check_export_path(service.export_path())?;
            let storage = service.storage();
            check_directory(&storage.directory)?;
            service.disk().map(|_| ()).map_err(|error| laravel::abort_with(500, error.to_string()))?;
        }
        Ok(())
    }
}

/// The export path must be a relative path inside the disk: cleanup lists everything under it.
#[cfg(feature = "hd")]
fn check_export_path(path: &str) -> laravel::Result<()> {
    check_directory(path)
}

#[cfg(feature = "hd")]
fn check_directory(path: &str) -> laravel::Result<()> {
    let invalid = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.split('/').any(|segment| segment.is_empty() || segment == ".." || segment == ".");
    if invalid {
        return Err(laravel::abort_with(
            500,
            format!("the avatar storage directory `{path}` must be a relative path without `..`"),
        ));
    }
    Ok(())
}
