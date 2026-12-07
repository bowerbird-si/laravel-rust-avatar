//! HD avatars: file export, responsive sizes, cached URLs and storage management.
//!
//! PHP: `HDAvatarResponse`, `HDAvatar` and the `StorageOptimization` trait.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use laravel::http::Response;
use laravel::storage::Disk;
use laravel::stream::TryStreamExt;
use laravel_rust_avatar_core::{
    Avatar, ExportOptions, HdConfig, ImageFormat, Limit, ResponsiveSize, ResponsiveSizes, SpriteSheet,
    StorageConfig, sanitize_storage_name,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::Error;
use crate::manager::{AvatarManager, ResponseOptions, hex};

/// How long a stored file's URL stays in the cache (PHP: seven days).
const URL_CACHE_TTL: Duration = Duration::from_secs(7 * 86_400);
/// After a quota cleanup, the directory holds at most this share of the limit (PHP: 80%).
const QUOTA_TARGET: f64 = 0.8;
/// A usage above this share of the limit is a warning in the health check (PHP: 90%).
const QUOTA_WARNING: f64 = 0.9;
const MIB: f64 = 1_048_576.0;

/// A file written to a disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct StoredFile {
    /// The file's path on the disk.
    pub path: String,
    /// The image format.
    pub format: ImageFormat,
    /// The image width in pixels.
    pub width: u32,
    /// The image height in pixels.
    pub height: u32,
    /// The file size in bytes.
    pub size_bytes: u64,
}

/// Width and height in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Dimensions {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
}

/// Exports avatar images to a storage disk and manages the files there.
///
/// One service belongs to the application. PHP keeps the same state on every `HDAvatar`
/// instance: the HD settings and the storage disk and directory.
///
/// ```
/// use laravel::container::Inject;
/// use laravel_rust_avatar::{Error, HdAvatarService, ImageFormat};
///
/// async fn export(avatars: Inject<HdAvatarService>) -> Result<String, Error> {
///     let mut hd = avatars.create("Jane Doe")?;
///     let file = hd.export(ImageFormat::Png).await?;
///     Ok(file.path)
/// }
/// ```
#[derive(Clone)]
pub struct HdAvatarService(Arc<Inner>);

struct Inner {
    manager: AvatarManager,
    hd: HdConfig,
}

impl std::fmt::Debug for HdAvatarService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HdAvatarService").field("hd", &self.0.hd).finish()
    }
}

impl HdAvatarService {
    /// A service that renders with `manager` and follows the HD settings `hd`.
    #[must_use]
    pub fn new(manager: AvatarManager, hd: HdConfig) -> Self {
        Self(Arc::new(Inner { manager, hd }))
    }

    /// The manager that renders every image.
    #[must_use]
    pub fn manager(&self) -> &AvatarManager {
        &self.0.manager
    }

    /// The HD settings.
    #[must_use]
    pub fn config(&self) -> &HdConfig {
        &self.0.hd
    }

    /// The storage management settings.
    #[must_use]
    pub fn storage(&self) -> &StorageConfig {
        &self.0.hd.storage
    }

    /// The same service with other storage settings. PHP: `configureStorage()`,
    /// `setCompressionEnabled()` and `setMaxFileAge()`.
    #[must_use]
    pub fn with_storage(&self, storage: StorageConfig) -> Self {
        let mut hd = self.0.hd.clone();
        hd.storage = storage;
        Self::new(self.0.manager.clone(), hd)
    }

    /// The directory exports go to, relative to the disk's root.
    #[must_use]
    pub fn export_path(&self) -> &str {
        &self.0.hd.export_path
    }

    /// The responsive size called `name`.
    ///
    /// # Errors
    ///
    /// No responsive size has that name.
    pub fn responsive_size(&self, name: &str) -> Result<ResponsiveSize, Error> {
        self.0.hd.responsive_size(name).map_err(Error::from)
    }

    pub(crate) fn disk(&self) -> Result<Disk, Error> {
        match &self.storage().disk {
            Some(name) => laravel::storage::disk(name),
            None => laravel::storage::default_disk(),
        }
        .map_err(Error::storage)
    }

    fn check_batch(&self, count: usize) -> Result<(), Error> {
        let max = self.0.manager.config().limits.max_batch_size;
        if count > max {
            return Err(Error::LimitExceeded {
                limit: Limit::BatchSize,
                actual: count as u64,
                max: max as u64,
            });
        }
        Ok(())
    }

    /// Renders `avatar` with `options` and writes it to `path`.
    async fn write(
        &self,
        disk: &Disk,
        avatar: &Avatar,
        path: &str,
        options: &ExportOptions,
    ) -> Result<StoredFile, Error> {
        make_directory(disk, path).await?;
        let image = self.0.manager.encode(avatar, options).await?;
        disk.put(path, image.bytes().to_vec())
            .await
            .map_err(Error::storage)?;
        Ok(StoredFile {
            path: path.to_owned(),
            format: image.format(),
            width: image.width(),
            height: image.height(),
            size_bytes: image.bytes().len() as u64,
        })
    }

    async fn url(&self, disk: &Disk, path: &str) -> Result<String, Error> {
        disk.url(path).await.map_err(Error::storage)
    }

