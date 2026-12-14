//! Rendering avatars off the request threads, caching base64 images and building image responses.
//! PHP: the caching in `Avatar::toBase64()` and the response of `HDAvatarResponse::toResponse()`.

use std::sync::Arc;
use std::time::Duration;

use laravel::cache::Repository;
use laravel::http::{IntoResponse, Response};
use laravel_rust_avatar_core::{
    Avatar, AvatarConfig, AvatarFactory, EncodedImage, ExportOptions, ImageFormat, RenderedImage, SpriteSheet,
};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::render_permits;
use crate::error::Error;

/// How long a caller waits for a render permit before the manager answers that it is busy.
const RENDER_WAIT: Duration = Duration::from_secs(10);
const DAY: Duration = Duration::from_secs(86_400);

/// Renders avatars on the blocking thread pool, caches their base64 images and builds image
/// responses.
///
/// One manager belongs to the application; every handler shares it.
#[derive(Clone)]
pub struct AvatarManager {
    factory: AvatarFactory,
    cache_store: Option<String>,
    renders: Arc<Semaphore>,
    #[cfg(feature = "gravatar")]
    pub(crate) gravatar: Option<crate::gravatar::GravatarLookup>,
}

impl std::fmt::Debug for AvatarManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvatarManager")
            .field("cache_store", &self.cache_store)
            .field("config", &self.factory.config())
            .finish()
    }
}

impl AvatarManager {
    /// A manager for `factory` that caches in the store `cache_store` names (the application's
    /// default store when it is `None`) and rasterizes at most `max_renders` avatars at once
    /// (`0`: one per processor).
    #[must_use]
    pub fn new(factory: AvatarFactory, cache_store: Option<String>, max_renders: usize) -> Self {
        Self::with_permits(
            factory,
            cache_store,
            Arc::new(Semaphore::new(render_permits(max_renders))),
        )
    }

    /// A manager that shares its render permits with the template functions.
    pub(crate) fn with_permits(
        factory: AvatarFactory,
        cache_store: Option<String>,
        renders: Arc<Semaphore>,
    ) -> Self {
        Self {
            factory,
            cache_store,
            renders,
            #[cfg(feature = "gravatar")]
            gravatar: None,
        }
    }

    #[cfg(feature = "gravatar")]
    pub(crate) fn with_gravatar_lookup(mut self, gravatar: Option<crate::gravatar::GravatarLookup>) -> Self {
        self.gravatar = gravatar;
        self
    }

    /// The factory every avatar of this manager comes from.
    #[must_use]
    pub fn factory(&self) -> &AvatarFactory {
        &self.factory
    }

    /// The avatar settings.
    #[must_use]
    pub fn config(&self) -> &AvatarConfig {
        self.factory.config()
    }

    /// An avatar for `name`, with its theme, colors and font chosen. PHP: `Avatar::create($name)`.
    ///
    /// ```
    /// use laravel::container::Inject;
    /// use laravel_rust_avatar::{AvatarManager, Shape};
    ///
    /// async fn card(avatars: Inject<AvatarManager>) -> laravel::Result<String> {
    ///     let avatar = avatars.create("Andi Budiman")?;
    ///     let avatar = avatar.set_shape(Shape::Square);
    ///     Ok(avatar.to_svg())
    /// }
    /// ```
    /// # Errors
    ///
    /// The name is longer than the configured limit, which is checked before anything is computed
    /// for the name.
    pub fn create(&self, name: impl AsRef<str>) -> Result<Avatar, Error> {
        let avatar = self.factory.try_create(name)?;
        avatar.check_limits()?;
        Ok(avatar)
    }

