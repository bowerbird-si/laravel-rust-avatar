//! Optional Gravatar lookup before rendering initials.

use std::time::Duration;

use laravel::cache::CacheManager;
use laravel::context::Context;
use laravel_rust_gravatar::{Gravatar, GravatarConfig, core::Options};
use sha2::{Digest, Sha256};

use crate::manager::hex;
use crate::{AvatarManager, AvatarSettings, Error};

/// An avatar resolved by the Gravatar-first methods on [`AvatarManager`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResolvedAvatar {
    /// A URL for an avatar confirmed by Gravatar.
    GravatarUrl(String),
    /// Escaped SVG markup for the locally generated initials.
    LocalSvg(String),
    /// The locally generated initials as a PNG data URI.
    LocalBase64(String),
}

#[derive(Clone)]
pub(crate) struct GravatarLookup {
    group: String,
    service: Gravatar,
    options: Options,
    positive_ttl: Duration,
    negative_ttl: Duration,
}

impl GravatarLookup {
    pub(crate) fn new(settings: &AvatarSettings, config: &GravatarConfig) -> Option<Self> {
        let group = settings.gravatar_group.clone();
        let mut options = config.core().options(&group).ok()?;
        // Serve the confirmed image even when the group's URL settings normally force a default.
        options.force_default = false;

        // exists() probes the service's default group. Apply the selected group's settings there
        // so its host, rating, extension and size agree with the URL returned to the caller.
        let mut probe_config = config.clone();
        probe_config.secure = options.secure;
        probe_config.size = options.size;
        probe_config.force_extension = options.force_extension;
        probe_config.maximum_rating = options.maximum_rating;
        Some(Self {
            group,
            service: Gravatar::from_config(&probe_config),
            options,
            positive_ttl: Duration::from_secs(settings.gravatar_positive_ttl),
            negative_ttl: Duration::from_secs(settings.gravatar_negative_ttl),
        })
    }

    fn ttl(&self, found: bool) -> Duration {
        if found {
            self.positive_ttl
        } else {
            self.negative_ttl
        }
    }

    fn cache_key(&self, probe_url: &str) -> String {
        // The probe URL contains the dependency's SHA-256 email hash and effective probe settings.
        let mut hash = Sha256::new();
        hash.update(self.group.as_bytes());
        hash.update([0]);
        hash.update(probe_url.as_bytes());
        format!("avatar:gravatar:exists:v1:{}", hex(&hash.finalize()))
    }
}

impl AvatarManager {
    /// Looks up a Gravatar image or renders the name as initials SVG.
    ///
    /// The manager registered by [`AvatarServiceProvider`](crate::AvatarServiceProvider) uses
    /// the configured Gravatar group and Laravel cache store. An invalid email, an unknown group,
    /// or an unsuccessful probe yields local SVG, as does a confirmed miss. PHP equivalents are
    /// `Gravatar::exists($email)` and `Avatar::create($name)->toSvg()`.
    ///
    /// ```
    /// use laravel_rust_avatar::{AvatarManager, Error, ResolvedAvatar};
    ///
    /// async fn avatar(
    ///     avatars: &AvatarManager,
    ///     email: &str,
    ///     name: &str,
    /// ) -> Result<ResolvedAvatar, Error> {
    ///     avatars.resolve_gravatar_or_svg(email, name).await
    /// }
    /// ```
    ///
    /// # Errors
    /// Local rendering was needed and the name or avatar settings exceeded a render limit.
    pub async fn resolve_gravatar_or_svg(&self, email: &str, name: &str) -> Result<ResolvedAvatar, Error> {
        if let Some(url) = self.confirmed_gravatar_url(email).await {
            return Ok(ResolvedAvatar::GravatarUrl(url));
        }
        Ok(ResolvedAvatar::LocalSvg(self.create(name)?.to_svg()))
    }

    /// Looks up a Gravatar image or renders the name as a local PNG data URI.
    ///
    /// Lookup uses the same policy as [`Self::resolve_gravatar_or_svg`]. The local PNG is
    /// rendered on the blocking pool even when the cache is unavailable. PHP equivalents are
    /// `Gravatar::exists($email)` and `Avatar::create($name)->toBase64()`.
    ///
    /// ```
    /// use laravel_rust_avatar::{AvatarManager, Error, ResolvedAvatar};
    ///
    /// async fn avatar(
    ///     avatars: &AvatarManager,
    ///     email: &str,
    ///     name: &str,
    /// ) -> Result<ResolvedAvatar, Error> {
    ///     avatars.resolve_gravatar_or_base64(email, name).await
    /// }
    /// ```
    ///
    /// # Errors
    /// Local rendering was needed and the avatar was invalid, the render pool was busy,
    /// or rendering or PNG encoding failed.
    pub async fn resolve_gravatar_or_base64(&self, email: &str, name: &str) -> Result<ResolvedAvatar, Error> {
        if let Some(url) = self.confirmed_gravatar_url(email).await {
            return Ok(ResolvedAvatar::GravatarUrl(url));
        }
        let avatar = self.create(name)?;
        Ok(ResolvedAvatar::LocalBase64(self.data_uri(&avatar).await?))
    }

    async fn confirmed_gravatar_url(&self, email: &str) -> Option<String> {
        let lookup = self.gravatar.as_ref()?;
        // The dependency's Laravel HTTP client requires an application context.
        Context::current()?;
        let url = lookup.options.url(email).ok()?;

        let repository = if lookup.positive_ttl.is_zero() && lookup.negative_ttl.is_zero() {
            None
        } else {
            let cache = laravel::resolve::<CacheManager>().await.ok();
            cache.and_then(|cache| match self.cache_store_name() {
                Some(name) => cache.store(name).ok(),
                None => cache.default_store().ok(),
            })
        };
        let key = lookup.cache_key(lookup.service.exists_url(email).ok()?.as_str());
        if let Some(repository) = &repository
            && let Ok(Some(found)) = repository.get::<bool>(&key).await
            && !lookup.ttl(found).is_zero()
        {
            return found.then(|| url.into_string());
        }

        let found = lookup.service.exists(email).await.ok()?;
        let ttl = lookup.ttl(found);
        if let Some(repository) = &repository
            && !ttl.is_zero()
        {
            let _ = repository.put(&key, &found, ttl).await;
        }
        found.then(|| url.into_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unit tests fail on invalid setup")]
mod tests {
    use laravel::config::Env;

    use super::*;

    #[test]
    fn cache_key_contains_only_a_namespace_and_digest() {
        let config = GravatarConfig::from_env(&Env::default());
        let settings = AvatarSettings::from_env(&Env::default());
        let mut lookup = GravatarLookup::new(&settings, &config).unwrap();
        let email = "jane@example.com";
        let probe_url = lookup.service.exists_url(email).unwrap();
        let key = lookup.cache_key(probe_url.as_str());
        let digest = key.strip_prefix("avatar:gravatar:exists:v1:").unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(!key.contains(email));

        let upper = lookup.service.exists_url("JANE@EXAMPLE.COM").unwrap();
        assert_eq!(lookup.cache_key(upper.as_str()), key);
        lookup.group = "profiles".into();
        assert_ne!(lookup.cache_key(probe_url.as_str()), key);
    }
}