    /// The files under `directory` with their size and modification time.
    async fn entries(&self, disk: &Disk, directory: &str) -> Result<Vec<Entry>, Error> {
        let paths: Vec<String> = disk
            .all_files(directory)
            .try_collect()
            .await
            .map_err(Error::storage)?;
        let mut entries = Vec::with_capacity(paths.len());
        for path in paths {
            let size = disk.size(&path).await.map_err(Error::storage)?;
            let modified = disk.last_modified(&path).await.map_err(Error::storage)?;
            entries.push(Entry { path, size, modified });
        }
        Ok(entries)
    }

    // -------------------------------------------------------------------------------------------
    // HDAvatarResponse

    /// An HD avatar for `name`. PHP: `new HDAvatarResponse()` and `createHD()`. With HD mode on
    /// (the default) the avatar is `hd.width × hd.height` with `hd.font_size`.
    ///
    /// # Errors
    ///
    /// The name is longer than the configured limit.
    pub fn create(&self, name: impl Into<String>) -> Result<HdAvatar, Error> {
        let hd = &self.0.hd;
        let mut avatar = self.0.manager.create(name)?;
        if hd.enabled {
            avatar = avatar
                .set_dimension(hd.width, hd.height)
                .set_font_size(hd.font_size);
        }
        Ok(HdAvatar {
            service: self.clone(),
            avatar,
            hd: hd.clone(),
            sizes: hd.responsive_sizes.clone(),
            exported: Vec::new(),
        })
    }