    async fn permit(&self) -> Result<OwnedSemaphorePermit, Error> {
        let permit = tokio::time::timeout(RENDER_WAIT, Arc::clone(&self.renders).acquire_owned()).await;
        match permit {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) | Err(_) => Err(Error::Busy),
        }
    }

    /// Runs `job` on the blocking thread pool while holding a render permit, so a cancelled
    /// request can't free the permit while the work goes on.
    async fn offload<T, F>(&self, job: F) -> Result<T, Error>
    where
        F: FnOnce() -> Result<T, laravel_rust_avatar_core::Error> + Send + 'static,
        T: Send + 'static,
    {
        let permit = self.permit().await?;
        let job = move || {
            let _permit = permit;
            job()
        };
        #[cfg(feature = "gravatar")]
        let handle = if laravel::context::Context::current().is_some() {
            laravel::task::spawn_blocking(job)
        } else {
            tokio::task::spawn_blocking(job)
        };
        #[cfg(not(feature = "gravatar"))]
        let handle = laravel::task::spawn_blocking(job);
        handle
            .await
            .map_err(|error| Error::Render(error.to_string()))?
            .map_err(Error::from)
    }

    /// Renders the avatar. PHP: `Avatar::buildAvatar()` and `Avatar::getImageObject()`.
    ///
    /// # Errors
    ///
    /// The avatar is invalid, every render permit is taken, or the renderer failed.
    pub async fn render(&self, avatar: &Avatar) -> Result<RenderedImage, Error> {
        let avatar = avatar.clone();
        self.offload(move || avatar.render()).await
    }

    /// Renders and encodes the avatar with `options`. PHP: `ImageExport::exportImage()`.
    ///
    /// # Errors
    ///
    /// The same errors as [`AvatarManager::render`].
    pub async fn encode(&self, avatar: &Avatar, options: &ExportOptions) -> Result<EncodedImage, Error> {
        let avatar = avatar.clone();
        let options = options.clone();
        self.offload(move || avatar.export_image(&options)).await
    }

    /// Renders one frame per variation and places them side by side.
    /// PHP: `ImageExport::exportSpriteSheet()`.
    ///
    /// # Errors
    ///
    /// The same errors as [`AvatarManager::render`], or an empty or oversized sheet.
    pub async fn sprite_sheet(&self, avatar: &Avatar, sheet: &SpriteSheet) -> Result<RenderedImage, Error> {
        // The sheet is checked before it is copied or a render slot is waited for.
        avatar.check_sprite_sheet(sheet)?;
        let avatar = avatar.clone();
        let sheet = sheet.clone();
        self.offload(move || avatar.render_sprite_sheet(&sheet)).await
    }

    /// Renders a sprite sheet and encodes it, both on the blocking thread pool.
    ///
    /// # Errors
    ///
    /// The same errors as [`AvatarManager::sprite_sheet`], or encoding failed.
    pub async fn encode_sprite_sheet(
        &self,
        avatar: &Avatar,
        sheet: &SpriteSheet,
        options: &ExportOptions,
    ) -> Result<EncodedImage, Error> {
        avatar.check_sprite_sheet(sheet)?;
        let avatar = avatar.clone();
        let sheet = sheet.clone();
        let options = options.clone();
        self.offload(move || {
            avatar
                .render_sprite_sheet(&sheet)?
                .encode(options.format, Some(options.encoder_quality()))
        })
        .await
    }

    /// Renders and encodes a PNG data URI in one blocking job, so the encoding runs off the
    /// request thread like the rendering.
    pub(crate) async fn data_uri(&self, avatar: &Avatar) -> Result<String, Error> {
        let avatar = avatar.clone();
        self.offload(move || {
            avatar
                .render()
                .and_then(|image| image.to_data_uri(ImageFormat::Png))
        })
        .await
    }

    /// The avatar as a `data:image/png;base64,...` URI, cached. PHP: `Avatar::toBase64()` and
    /// `Avatar::__toString()`.
    ///
    /// With caching enabled (the default), the image is read from the cache store under the
    /// avatar's [`cache_key`](Avatar::cache_key) and stored for the configured duration. A zero
    /// duration removes the key instead of storing it, as PHP's `put($key, $value, 0)` does. A
    /// cached value that is not a string is ignored.
    ///
    /// # Errors
    ///
    /// The same errors as [`AvatarManager::render`], or the cache store failed.
    pub async fn to_base64(&self, avatar: &Avatar) -> Result<String, Error> {
        let cache = &self.factory.config().cache;
        if !cache.enabled {
            return self.data_uri(avatar).await;
        }
        let repository = self.repository()?;
        let key = avatar.cache_key();
        if let Some(cached) = Self::cached(&repository, &key).await? {
            return Ok(cached);
        }
        let uri = self.data_uri(avatar).await?;
        repository
            .put(&key, &uri, cache.duration)
            .await
            .map_err(Error::cache)?;
        Ok(uri)
    }

    async fn cached(repository: &Repository, key: &str) -> Result<Option<String>, Error> {
        match repository
            .get::<serde_json::Value>(key)
            .await
            .map_err(Error::cache)?
        {
            Some(serde_json::Value::String(cached)) if !cached.is_empty() => Ok(Some(cached)),
            _ => Ok(None),
        }
    }

    /// An image response for the avatar with the headers in `options`.
    /// PHP: `HDAvatarResponse::toResponse()`.
    ///
    /// # Errors
    ///
    /// The same errors as [`AvatarManager::encode`].
    pub async fn to_response(&self, avatar: &Avatar, options: &ResponseOptions) -> Result<Response, Error> {
        let image = self.encode(avatar, &options.export).await?;
        Ok(options.clone().respond(&image, laravel::now()))
    }

    /// The name of the cache store, or `None` for the default store.
    #[must_use]
    pub fn cache_store_name(&self) -> Option<&str> {
        self.cache_store.as_deref()
    }

    /// The repository of the cache store.
    pub(crate) fn repository(&self) -> Result<Repository, Error> {
        match &self.cache_store {
            Some(name) => laravel::cache::store(name),
            None => laravel::cache::manager().default_store(),
        }
        .map_err(Error::cache)
    }

    /// A small blurred copy of the avatar as a `data:image/...;base64,...` URI, for the
    /// `src` of an `<img>` while a larger image loads. PHP: `Avatar::toPlaceholder()` renders
    /// this synchronously; here it takes a render permit like every other render.
    ///
    /// # Errors
    ///
    /// The same errors as [`AvatarManager::render`].
    pub async fn placeholder(&self, avatar: &Avatar, width: u32, height: u32) -> Result<String, Error> {
        let avatar = avatar.clone();
        self.offload(move || avatar.to_placeholder_sized(width, height))
            .await
    }
}