    /// Exports the avatar to `<export path>/<hash>_<unix time>.<ext>`.
    /// PHP: `HDAvatarResponse::export()`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn export(&self, avatar: &Avatar, options: &ExportOptions) -> Result<StoredFile, Error> {
        let now = laravel::now();
        let path = format!(
            "{}/{}_{}.{}",
            self.export_path(),
            avatar.content_hash(),
            now.timestamp().as_second(),
            options.format.extension()
        );
        self.write(&self.disk()?, avatar, &path, options).await
    }

    /// Exports the avatar at every named size. The avatar itself is not changed; PHP's
    /// `exportResponsive()` restores the dimensions afterwards.
    ///
    /// # Errors
    ///
    /// Rendering or writing any size failed.
    pub async fn export_responsive(
        &self,
        avatar: &Avatar,
        sizes: &ResponsiveSizes,
        options: &ExportOptions,
    ) -> Result<Vec<StoredFile>, Error> {
        let disk = self.disk()?;
        let now = laravel::now().timestamp().as_second();
        let mut files = Vec::with_capacity(sizes.len());
        for (name, size) in sizes.iter() {
            let sized = sized(avatar.clone(), size);
            let path = format!(
                "{}/{}_{}_{}.{}",
                self.export_path(),
                sized.content_hash(),
                name,
                now,
                options.format.extension()
            );
            files.push(self.write(&disk, &sized, &path, options).await?);
        }
        Ok(files)
    }

    /// The URL of the avatar at `size` (`"medium"` when `None`), writing the file when it is
    /// not there yet. The file is named `<export path>/<hash>_<size>.<ext>`, so a later call
    /// for the same image finds it.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed, or the disk has no URL.
    pub async fn cached_url(
        &self,
        avatar: &Avatar,
        sizes: &ResponsiveSizes,
        format: ImageFormat,
        size: Option<&str>,
    ) -> Result<String, Error> {
        let size = size.unwrap_or("medium");
        let avatar = sizes
            .get(size)
            .map_or_else(|| avatar.clone(), |size| sized(avatar.clone(), size));
        let path = format!(
            "{}/{}_{}.{}",
            self.export_path(),
            avatar.content_hash(),
            size,
            format.extension()
        );
        let disk = self.disk()?;
        if !disk.exists(&path).await.map_err(Error::storage)? {
            let options = ExportOptions::new(format);
            self.write(&disk, &avatar, &path, &options).await?;
        }
        self.url(&disk, &path).await
    }

    /// Exports every name at the responsive size `size` (`"medium"` when `None`) and returns
    /// the files. PHP: `HDAvatarResponse::batchExport()`.
    ///
    /// # Errors
    ///
    /// The batch is longer than the configured limit, or rendering or writing failed.
    pub async fn batch_export(
        &self,
        names: &[&str],
        sizes: &ResponsiveSizes,
        options: &ExportOptions,
        size: Option<&str>,
    ) -> Result<Vec<StoredFile>, Error> {
        self.check_batch(names.len())?;
        let size = size.unwrap_or("medium");
        let mut files = Vec::with_capacity(names.len());
        for name in names {
            let hd = self.create(*name)?;
            let avatar = sizes
                .get(size)
                .map_or_else(|| hd.avatar().clone(), |size| sized(hd.avatar().clone(), size));
            files.push(self.export(&avatar, options).await?);
        }
        Ok(files)
    }

    /// An image response with the headers in `options`. PHP: `HDAvatarResponse::toResponse()`.
    ///
    /// # Errors
    ///
    /// Rendering failed.
    pub async fn to_response(&self, avatar: &Avatar, options: &ResponseOptions) -> Result<Response, Error> {
        self.0.manager.to_response(avatar, options).await
    }

    /// A blurred 64×64 PNG data URI of the avatar. PHP: `HDAvatarResponse::toPlaceholder()`.
    ///
    /// # Errors
    ///
    /// Rendering failed.
    pub async fn to_placeholder(&self, avatar: &Avatar) -> Result<String, Error> {
        self.0.manager.placeholder(avatar, 64, 64).await
    }

    /// Deletes the exported files under the export path that are older than `max_age`.
    /// PHP: `HDAvatarResponse::cleanup()`.
    ///
    /// # Errors
    ///
    /// The disk could not be listed or written.
    pub async fn cleanup(&self, max_age: Duration) -> Result<CleanupReport, Error> {
        let disk = self.disk()?;
        let mut report = CleanupReport::default();
        if let Some(cutoff) = system_now().checked_sub(max_age) {
            let entries = self.entries(&disk, self.export_path()).await?;
            remove_older_than(&disk, &mut report, &entries, cutoff).await?;
        }
        Ok(report)
    }

    // -------------------------------------------------------------------------------------------
    // StorageOptimization

    /// Renders the avatar and stores it as `<directory>/<name>_<hash>_<date>.<ext>`.
    /// PHP: `StorageOptimization::storeOptimized()`, which returns the URL; call
    /// [`stored_url`](Self::stored_url) for it.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn store_optimized(
        &self,
        avatar: &Avatar,
        options: &ExportOptions,
    ) -> Result<StoredFile, Error> {
        let prefix = format!("{}_", sanitize_storage_name(avatar.name()));
        self.store_named(avatar, &prefix, options).await
    }

    /// Stores the avatar as `<directory>/<prefix><hash>_<date>.<ext>`.
    async fn store_named(
        &self,
        avatar: &Avatar,
        prefix: &str,
        options: &ExportOptions,
    ) -> Result<StoredFile, Error> {
        let filename = format!(
            "{}{}_{}.{}",
            prefix,
            avatar.content_hash(),
            laravel::now().strftime("%Y-%m-%d"),
            options.format.extension()
        );
        let path = format!("{}/{}", self.storage().directory, filename);
        self.write(&self.disk()?, avatar, &path, options).await
    }

    /// The URL of a stored file.
    ///
    /// # Errors
    ///
    /// The disk has no URL for its files.
    pub async fn stored_url(&self, file: &StoredFile) -> Result<String, Error> {
        self.url(&self.disk()?, &file.path).await
    }

    /// Stores every name. PHP: `StorageOptimization::batchStoreOptimized()`.
    ///
    /// # Errors
    ///
    /// The batch is longer than the configured limit, or rendering or writing failed.
    pub async fn batch_store_optimized(
        &self,
        names: &[&str],
        options: &ExportOptions,
    ) -> Result<Vec<StoredFile>, Error> {
        self.check_batch(names.len())?;
        let mut files = Vec::with_capacity(names.len());
        for name in names {
            let avatar = self.0.manager.create(*name)?;
            files.push(self.store_optimized(&avatar, options).await?);
        }
        Ok(files)
    }

    /// The URL of the stored avatar, from the cache when the file is still there. The URL is
    /// cached for seven days. PHP: `StorageOptimization::getCachedOrGenerate()`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed, the disk has no URL, or the cache store failed.
    pub async fn cached_or_generate(
        &self,
        avatar: &Avatar,
        options: &ExportOptions,
    ) -> Result<String, Error> {
        let key = format!("avatar_url_{}", cache_key_digest(self.storage(), avatar, options));
        let repository = self.0.manager.repository()?;
        let cached: Option<CachedUrl> = repository
            .get(&key)
            .await
            .map_err(Error::cache)?
            .and_then(|value| serde_json::from_value(value).ok());
        let disk = self.disk()?;
        if let Some(cached) = cached
            && disk.exists(&cached.path).await.map_err(Error::storage)?
        {
            return Ok(cached.url);
        }
        let file = self.store_optimized(avatar, options).await?;
        let url = self.url(&disk, &file.path).await?;
        let cached = CachedUrl {
            url: url.clone(),
            path: file.path,
        };
        repository
            .put(
                &key,
                serde_json::to_value(cached).map_err(Error::cache)?,
                URL_CACHE_TTL,
            )
            .await
            .map_err(Error::cache)?;
        Ok(url)
    }

    /// Removes files older than the maximum age, then files over the storage quota (largest
    /// first, down to 80% of the quota; a quota of `0` is unlimited), then files with the same
    /// content as an older file. PHP: `StorageOptimization::performCleanup()`.
    ///
    /// ```
    /// use laravel::container::Inject;
    /// use laravel_rust_avatar::{CleanupReport, Error, HdAvatarService};
    ///
    /// async fn cleanup(avatars: Inject<HdAvatarService>) -> Result<CleanupReport, Error> {
    ///     avatars.perform_cleanup().await
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// The disk could not be listed, read or written.
    pub async fn perform_cleanup(&self) -> Result<CleanupReport, Error> {
        let storage = self.storage();
        let disk = self.disk()?;
        let mut report = CleanupReport::default();
        let max_age = Duration::from_secs(u64::from(storage.max_age_days) * 86_400);
        if let Some(cutoff) = system_now().checked_sub(max_age) {
            let entries = self.entries(&disk, &storage.directory).await?;
            remove_older_than(&disk, &mut report, &entries, cutoff).await?;
        }

        let limit = u64::try_from(storage.max_storage_mb).unwrap_or(0) * 1024 * 1024;
        if storage.has_storage_limit() {
            let mut entries = self.entries(&disk, &storage.directory).await?;
            let total: u64 = entries.iter().map(|entry| entry.size).sum();
            if total > limit {
                // Largest first; equal sizes by path, so the choice is the same every time.
                entries.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
                let target = total as f64 - QUOTA_TARGET * limit as f64;
                let mut removed = 0.0;
                for entry in entries {
                    if removed >= target {
                        break;
                    }
                    disk.delete(&entry.path).await.map_err(Error::storage)?;
                    removed += entry.size as f64;
                    report.freed_bytes += entry.size;
                    report.large_files.push(entry.path);
                }
            }
        }

        let mut seen: HashMap<String, (String, Option<SystemTime>)> = HashMap::new();
        for entry in self.entries(&disk, &storage.directory).await? {
            let content = disk.get(&entry.path).await.map_err(Error::storage)?;
            let hash = hex(&Sha256::digest(&content));
            match seen.get(&hash).cloned() {
                None => {
                    seen.insert(hash, (entry.path, entry.modified));
                }
                Some((existing, existing_time)) => {
                    // Keep the older file: the newer one is a duplicate.
                    let current_is_newer = match (entry.modified, existing_time) {
                        (Some(current), Some(existing)) => current > existing,
                        (Some(_), None) => true,
                        (None, _) => false,
                    };
                    let (duplicate, kept) = if current_is_newer {
                        (entry.path.clone(), (existing, existing_time))
                    } else {
                        (existing.clone(), (entry.path.clone(), entry.modified))
                    };
                    let size = if current_is_newer {
                        entry.size
                    } else {
                        disk.size(&duplicate).await.map_err(Error::storage)?
                    };
                    disk.delete(&duplicate).await.map_err(Error::storage)?;
                    report.freed_bytes += size;
                    report.duplicate_files.push(duplicate);
                    seen.insert(hash, kept);
                }
            }
        }
        Ok(report)
    }

    /// The files under the storage directory, counted from the disk. PHP reads cached counters
    /// that can be stale.
    ///
    /// # Errors
    ///
    /// The disk could not be listed.
    pub async fn storage_stats(&self) -> Result<StorageStats, Error> {
        let storage = self.storage();
        let disk = self.disk()?;
        let mut stats = StorageStats {
            file_count: 0,
            total_size_bytes: 0,
            total_size_mb: 0.0,
            average_file_size_kb: 0.0,
            last_updated: String::new(),
            formats: BTreeMap::new(),
            storage_limit_mb: storage.max_storage_mb,
            usage_percentage: 0.0,
            disk: disk_name(storage),
            directory: storage.directory.clone(),
        };
        for entry in self.entries(&disk, &storage.directory).await? {
            stats.file_count += 1;
            stats.total_size_bytes += entry.size;
            let format = entry.path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            *stats.formats.entry(format).or_default() += 1;
        }
        stats.total_size_mb = round2(stats.total_size_bytes as f64 / MIB);
        if stats.file_count > 0 {
            stats.average_file_size_kb =
                round2(stats.total_size_bytes as f64 / MIB * 1024.0 / stats.file_count as f64);
        }
        stats.last_updated = laravel::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
        if storage.has_storage_limit() {
            stats.usage_percentage =
                round2(stats.total_size_bytes as f64 / (storage.max_storage_mb as f64 * MIB) * 100.0);
        }
        Ok(stats)
    }

    // -------------------------------------------------------------------------------------------
    // HDAvatar

    /// Stores the avatar and its version at every responsive size, and returns their URLs.
    /// PHP: `HDAvatar::createAndExport()`, which leaves the avatar at the last size.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn create_and_export(
        &self,
        name: &str,
        options: &ExportOptions,
    ) -> Result<AvatarExport, Error> {
        let hd = self.create(name)?;
        let file = self.store_optimized(hd.avatar(), options).await?;
        let url = self.stored_url(&file).await?;
        let mut responsive_urls = BTreeMap::new();
        for (size, dimensions) in hd.sizes.iter() {
            let sized = sized(hd.avatar().clone(), dimensions);
            let prefix = format!("{}_{size}_", sanitize_storage_name(name));
            let file = self.store_named(&sized, &prefix, options).await?;
            responsive_urls.insert(size.to_owned(), self.stored_url(&file).await?);
        }
        let avatar = hd.avatar();
        Ok(AvatarExport {
            name: name.to_owned(),
            format: options.format,
            url,
            responsive_urls,
            metadata: ExportMetadata {
                width: avatar.width(),
                height: avatar.height(),
                font_size: avatar.font_size(),
                background: avatar.background().as_str().to_owned(),
                foreground: avatar.foreground().as_str().to_owned(),
                hash: avatar.content_hash(),
            },
        })
    }

    /// Stores every avatar. PHP: `HDAvatar::batchCreateAndExport()`.
    ///
    /// # Errors
    ///
    /// The batch is longer than the configured limit, or rendering or writing failed.
    pub async fn batch_create_and_export(
        &self,
        names: &[&str],
        options: &ExportOptions,
    ) -> Result<Vec<AvatarExport>, Error> {
        self.check_batch(names.len())?;
        let mut exports = Vec::with_capacity(names.len());
        for name in names {
            exports.push(self.create_and_export(name, options).await?);
        }
        Ok(exports)
    }

    /// Stores the avatar as PNG, JPEG and WebP, each with a stored URL and a cached URL.
    /// PHP: `HDAvatar::exportAllFormats()`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn export_all_formats(&self, avatar: &Avatar) -> Result<Vec<FormatExport>, Error> {
        let mut exports = Vec::with_capacity(3);
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Webp] {
            let options = ExportOptions::new(format);
            let file = self.store_optimized(avatar, &options).await?;
            exports.push(FormatExport {
                format,
                url: self.stored_url(&file).await?,
                cached_url: self.cached_or_generate(avatar, &options).await?,
            });
        }
        Ok(exports)
    }

    /// Stores a sprite sheet of the avatar as `<directory>/<name>_sprite_<hash>_<date>.<ext>`.
    /// PHP: `HDAvatar::createSpriteSheet()`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn create_sprite_sheet(
        &self,
        avatar: &Avatar,
        sheet: &SpriteSheet,
        options: &ExportOptions,
    ) -> Result<StoredFile, Error> {
        let now = laravel::now();
        let filename = format!(
            "{}_sprite_{}_{}.{}",
            sanitize_storage_name(avatar.name()),
            avatar.content_hash(),
            now.strftime("%Y-%m-%d"),
            options.format.extension()
        );
        let path = format!("{}/{}", self.storage().directory, filename);
        let disk = self.disk()?;
        make_directory(&disk, &path).await?;
        let image = self.0.manager.sprite_sheet(avatar, sheet).await?;
        let encoded = image.encode(options.format, Some(options.effective_quality()))?;
        disk.put(&path, encoded.bytes().to_vec())
            .await
            .map_err(Error::storage)?;
        Ok(StoredFile {
            path,
            format: encoded.format(),
            width: encoded.width(),
            height: encoded.height(),
            size_bytes: encoded.bytes().len() as u64,
        })
    }

    /// Cleans up the storage directory and reports what changed. PHP: `HDAvatar::optimizeStorage()`.
    ///
    /// # Errors
    ///
    /// The disk could not be listed, read or written.
    pub async fn optimize_storage(&self) -> Result<OptimizationReport, Error> {
        let before = self.storage_stats().await?;
        let cleaned = self.perform_cleanup().await?;
        let after = self.storage_stats().await?;
        let space_saved_bytes = before.total_size_bytes.saturating_sub(after.total_size_bytes);
        Ok(OptimizationReport {
            files_removed: cleaned.old_files.len()
                + cleaned.large_files.len()
                + cleaned.duplicate_files.len(),
            space_saved_bytes,
            space_saved_mb: round2(space_saved_bytes as f64 / MIB),
            optimization_percentage: round2(if before.total_size_bytes == 0 {
                0.0
            } else {
                space_saved_bytes as f64 / before.total_size_bytes as f64 * 100.0
            }),
            before,
            after,
            cleaned,
        })
    }

    /// Everything an API client needs for the avatar at the responsive size `size` (`"medium"`
    /// when `None`): the stored URL, a placeholder and the URLs of the other sizes.
    /// PHP: `HDAvatar::apiResponse()`.
    ///
    /// ```
    /// use laravel::axum::extract::Path;
    /// use laravel::container::Inject;
    /// use laravel::http::Json;
    /// use laravel_rust_avatar::{ExportOptions, HdAvatarService, ImageFormat};
    ///
    /// async fn avatar(
    ///     Path(name): Path<String>,
    ///     avatars: Inject<HdAvatarService>,
    /// ) -> laravel::Result<Json<serde_json::Value>> {
    ///     let options = ExportOptions::new(ImageFormat::Png);
    ///     let response = avatars.api_response(&name, &options, None).await?;
    ///     Ok(Json(serde_json::to_value(response)?))
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Rendering or writing failed, the disk has no URL, or the cache store failed.
    pub async fn api_response(
        &self,
        name: &str,
        options: &ExportOptions,
        size: Option<&str>,
    ) -> Result<ApiResponse, Error> {
        let hd = self.create(name)?;
        let size = size.unwrap_or("medium");
        let avatar = hd
            .sizes
            .get(size)
            .map_or_else(|| hd.avatar().clone(), |size| sized(hd.avatar().clone(), size));
        let mut responsive_urls = BTreeMap::new();
        for (name, _) in hd.sizes.iter() {
            responsive_urls.insert(
                name.to_owned(),
                self.cached_url(&avatar, &hd.sizes, options.format, Some(name))
                    .await?,
            );
        }
        Ok(ApiResponse {
            success: true,
            data: AvatarData {
                avatar: AvatarSummary {
                    name: name.to_owned(),
                    initials: avatar.initials().to_owned(),
                    url: self.cached_or_generate(&avatar, options).await?,
                    placeholder: self.to_placeholder(&avatar).await?,
                    responsive_urls,
                },
                metadata: ResponseMetadata {
                    size: size.to_owned(),
                    format: options.format,
                    dimensions: Dimensions {
                        width: avatar.width(),
                        height: avatar.height(),
                    },
                    hash: avatar.content_hash(),
                    cache_key: format!(
                        "avatar_url_{}",
                        cache_key_digest(self.storage(), &avatar, options)
                    ),
                },
            },
            timestamp: laravel::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
        })
    }

    /// Checks the storage directory and the cache store by using them.
    ///
    /// `healthy` when every check passes, `degraded` when one fails and `unhealthy` when more
    /// do. PHP answers `healthy` with two hard-coded checks.
    pub async fn health_check(&self) -> HealthReport {
        let mut checks = BTreeMap::new();
        checks.insert("storage_accessible".to_owned(), self.storage_accessible().await);
        checks.insert("cache_functional".to_owned(), self.cache_functional().await);
        let stats = self.storage_stats().await;
        checks.insert(
            "within_storage_limits".to_owned(),
            stats
                .as_ref()
                .is_ok_and(|stats| stats.usage_percentage < QUOTA_WARNING * 100.0),
        );
        checks.insert("export_formats_supported".to_owned(), ImageFormat::ALL.len() >= 3);

        let mut warnings = Vec::new();
        if !checks["within_storage_limits"]
            && let Ok(stats) = &stats
        {
            warnings.push(format!(
                "storage usage is at {}% of the quota; cleanup recommended",
                stats.usage_percentage
            ));
        }
        if let Ok(stats) = &stats
            && stats.file_count > 10_000
        {
            warnings.push(format!(
                "{} files in the storage directory; cleanup recommended",
                stats.file_count
            ));
        }
        let failed = checks.values().filter(|check| !**check).count();
        let status = match failed {
            0 => HealthStatus::Healthy,
            1 | 2 => HealthStatus::Degraded,
            _ => HealthStatus::Unhealthy,
        };
        HealthReport {
            status,
            checks,
            warnings,
            statistics: stats.ok(),
        }
    }

    async fn storage_accessible(&self) -> bool {
        let Ok(disk) = self.disk() else {
            return false;
        };
        let path = format!("{}/.avatar-health-check", self.storage().directory);
        let stored = make_directory(&disk, &path).await.is_ok()
            && disk.put(&path, b"ok".to_vec()).await.is_ok()
            && disk.exists(&path).await.is_ok_and(|exists| exists);
        disk.delete(&path).await.is_ok() && stored
    }

    async fn cache_functional(&self) -> bool {
        let Ok(repository) = self.0.manager.repository() else {
            return false;
        };
        let key = "avatar_health_check";
        repository.put(key, "ok", URL_CACHE_TTL).await.is_ok()
            && repository
                .get::<String>(key)
                .await
                .is_ok_and(|value| value.as_deref() == Some("ok"))
            && repository.forget(key).await.is_ok()
    }
}