/// How a browser and shared caches may store an image response.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheControl {
    /// `Cache-Control: no-store`.
    NoStore,
    /// `Cache-Control: private, max-age = N`: only the browser keeps it.
    Private {
        /// How long the browser keeps it.
        max_age: Duration,
    },
    /// `Cache-Control: public, max-age = N`: shared caches keep it too. Only for images whose
    /// URL changes when the image does.
    Public {
        /// How long caches keep it.
        max_age: Duration,
    },
}

impl Default for CacheControl {
    /// One day in the browser.
    fn default() -> Self {
        Self::Private { max_age: DAY }
    }
}

impl CacheControl {
    /// The `Cache-Control` header value.
    #[must_use]
    pub fn header(self) -> String {
        match self {
            Self::NoStore => "no-store".to_owned(),
            Self::Private { max_age } => format!("private, max-age={}", max_age.as_secs()),
            Self::Public { max_age } => format!("public, max-age={}", max_age.as_secs()),
        }
    }

    /// How long caches keep the response, or `None` when they may not store it.
    fn max_age(self) -> Option<Duration> {
        match self {
            Self::NoStore => None,
            Self::Private { max_age } | Self::Public { max_age } => Some(max_age),
        }
    }
}

/// The format, quality and caching of an image response.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ResponseOptions {
    /// The image format and its encoder quality.
    pub export: ExportOptions,
    /// The `Cache-Control` header. The default keeps the image in the browser for a day.
    pub cache_control: CacheControl,
}