/// An HD avatar and its export history. PHP: `HDAvatarResponse`.
#[derive(Clone, Debug)]
#[must_use]
pub struct HdAvatar {
    service: HdAvatarService,
    avatar: Avatar,
    hd: HdConfig,
    sizes: ResponsiveSizes,
    exported: Vec<StoredFile>,
}

impl HdAvatar {
    /// The avatar, to change with its setters: `hd.with_avatar(hd.avatar().clone().set_background(..))`.
    #[must_use]
    pub fn avatar(&self) -> &Avatar {
        &self.avatar
    }

    /// The same HD avatar around another avatar.
    pub fn with_avatar(mut self, avatar: Avatar) -> Self {
        self.avatar = avatar;
        self
    }

    /// The HD settings of this avatar: quality overrides and the responsive sizes.
    #[must_use]
    pub fn config(&self) -> &HdConfig {
        &self.hd
    }

    /// Turns HD mode on or off. PHP: `setHDMode()`, which only changes the flag: the dimensions
    /// the constructor applied stay.
    pub fn set_hd_mode(mut self, enabled: bool) -> Self {
        self.hd.enabled = enabled;
        self
    }

    /// Sets the quality used for `format`. PHP: `setQuality()`.
    pub fn set_quality(mut self, format: ImageFormat, quality: u8) -> Self {
        self.hd.quality.set(format, quality);
        self
    }

    /// Adds or replaces a responsive size. PHP: `setResponsiveSize()`.
    pub fn set_responsive_size(mut self, name: impl Into<String>, size: ResponsiveSize) -> Self {
        self.sizes.insert(name, size);
        self
    }

    /// The responsive sizes of this avatar.
    #[must_use]
    pub fn responsive_sizes(&self) -> &ResponsiveSizes {
        &self.sizes
    }

    /// Exports the avatar with HD quality `format`. PHP: `export($format, $quality)`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn export(&mut self, format: ImageFormat) -> Result<StoredFile, Error> {
        let options = ExportOptions::new(format).quality(self.hd.quality.get(format));
        let file = self.service.export(&self.avatar, &options).await?;
        self.exported.push(file.clone());
        Ok(file)
    }

    /// Exports the avatar in every format. PHP: `exportMultiple()`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn export_multiple(&mut self, formats: &[ImageFormat]) -> Result<Vec<StoredFile>, Error> {
        let mut files = Vec::with_capacity(formats.len());
        for format in formats {
            files.push(self.export(*format).await?);
        }
        Ok(files)
    }

    /// Exports this avatar's responsive sizes.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed.
    pub async fn export_responsive(&self, format: ImageFormat) -> Result<Vec<StoredFile>, Error> {
        let options = ExportOptions::new(format).quality(self.hd.quality.get(format));
        self.service
            .export_responsive(&self.avatar, &self.sizes, &options)
            .await
    }

    /// The files `export` and `export_multiple` wrote. PHP: `getExportedFiles()`.
    #[must_use]
    pub fn exported_files(&self) -> &[StoredFile] {
        &self.exported
    }

    /// Forgets the export history. PHP: `clearExportedFiles()`.
    pub fn clear_exported_files(&mut self) {
        self.exported.clear();
    }

    /// The URL of this avatar at `size`, writing the file when needed. PHP: `getCachedUrl()`.
    ///
    /// # Errors
    ///
    /// Rendering or writing failed, or the disk has no URL.
    pub async fn cached_url(&self, format: ImageFormat, size: Option<&str>) -> Result<String, Error> {
        self.service
            .cached_url(&self.avatar, &self.sizes, format, size)
            .await
    }

    /// An image response for this avatar.
    ///
    /// # Errors
    ///
    /// Rendering failed.
    pub async fn to_response(&self, options: &ResponseOptions) -> Result<Response, Error> {
        self.service.to_response(&self.avatar, options).await
    }

    /// A blurred PNG data URI of this avatar.
    ///
    /// # Errors
    ///
    /// Rendering failed.
    pub async fn to_placeholder(&self) -> Result<String, Error> {
        self.service.to_placeholder(&self.avatar).await
    }

    /// What PHP's `getAvatarInfo()` returns, with the current initials.
    #[must_use]
    pub fn info(&self) -> AvatarInfo {
        let avatar = &self.avatar;
        AvatarInfo {
            name: avatar.name().to_owned(),
            initials: avatar.initials().to_owned(),
            dimensions: Dimensions {
                width: avatar.width(),
                height: avatar.height(),
            },
            styling: Styling {
                background: avatar.background().as_str().to_owned(),
                foreground: avatar.foreground().as_str().to_owned(),
                font_size: avatar.font_size(),
                shape: avatar.shape(),
                border: BorderInfo {
                    size: avatar.border().size,
                    color: avatar.border().color.to_string(),
                    radius: avatar.border().radius,
                },
            },
            configuration: InfoConfiguration {
                hd_enabled: self.hd.enabled,
                responsive_sizes: self
                    .sizes
                    .iter()
                    .map(|(name, size)| {
                        (
                            name.to_owned(),
                            ResponsiveSizeInfo {
                                width: size.width,
                                height: size.effective_height(),
                                font_size: size.effective_font_size(),
                            },
                        )
                    })
                    .collect(),
                export_path: self.hd.export_path.clone(),
            },
            performance: Performance {
                cache_enabled: avatar.config().cache.enabled,
                storage_disk: disk_name(self.service.storage()),
            },
            hash: avatar.content_hash(),
            estimated_file_sizes: avatar
                .export_stats()
                .estimated_bytes
                .into_iter()
                .map(|(format, bytes)| (format.extension().to_owned(), bytes))
                .collect(),
        }
    }
}