impl Default for ResponseOptions {
    /// A PNG that the browser keeps for a day.
    fn default() -> Self {
        Self::new(ImageFormat::Png)
    }
}

impl ResponseOptions {
    /// Options for `format` with its default quality and a day of browser caching.
    #[must_use]
    pub const fn new(format: ImageFormat) -> Self {
        Self {
            export: ExportOptions::new(format),
            cache_control: CacheControl::Private { max_age: DAY },
        }
    }

    /// Sets the encoder quality.
    #[must_use]
    pub fn quality(mut self, quality: u8) -> Self {
        self.export = ExportOptions::new(self.export.format).quality(quality);
        self
    }

    /// Sets the caching.
    #[must_use]
    pub const fn cache_control(mut self, cache_control: CacheControl) -> Self {
        self.cache_control = cache_control;
        self
    }

    /// PHP's `toResponse()` contract: a PNG any cache may keep for a year. Use it only for an
    /// image whose URL changes when the image does, such as the URLs of `cached_url`.
    #[must_use]
    pub const fn public_for_one_year() -> Self {
        Self {
            export: ExportOptions::new(ImageFormat::Png),
            cache_control: CacheControl::Public {
                max_age: Duration::from_secs(31_536_000),
            },
        }
    }

    /// The response for `image` at `now`: the bytes with `Content-Type`, `Cache-Control`,
    /// `Expires`, `Last-Modified` and a quoted `ETag` of the bytes.
    pub fn respond(self, image: &EncodedImage, now: laravel::time::ZonedDateTime) -> Response {
        // The date headers say GMT: a time in another zone is converted first.
        let now = now.with_time_zone(laravel::time::tz::TimeZone::UTC);
        let etag = format!("\"{}\"", hex(&Sha256::digest(image.bytes())));
        let mut headers = vec![
            ("content-type".to_owned(), image.content_type().to_owned()),
            ("cache-control".to_owned(), self.cache_control.header()),
            ("last-modified".to_owned(), http_date(&now)),
            ("etag".to_owned(), etag),
        ];
        if let Some(max_age) = self.cache_control.max_age() {
            let seconds = i64::try_from(max_age.as_secs()).unwrap_or(i64::from(i32::MAX));
            let expires =
                laravel::time::Timestamp::from_second(now.timestamp().as_second().saturating_add(seconds))
                    .unwrap_or(now.timestamp());
            headers.push((
                "expires".to_owned(),
                http_date(&expires.to_zoned_datetime(laravel::time::tz::TimeZone::UTC)),
            ));
        }
        image.bytes().to_vec().with_headers(headers)
    }
}