/// The avatar at a responsive size.
fn sized(mut avatar: Avatar, size: ResponsiveSize) -> Avatar {
    avatar = avatar.set_dimension(size.width, size.effective_height());
    avatar.set_font_size(size.effective_font_size())
}

/// Creates the directory of `path` when it has one.
async fn make_directory(disk: &Disk, path: &str) -> Result<(), Error> {
    if let Some((directory, _)) = path.split_once('/') {
        disk.make_directory(directory).await.map_err(Error::storage)?;
    }
    Ok(())
}

/// Deletes the files modified before `cutoff` and adds them to `report`.
async fn remove_older_than(
    disk: &Disk,
    report: &mut CleanupReport,
    entries: &[Entry],
    cutoff: SystemTime,
) -> Result<(), Error> {
    for entry in entries {
        if entry.modified.is_some_and(|modified| modified < cutoff) {
            disk.delete(&entry.path).await.map_err(Error::storage)?;
            report.freed_bytes += entry.size;
            report.old_files.push(entry.path.clone());
        }
    }
    Ok(())
}

fn system_now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(u64::try_from(laravel::now().timestamp().as_second()).unwrap_or(0))
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn disk_name(storage: &StorageConfig) -> String {
    storage.disk.clone().unwrap_or_else(|| "default".to_owned())
}

/// PHP's `generateCacheKey()`: the inputs of the stored file and where it is stored.
fn cache_key_digest(storage: &StorageConfig, avatar: &Avatar, options: &ExportOptions) -> String {
    let payload = format!(
        "v1|n={}|f={}|w={}|h={}|q={:?}|bg={}|fg={}|s={}|font={}|fs={}|bs={}|bc={}|disk={}|dir={}",
        avatar.name(),
        options.format.extension(),
        avatar.width(),
        avatar.height(),
        options.quality,
        avatar.background().as_str(),
        avatar.foreground().as_str(),
        avatar.shape().as_str(),
        avatar.font().map_or("", laravel_rust_avatar_core::Font::digest),
        avatar.font_size().to_bits(),
        avatar.border().size,
        avatar.resolved_border_color().as_str(),
        disk_name(storage),
        storage.directory,
    );
    hex(&Sha256::digest(payload.as_bytes()))
}

struct Entry {
    path: String,
    size: u64,
    modified: Option<SystemTime>,
}

/// What the URL cache holds for a stored avatar.
#[derive(Deserialize, Serialize)]
struct CachedUrl {
    url: String,
    path: String,
}

/// What a cleanup removed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CleanupReport {
    /// The files older than the maximum age.
    pub old_files: Vec<String>,
    /// The files removed to get under the storage quota.
    pub large_files: Vec<String>,
    /// The files whose content an older file already has.
    pub duplicate_files: Vec<String>,
    /// The bytes the removed files held.
    pub freed_bytes: u64,
}

/// The files under the storage directory.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct StorageStats {
    /// The number of files.
    pub file_count: usize,
    /// Their total size in bytes.
    pub total_size_bytes: u64,
    /// Their total size in MiB, rounded to two decimals.
    pub total_size_mb: f64,
    /// Their average size in KiB, rounded to two decimals (`0.0` without files).
    pub average_file_size_kb: f64,
    /// When the files were counted, as `YYYY-MM-DDTHH:MM:SSZ`.
    pub last_updated: String,
    /// How many files there are per file extension.
    pub formats: BTreeMap<String, usize>,
    /// The storage quota in MiB; `0` or less is unlimited.
    pub storage_limit_mb: i64,
    /// The used share of the quota in percent, or `0.0` when it is unlimited.
    pub usage_percentage: f64,
    /// The name of the disk (`default` for the application's default disk).
    pub disk: String,
    /// The storage directory.
    pub directory: String,
}