/// Lower-case hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// `Sun, 06 Nov 1994 08:49:37 GMT`, the format of HTTP dates.
fn http_date(instant: &laravel::time::ZonedDateTime) -> String {
    instant.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

#[cfg(all(test, feature = "bundled-fonts"))]
#[allow(clippy::unwrap_used, reason = "unit tests fail on invalid setup")]
mod tests {
    use super::*;

    fn factory() -> AvatarFactory {
        AvatarFactory::new(laravel_rust_avatar_core::AvatarConfig::laravel_defaults()).unwrap()
    }

    fn image(format: ImageFormat) -> EncodedImage {
        factory()
            .create("Citra")
            .set_dimension(16, 16)
            .render()
            .unwrap()
            .encode(format, None)
            .unwrap()
    }

    fn at(second: i64) -> laravel::time::ZonedDateTime {
        laravel::time::Timestamp::from_second(second)
            .unwrap()
            .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
    }

    async fn body(response: Response) -> Vec<u8> {
        laravel::axum::body::to_bytes(response.into_http().into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec()
    }

    #[tokio::test]
    async fn responses_carry_the_image_and_phps_caching_headers() {
        let png = image(ImageFormat::Png);
        let response = ResponseOptions::new(ImageFormat::Png).respond(&png, at(1_700_000_000));
        let headers = response.headers().clone();
        assert_eq!(body(response).await, png.bytes());
        assert_eq!(headers["content-type"], "image/png");
        assert_eq!(headers["cache-control"], "private, max-age=86400");
        assert_eq!(headers["last-modified"], "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(headers["expires"], "Wed, 15 Nov 2023 22:13:20 GMT");
        let etag = headers["etag"].to_str().unwrap();
        assert_eq!(etag.len(), 66, "quoted, with 64 hexadecimal characters: {etag}");
        let jpeg = image(ImageFormat::Jpeg);
        let other = ResponseOptions::new(ImageFormat::Jpeg).respond(&jpeg, at(1_700_000_000));
        assert_ne!(etag, other.headers()["etag"].to_str().unwrap());

        let response = ResponseOptions::public_for_one_year().respond(&png, at(1_700_000_000));
        assert_eq!(response.headers()["cache-control"], "public, max-age=31536000");
        assert_eq!(response.headers()["expires"], "Wed, 13 Nov 2024 22:13:20 GMT");

        let no_store = ResponseOptions::new(ImageFormat::Png).cache_control(CacheControl::NoStore);
        let response = no_store.respond(&png, at(1_700_000_000));
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert!(response.headers().get("expires").is_none());

        let now = ResponseOptions::new(ImageFormat::Png).cache_control(CacheControl::Private {
            max_age: Duration::ZERO,
        });
        let response = now.respond(&png, at(1_700_000_000));
        assert_eq!(response.headers()["cache-control"], "private, max-age=0");
        assert_eq!(response.headers()["expires"], "Tue, 14 Nov 2023 22:13:20 GMT");
    }

    #[tokio::test]
    async fn a_time_in_another_zone_gives_the_same_headers() {
        let png = image(ImageFormat::Png);
        let utc = ResponseOptions::new(ImageFormat::Png).respond(&png, at(1_700_000_000));
        let brussels = laravel::time::Timestamp::from_second(1_700_000_000)
            .unwrap()
            .to_zoned_datetime(laravel::time::tz::TimeZone::get("Europe/Brussels").unwrap());
        let zoned = ResponseOptions::new(ImageFormat::Png).respond(&png, brussels);
        assert_eq!(zoned.headers(), utc.headers());
        assert_eq!(utc.headers()["last-modified"], "Tue, 14 Nov 2023 22:13:20 GMT");
    }
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_taken_render_pool_answers_busy() {
        let renders = Arc::new(Semaphore::new(1));
        let held = Arc::clone(&renders).try_acquire_owned().unwrap();
        let manager = AvatarManager::with_permits(factory(), None, renders);
        let avatar = manager.create("Citra").unwrap();
        assert!(matches!(manager.render(&avatar).await, Err(Error::Busy)));
        let options = ExportOptions::new(ImageFormat::Png);
        assert!(matches!(
            manager.encode(&avatar, &options).await,
            Err(Error::Busy)
        ));
        // A sheet over the limits is refused before a render slot is even waited for.
        let sheet = SpriteSheet::new((0..65).map(|_| laravel_rust_avatar_core::Variation::new()));
        for error in [
            manager.sprite_sheet(&avatar, &sheet).await.err().unwrap(),
            manager
                .encode_sprite_sheet(&avatar, &sheet, &options)
                .await
                .err()
                .unwrap(),
        ] {
            assert!(
                matches!(
                    error,
                    Error::LimitExceeded {
                        limit: laravel_rust_avatar_core::Limit::SpriteVariations,
                        ..
                    }
                ),
                "{error}"
            );
        }
        drop(held);
    }
}