/// What one cleanup changed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct OptimizationReport {
    /// The number of files removed.
    pub files_removed: usize,
    /// The bytes removed.
    pub space_saved_bytes: u64,
    /// The bytes removed, in MiB.
    pub space_saved_mb: f64,
    /// The removed share of the space that was used, in percent.
    pub optimization_percentage: f64,
    /// The directory before the cleanup.
    pub before: StorageStats,
    /// The directory after the cleanup.
    pub after: StorageStats,
    /// Which files were removed, and why.
    pub cleaned: CleanupReport,
}

/// A stored avatar with its responsive sizes. PHP: what `createAndExport()` returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AvatarExport {
    /// The name the avatar was made from.
    pub name: String,
    /// The image format.
    pub format: ImageFormat,
    /// The URL of the stored avatar.
    pub url: String,
    /// The URL of every responsive size.
    pub responsive_urls: BTreeMap<String, String>,
    /// The dimensions and colors the avatar was rendered with.
    pub metadata: ExportMetadata,
}

/// The dimensions and colors an avatar was rendered with.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ExportMetadata {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The font size.
    pub font_size: f64,
    /// The background color.
    pub background: String,
    /// The foreground color.
    pub foreground: String,
    /// The content hash of the avatar.
    pub hash: String,
}

/// One format of `export_all_formats`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FormatExport {
    /// The image format.
    pub format: ImageFormat,
    /// The URL of the stored file.
    pub url: String,
    /// The URL `cached_or_generate` answers.
    pub cached_url: String,
}

/// What `api_response` returns, ready to serialize.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ApiResponse {
    /// Always `true`: an error is the `Err` of the call.
    pub success: bool,
    /// The avatar and its metadata.
    pub data: AvatarData,
    /// When the response was built, as `YYYY-MM-DDTHH:MM:SSZ`.
    pub timestamp: String,
}

/// The `data` of an [`ApiResponse`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AvatarData {
    /// The avatar.
    pub avatar: AvatarSummary,
    /// How it was rendered.
    pub metadata: ResponseMetadata,
}

/// The avatar in an [`ApiResponse`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AvatarSummary {
    /// The name the avatar was made from.
    pub name: String,
    /// The initials.
    pub initials: String,
    /// The URL of the stored avatar.
    pub url: String,
    /// A blurred 64×64 PNG data URI to show first.
    pub placeholder: String,
    /// The URL of every responsive size.
    pub responsive_urls: BTreeMap<String, String>,
}

/// How the avatar of an [`ApiResponse`] was rendered.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ResponseMetadata {
    /// The responsive size, or `"medium"`.
    pub size: String,
    /// The image format.
    pub format: ImageFormat,
    /// The dimensions in pixels.
    pub dimensions: Dimensions,
    /// The content hash of the avatar.
    pub hash: String,
    /// The cache key of the stored file's URL.
    pub cache_key: String,
}

/// What `info()` returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AvatarInfo {
    /// The name the avatar was made from.
    pub name: String,
    /// The initials.
    pub initials: String,
    /// The dimensions in pixels.
    pub dimensions: Dimensions,
    /// The colors, font size, shape and border.
    pub styling: Styling,
    /// HD mode, the responsive sizes and the export path.
    pub configuration: InfoConfiguration,
    /// Whether base64 images are cached, and the disk files are stored on.
    pub performance: Performance,
    /// The content hash of the avatar.
    pub hash: String,
    /// PHP's estimate of the file size per format, keyed by file extension: pixels times 3.5,
    /// 0.5 and 0.4.
    pub estimated_file_sizes: BTreeMap<String, u64>,
}

/// The colors, font size, shape and border of an avatar.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Styling {
    /// The background color.
    pub background: String,
    /// The foreground color.
    pub foreground: String,
    /// The font size.
    pub font_size: f64,
    /// The shape.
    pub shape: laravel_rust_avatar_core::Shape,
    /// The border.
    pub border: BorderInfo,
}

/// The border of an avatar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct BorderInfo {
    /// The border width in pixels.
    pub size: u32,
    /// `foreground`, `background` or a color.
    pub color: String,
    /// The SVG corner radius.
    pub radius: u32,
}

/// HD mode, the responsive sizes and the export path.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct InfoConfiguration {
    /// Whether HD mode is on.
    pub hd_enabled: bool,
    /// The responsive sizes, by name, with the height and font size an avatar gets.
    pub responsive_sizes: BTreeMap<String, ResponsiveSizeInfo>,
    /// The directory exports go to.
    pub export_path: String,
}

/// A responsive size as it is applied: the configured or computed height and font size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ResponsiveSizeInfo {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The font size.
    pub font_size: f64,
}

/// PHP's `performance` block: what the avatar's environment caches and stores.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Performance {
    /// Whether base64 images are cached.
    pub cache_enabled: bool,
    /// The name of the storage disk (`default` for the application's default disk).
    pub storage_disk: String,
}

/// The result of the health check.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct HealthReport {
    /// `healthy`, `degraded` or `unhealthy`.
    pub status: HealthStatus,
    /// Each check and whether it passed.
    pub checks: BTreeMap<String, bool>,
    /// What to look at, even when every check passed.
    pub warnings: Vec<String>,
    /// The storage directory's statistics, or `None` when it could not be read.
    pub statistics: Option<StorageStats>,
}

/// How healthy the HD storage is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HealthStatus {
    /// Every check passed.
    Healthy,
    /// One or two checks failed.
    Degraded,
    /// More than two checks failed.
    Unhealthy,
}
