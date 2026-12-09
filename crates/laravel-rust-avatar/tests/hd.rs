//! HD avatars on a storage disk: export, responsive sizes, cached URLs, storage management and
//! the health check. The disk is a public temporary directory, so the tests read the files.

#![cfg(all(feature = "hd", feature = "bundled-fonts"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid setup"
)]

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use laravel::config::filesystems::LocalDisk;
use laravel::container::Inject;
use laravel::testing::prelude::*;
use laravel_rust_avatar::{
    AvatarSettings, Color, Error, ExportOptions, HdAvatarService, HealthStatus, ImageFormat, Limit,
    ResponseOptions, ResponsiveSize, SpriteSheet, Variation, sanitize_storage_name,
};
use tempfile::TempDir;

const DAY: Duration = Duration::from_secs(86_400);

/// An application with a public `avatars` disk and a private `private` disk, both in a temporary
/// directory, and the HD settings changed by `configure`.
struct Disks {
    root: TempDir,
    app: Application,
}

fn app(configure: impl FnOnce(&mut AvatarSettings) + 'static) -> Disks {
    let root = TempDir::new().unwrap();
    let public = root.path().join("public");
    let private = root.path().join("private");
    let app = support::app_builder()
        .with_config(move |config, _| {
            config
                .filesystems
                .add_disk("avatars", LocalDisk::new(public).public().mount("/files"));
            config.filesystems.add_disk("private", LocalDisk::new(private));
            let settings = config.section_mut::<AvatarSettings>();
            settings.hd.storage.disk = Some("avatars".into());
            configure(settings);
        })
        .create();
    Disks { root, app }
}

impl Disks {
    async fn service(&self) -> Inject<HdAvatarService> {
        self.app.resolve::<HdAvatarService>().await
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().join("public").join(path)
    }
}

/// Writes a file that is `age` old, as the PHP fixtures do with `touch()`.
fn write(path: &Path, contents: &[u8], age: Duration) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
}

/// `len` bytes that differ from `fill` with any other `seed`.
fn fill(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(seed) ^ (i >> 8) as u8 ^ seed)
        .collect()
}

/// The files directly under `directory`, as the disk names them; none before it exists.
fn list(disks: &Disks, directory: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(disks.path(directory)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| format!("{directory}/{name}"))
        .collect()
}

/// The last path segment of `url`.
fn file_name(url: &str) -> String {
    url.rsplit('/').next().unwrap_or("").to_owned()
}

fn is_hash(hash: &str) -> bool {
    hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The keys of `value`'s JSON object, sorted: its wire contract.
fn keys(value: &impl serde::Serialize) -> Vec<String> {
    let mut keys: Vec<String> = serde_json::to_value(value)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    keys.sort_unstable();
    keys
}

/// The pixel size of an encoded image.
fn dimensions(bytes: &[u8]) -> (u32, u32) {
    let image = image::load_from_memory(bytes).expect("a decodable image");
    (
        image::GenericImageView::width(&image),
        image::GenericImageView::height(&image),
    )
}

/// The path of `avatar` stored as a JPEG at `quality`.
async fn stored_jpeg(
    service: &HdAvatarService,
    avatar: &laravel_rust_avatar_core::Avatar,
    quality: u8,
) -> String {
    service
        .store_optimized(avatar, &ExportOptions::new(ImageFormat::Jpeg).quality(quality))
        .await
        .unwrap()
        .path
}

/// The stored file's name on the disk, once `url` pointed at it.
fn stored(disks: &Disks, url: &str) -> PathBuf {
    disks.path(&format!("avatars/{}", file_name(url)))
}

#[tokio::test]
async fn hd_avatars_start_at_512_and_the_setters_only_change_their_own_setting() {
    // PHP: `hd-response-defaults-and-setters`.
    let disks = app(|settings| settings.hd.export_path = "test-avatars".into());
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            assert_eq!(service.export_path(), "test-avatars");
            let mut hd = service.create("John Doe").unwrap();
            let avatar = hd.avatar();
            assert_eq!(
                (avatar.width(), avatar.height(), avatar.font_size()),
                (512, 512, 192.0)
            );
            assert!(hd.config().enabled);

            hd = hd.set_hd_mode(false).set_quality(ImageFormat::Png, 80);
            hd = hd.set_responsive_size("custom", ResponsiveSize::new(384).height(384).font_size(144.0));
            assert_eq!(hd.avatar().width(), 512);
            assert!(!hd.config().enabled);
            assert_eq!(hd.config().quality.get(ImageFormat::Png), 80);
            assert_eq!(
                hd.responsive_sizes().get("custom"),
                Some(ResponsiveSize::new(384).height(384).font_size(144.0))
            );
            assert!(hd.exported_files().is_empty());
        })
        .await;
}

#[tokio::test]
async fn export_writes_a_hash_and_timestamp_file_and_remembers_it() {
    // PHP: `hd-response-content-hash-and-filename`.
    let disks = app(|_| {});
    disks
        .app
        .travel_to(laravel::time::Timestamp::from_second(1_700_000_000).unwrap());
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let mut hd = service.create("John Doe").unwrap();
            let hash = hd.avatar().content_hash();
            let other = service.create("John Doe").unwrap().avatar().content_hash();
            assert_eq!(hash, other);
            let red = service
                .create("John Doe")
                .unwrap()
                .avatar()
                .clone()
                .set_background(Color::parse("#ff0000").unwrap());
            assert_ne!(hash, red.content_hash());

            let png = hd.export(ImageFormat::Png).await.unwrap();
            let (name, extension) = png.path.rsplit_once('.').unwrap();
            let (hash, timestamp) = name.rsplit_once('_').unwrap();
            assert_eq!((timestamp, extension), ("1700000000", "png"));
            assert!(hash.starts_with("avatars/") && is_hash(&hash[8..]), "{png:?}");
            assert_eq!((png.format, png.width, png.height), (ImageFormat::Png, 512, 512));
            let bytes = std::fs::read(disks.path(&png.path)).unwrap();
            assert_eq!(bytes.len() as u64, png.size_bytes);
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

            let jpg = hd.export(ImageFormat::Jpeg).await.unwrap();
            assert!(jpg.path.ends_with(".jpg"));
            assert_eq!(hd.exported_files(), &[png, jpg]);
            hd.clear_exported_files();
            assert!(hd.exported_files().is_empty());
        })
        .await;
}

#[tokio::test]
async fn cached_urls_are_written_once_per_image_and_size() {
    // PHP: `hd-response-cached-url-reuses-file`.
    let disks = app(|_| {});
    disks.app.freeze_second();
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let hd = service.create("Jane Doe").unwrap();
            let avatar = hd
                .avatar()
                .clone()
                .set_background(Color::parse("#112233").unwrap())
                .set_foreground(Color::parse("#ffffff").unwrap());
            let sizes = hd.responsive_sizes().clone();
            let options = ExportOptions::new(ImageFormat::Png);

            let call = || service.cached_url(&avatar, &sizes, &options, Some("small"));
            let first = call().await.unwrap();
            assert_eq!(call().await.unwrap(), first);

            // `<hash>_small.png` under the export path, without a timestamp.
            let name = file_name(&first);
            let (hash, size) = name.rsplit_once('.').unwrap().0.rsplit_once('_').unwrap();
            assert_eq!(size, "small");
            assert!(is_hash(hash), "{first}");
            assert!(first.ends_with(&format!("/files/avatars/{name}")), "{first}");
            // The file is the avatar at the size its name says.
            let bytes = std::fs::read(stored(&disks, &first)).unwrap();
            assert_eq!(dimensions(&bytes), (128, 128));
            std::fs::write(stored(&disks, &first), b"marker").unwrap();
            assert_eq!(call().await.unwrap(), first);
            assert_eq!(
                std::fs::read(stored(&disks, &first)).unwrap(),
                b"marker",
                "the file was written again"
            );

            // `medium` is the default size.
            let medium = service.cached_url(&avatar, &sizes, &options, None).await.unwrap();
            assert!(file_name(&medium).ends_with("_medium.png"));
            let bytes = std::fs::read(stored(&disks, &medium)).unwrap();
            assert_eq!(dimensions(&bytes), (256, 256));

            let files = service
                .export_responsive(&avatar, &sizes, &options)
                .await
                .unwrap();
            assert_eq!(files.len(), 6);
            let now = laravel::now().timestamp().as_second();
            for (file, (size, _)) in files.iter().zip(sizes.iter()) {
                assert!(
                    file.path.starts_with("avatars/")
                        && is_hash(&file.path[8..24])
                        && file.path.ends_with(&format!("_{size}_{now}.png")),
                    "{}",
                    file.path
                );
            }
        })
        .await;
}

#[tokio::test]
async fn create_and_export_stores_the_avatar_and_every_responsive_size() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let exported = service
                .create_and_export("Jane Doe", &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            let today = laravel::now().strftime("%Y-%m-%d").to_string();
            assert_eq!(exported.name, "Jane Doe");
            assert_eq!(exported.format, ImageFormat::Png);
            let file = file_name(&exported.url);
            let (hash, date) = file
                .strip_prefix("Jane_Doe_")
                .and_then(|rest| rest.strip_suffix(".png"))
                .and_then(|rest| rest.rsplit_once('_'))
                .unwrap();
            assert!(is_hash(hash) && date == today, "{}", exported.url);
            assert!(disks.path(&format!("avatars/{file}")).exists());
            assert_eq!(exported.metadata.width, 512);
            assert_eq!(exported.metadata.font_size, 192.0);

            let names: Vec<&str> = exported.responsive_urls.keys().map(String::as_str).collect();
            assert_eq!(names, ["large", "medium", "small", "thumbnail", "xl", "xxl"]);
            for (size, url) in &exported.responsive_urls {
                let file = file_name(url);
                assert!(
                    file.starts_with(&format!("Jane_Doe_{size}_"))
                        && is_hash(&file[size.len() + 10..size.len() + 26])
                        && file.ends_with(&format!("_{today}.png")),
                    "{size}: {url}"
                );
            }
            assert_eq!(list(&disks, "avatars").len(), 7);

            let stats = service.storage_stats().await.unwrap();
            assert_eq!((stats.total_files, stats.formats.get("png")), (7, Some(&7)));
            assert_eq!(stats.disk, "avatars");
            assert!(stats.total_size_mb > 0.0);
            assert_eq!(stats.storage_limit_mb, 500);
            assert!(stats.usage_percentage > 0.0);
        })
        .await;
}

#[tokio::test]
async fn batches_over_the_limit_are_refused_before_anything_is_written() {
    let disks = app(|settings| settings.avatar.limits.max_batch_size = 2);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let sizes = service.create("Alice").unwrap().responsive_sizes().clone();
            let options = ExportOptions::new(ImageFormat::Png);
            let error = service
                .batch_export(&["Alice", "Bob", "Carol"], &sizes, &options, None)
                .await
                .unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::LimitExceeded {
                        limit: Limit::BatchSize,
                        actual: 3,
                        max: 2
                    }
                ),
                "{error}"
            );
            let error = service
                .batch_create_and_export(&["Alice", "Bob", "Carol"], &options)
                .await
                .unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::LimitExceeded {
                        limit: Limit::BatchSize,
                        ..
                    }
                ),
                "{error}"
            );
            let error = service
                .batch_store_optimized(&["Alice", "Bob", "Carol"], &options)
                .await
                .unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::LimitExceeded {
                        limit: Limit::BatchSize,
                        ..
                    }
                ),
                "{error}"
            );
            // The avatar and its six sizes are seven images: too many before the first is written.
            for error in [
                service.create_and_export("Alice", &options).await.unwrap_err(),
                service.api_response("Alice", &options, None).await.unwrap_err(),
            ] {
                assert!(
                    matches!(
                        error,
                        Error::LimitExceeded {
                            limit: Limit::BatchSize,
                            ..
                        }
                    ),
                    "{error}"
                );
            }
            assert!(!disks.path("avatars").exists());

            let files = service
                .batch_export(&["Alice", "Bob"], &sizes, &options, Some("small"))
                .await
                .unwrap();
            assert_eq!(files.len(), 2);
            for file in files {
                assert_eq!((file.width, file.height), (128, 128));
                assert!(disks.path(&file.path).exists());
            }
            let stored = service
                .batch_store_optimized(&["Alice", "Bob"], &options)
                .await
                .unwrap();
            assert_eq!(stored.len(), 2);
            // One file per name, in the order of the names.
            let names: Vec<String> = stored
                .iter()
                .map(|file| {
                    file.path
                        .rsplit('/')
                        .next()
                        .unwrap()
                        .split('_')
                        .next()
                        .unwrap()
                        .to_owned()
                })
                .collect();
            assert_eq!(names, ["Alice", "Bob"]);
            assert_eq!(list(&disks, "avatars").len(), 4);
        })
        .await;
}

#[tokio::test]
async fn a_batch_of_stored_files_goes_to_the_storage_directory() {
    // PHP's bulkExport() writes into a directory of the caller's choice. The port's replacement
    // stores under the storage directory, as storeOptimized() does, not under the export path.
    let disks = app(|settings| settings.hd.storage.directory = "stored".into());
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let files = service
                .batch_store_optimized(&["Alice", "Bob"], &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            for file in &files {
                assert!(
                    file.path.starts_with("stored/Alice_") || file.path.starts_with("stored/Bob_"),
                    "{}",
                    file.path
                );
                assert!(disks.path(&file.path).exists());
            }
            assert_eq!(list(&disks, "stored").len(), 2);
            assert!(!disks.path("avatars").exists(), "the export path stays empty");
        })
        .await;
}

async fn cached(avatars: Inject<HdAvatarService>) -> laravel::Result<String> {
    let hd = avatars.create("Jane Doe")?;
    Ok(hd.cached_url(ImageFormat::Png, Some("small")).await?)
}

#[tokio::test]
async fn a_cached_url_follows_the_host_of_the_request() {
    // The cache holds the file's path, not a URL: the URL is built from the disk on every
    // call, so a second host never gets the first host's address.
    let root = TempDir::new().unwrap();
    let public = root.path().join("public");
    let app = support::app_builder()
        .with_config(move |config, _| {
            config
                .filesystems
                .add_disk("avatars", LocalDisk::new(public).public().mount("/files"));
            config.section_mut::<AvatarSettings>().hd.storage.disk = Some("avatars".into());
        })
        .with_routing(|routes, _| {
            routes.routes(|route| {
                route.get("/cached", cached);
            });
        })
        .create();
    let one = app.get("/cached").header("host", "one.example").await;
    let two = app.get("/cached").header("host", "two.example").await;
    let (one, two) = (one.text(), two.text());
    assert!(one.contains("one.example/files/avatars/"), "{one}");
    assert!(two.contains("two.example/files/avatars/"), "{two}");
    assert_eq!(file_name(&one), file_name(&two), "one file serves both hosts");
}

#[tokio::test]
async fn cleanup_removes_the_files_older_than_the_age_under_the_export_path() {
    // PHP: `hd-response-cleanup-and-stats`.
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            write(&disks.path("avatars/old.png"), &[b'a'; 2048], 40 * DAY);
            write(&disks.path("avatars/new.png"), &[b'b'; 1024], 2 * DAY);
            write(&disks.path("elsewhere/old.png"), &[b'a'; 2048], 40 * DAY);

            let before = service.export_stats().await.unwrap();
            assert_eq!(before.file_count, 2);
            assert_eq!(before.total_size_bytes, 3072);
            assert_eq!(before.total_size_mb, 0.0);
            assert_eq!(before.average_file_size_kb, 1.5);

            let report = service.cleanup(30 * DAY).await.unwrap();
            assert_eq!(report.old_files, ["avatars/old.png"]);
            assert_eq!(report.freed_bytes, 2048);
            let after = service.export_stats().await.unwrap();
            assert_eq!(after.file_count, 1);
            assert_eq!(after.total_size_bytes, 1024);
            assert_eq!(after.average_file_size_kb, 1.0);
            assert!(
                disks.path("elsewhere/old.png").exists(),
                "only the export path is listed"
            );
        })
        .await;
}

#[tokio::test]
async fn perform_cleanup_removes_old_over_quota_and_duplicate_files() {
    // PHP: `storage-cleanup-old-large-duplicates`.
    let disks = app(|settings| settings.hd.storage.max_storage_mb = 1);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            write(&disks.path("avatars/old.png"), &fill(1, 10_000), 31 * DAY);
            write(&disks.path("avatars/dup_older.png"), &[b'd'; 300_000], 3 * DAY);
            write(&disks.path("avatars/dup_newer.png"), &[b'd'; 300_000], 2 * DAY);
            write(&disks.path("avatars/huge.png"), &fill(2, 500_000), 2 * DAY);
            write(&disks.path("avatars/medium.png"), &fill(3, 200_000), DAY);

            let report = service.perform_cleanup().await.unwrap();
            assert_eq!(report.old_files, ["avatars/old.png"]);
            assert_eq!(report.large_files, ["avatars/huge.png"]);
            assert_eq!(report.duplicate_files, ["avatars/dup_newer.png"]);
            assert_eq!(report.freed_bytes, 10_000 + 500_000 + 300_000);
            assert_eq!(
                list(&disks, "avatars"),
                ["avatars/dup_older.png", "avatars/medium.png"]
            );

            let stats = service.storage_stats().await.unwrap();
            assert_eq!(stats.usage_percentage, 47.68);
            assert_eq!(service.storage_stats().await.unwrap().total_files, 2);

            // Nothing left to clean: the older duplicate stays.
            let again = service.perform_cleanup().await.unwrap();
            assert!(again.old_files.is_empty());
            assert!(again.large_files.is_empty());
            assert!(again.duplicate_files.is_empty());
            assert_eq!(
                list(&disks, "avatars"),
                ["avatars/dup_older.png", "avatars/medium.png"]
            );
        })
        .await;
}

#[tokio::test]
async fn optimize_storage_reports_phps_numbers_and_shape() {
    // PHP: `HDAvatar::optimizeStorage()` returns the statistics from before and after, what the
    // cleanup removed, and a summary computed from the sizes in MiB.
    let disks = app(|settings| settings.hd.storage.max_storage_mb = 1);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            write(&disks.path("avatars/old.png"), &fill(1, 10_000), 31 * DAY);
            write(&disks.path("avatars/medium.png"), &fill(3, 200_000), DAY);

            let report = service.optimize_storage().await.unwrap();
            assert_eq!(
                list(&disks, "avatars"),
                ["avatars/medium.png"],
                "the old file is gone"
            );
            let json = serde_json::to_string(&report).unwrap();
            assert!(
                json.ends_with(
                    r#""optimization_summary":{"files_removed":1,"space_saved_bytes":10000,"space_saved_mb":0.01,"optimization_percentage":5.0}}"#
                ),
                "{json}"
            );
            // PHP's key order: before, after, cleaned, optimization_summary.
            let position = |key: &str| json.find(key).expect("key");
            assert!(
                position(r#""before""#) < position(r#""after""#)
                    && position(r#""after""#) < position(r#""cleaned""#)
                    && position(r#""cleaned""#) < position(r#""optimization_summary""#),
                "{json}"
            );
            assert_eq!(report.before.total_files, 2);
            assert_eq!(report.after.total_files, 1);
            assert_eq!(report.cleaned.old_files, ["avatars/old.png"]);
        })
        .await;
}

#[tokio::test]
async fn a_zero_quota_is_unlimited() {
    // PHP: `storage-unlimited-quota-issue-214`.
    let disks = app(|settings| settings.hd.storage.max_storage_mb = 0);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            write(&disks.path("avatars/a.bin"), &fill(1, 2_000_000), DAY);
            write(&disks.path("avatars/b.bin"), &fill(2, 2_000_000), DAY);
            let stats = service.storage_stats().await.unwrap();
            assert_eq!(
                (stats.storage_limit_mb, stats.usage_percentage, stats.total_files),
                (0, 0.0, 2)
            );

            let report = service.perform_cleanup().await.unwrap();
            assert!(report.large_files.is_empty());
            assert_eq!(list(&disks, "avatars").len(), 2);
        })
        .await;
}

#[tokio::test]
async fn a_quota_too_large_to_count_in_bytes_is_unlimited() {
    let disks = app(|settings| settings.hd.storage.max_storage_mb = i64::MAX);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            write(&disks.path("avatars/a.bin"), &fill(1, 2_000_000), DAY);
            write(&disks.path("avatars/b.bin"), &fill(2, 2_000_000), DAY);
            let report = service.perform_cleanup().await.unwrap();
            assert!(report.large_files.is_empty());
            assert_eq!(list(&disks, "avatars").len(), 2);
        })
        .await;
}

#[tokio::test]
async fn public_constructors_keep_cleanup_inside_the_directories() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let manager = disks.service().await.manager().clone();
            write(&disks.path("elsewhere/keep.txt"), b"keep", DAY);
            let mut config = laravel_rust_avatar::HdConfig::laravel_defaults();
            config.storage.disk = Some("avatars".into());

            // An empty directory is the disk's root: nothing lists it.
            config.storage.directory = String::new();
            let empty = HdAvatarService::new(manager.clone(), config.clone());
            let options = ExportOptions::new(ImageFormat::Png);
            let avatar = empty.create("Jane Doe").unwrap();
            let results = [
                empty.perform_cleanup().await.map(|_| ()),
                empty.store_optimized(avatar.avatar(), &options).await.map(|_| ()),
                empty
                    .cached_or_generate(avatar.avatar(), &options)
                    .await
                    .map(|_| ()),
                empty.storage_stats().await.map(|_| ()),
            ];
            for result in results {
                let message = result.unwrap_err().to_string();
                assert!(
                    message.contains("the avatar storage directory `` must be a relative path"),
                    "{message}"
                );
            }

            // `..` would lead out of the package's files.
            config.storage.directory = "../elsewhere".into();
            let mut outside = HdAvatarService::new(manager.clone(), config.clone());
            let error = outside.perform_cleanup().await.unwrap_err();
            assert!(matches!(error, Error::Config(_)), "{error}");
            outside = outside.with_storage({
                let mut storage = config.storage.clone();
                storage.directory = "/avatars".into();
                storage
            });
            let error = outside.storage_stats().await.unwrap_err();
            assert!(matches!(error, Error::Config(_)), "{error}");

            // The export path has the same rule.
            config.storage.directory = "avatars".into();
            config.export_path = String::new();
            let empty = HdAvatarService::new(manager, config);
            let error = empty.cleanup(Duration::ZERO).await.unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("the avatar export path `` must be a relative path"),
                "{message}"
            );
            let error = empty
                .cached_url(
                    avatar.avatar(),
                    avatar.responsive_sizes(),
                    &options,
                    Some("small"),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, Error::Config(_)), "{error}");

            assert_eq!(std::fs::read(disks.path("elsewhere/keep.txt")).unwrap(), b"keep");
            assert!(list(&disks, "avatars").is_empty());
        })
        .await;
}

#[tokio::test]
async fn export_stats_count_the_export_path_and_storage_stats_the_storage_directory() {
    let disks = app(|settings| settings.hd.storage.directory = "stored".into());
    write(&disks.path("avatars/a.png"), &[0; 2048], DAY);
    write(&disks.path("avatars/b.png"), &[0; 1024], DAY);
    write(&disks.path("stored/c.jpg"), &[0; 4096], DAY);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let export = service.export_stats().await.unwrap();
            assert_eq!(
                (
                    export.file_count,
                    export.total_size_bytes,
                    export.average_file_size_kb
                ),
                (2, 3072, 1.5)
            );
            let stored = service.storage_stats().await.unwrap();
            assert_eq!(
                (
                    stored.total_files,
                    stored.total_size_bytes,
                    stored.directory.as_str()
                ),
                (1, 4096, "stored")
            );
            assert_eq!(stored.formats, BTreeMap::from([("jpg".to_owned(), 1)]));
            // PHP's `getStorageStatistics()` keys, nothing more.
            assert_eq!(
                keys(&stored),
                [
                    "directory",
                    "disk",
                    "formats",
                    "last_updated",
                    "storage_limit_mb",
                    "total_files",
                    "total_size_bytes",
                    "total_size_mb",
                    "usage_percentage"
                ]
            );
            assert_eq!(
                keys(&export),
                [
                    "average_file_size_kb",
                    "file_count",
                    "total_size_bytes",
                    "total_size_mb"
                ]
            );
        })
        .await;
}

#[tokio::test]
async fn export_stats_and_cleanup_read_the_export_path_on_the_storage_disk() {
    // PHP reads the export path on the application's default disk. The port keeps everything HD
    // on one disk, the configured storage disk: what another disk holds under the same path is
    // neither counted nor removed.
    let disks = app(|settings| settings.hd.storage.disk = Some("private".into()));
    write(&disks.path("avatars/public.png"), &[0; 2048], 40 * DAY);
    let private = disks.root.path().join("private");
    write(&private.join("avatars/private.png"), &[0; 1024], 40 * DAY);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let stats = service.export_stats().await.unwrap();
            assert_eq!((stats.file_count, stats.total_size_bytes), (1, 1024));
            let report = service.cleanup(30 * DAY).await.unwrap();
            assert_eq!(report.old_files, ["avatars/private.png"]);
            assert!(
                disks.path("avatars/public.png").exists(),
                "another disk is never touched"
            );
            assert!(!private.join("avatars/private.png").exists());
        })
        .await;
}

#[tokio::test]
async fn stored_files_and_cache_keys_follow_every_input() {
    let disks = app(|settings| settings.avatar.cache.key_prefix = "app_".into());
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let options = ExportOptions::new(ImageFormat::Png);
            let hd = service.create("Jane Doe").unwrap();
            let two = hd.avatar().clone();
            let one = two.clone().set_chars(1);
            assert_eq!((two.initials(), one.initials()), ("JD", "J"));

            // Another count of initials is another image, with its own cache entry and file.
            let url_two = service.cached_or_generate(&two, &options).await.unwrap();
            let url_one = service.cached_or_generate(&one, &options).await.unwrap();
            assert_ne!(url_two, url_one);
            assert_eq!(service.cached_or_generate(&two, &options).await.unwrap(), url_two);
            assert_eq!(service.cached_or_generate(&one, &options).await.unwrap(), url_one);
            assert_eq!(list(&disks, "avatars").len(), 2);

            // Two encodings of one avatar get two files.
            let soft = service
                .store_optimized(&two, &ExportOptions::new(ImageFormat::Jpeg).quality(30))
                .await
                .unwrap();
            let sharp = service
                .store_optimized(&two, &ExportOptions::new(ImageFormat::Jpeg).quality(95))
                .await
                .unwrap();
            assert_ne!(soft.path, sharp.path);
            assert_ne!(
                std::fs::read(disks.path(&soft.path)).unwrap(),
                std::fs::read(disks.path(&sharp.path)).unwrap()
            );

            // The cache key carries the configured prefix.
            let response = service.api_response("Jane Doe", &options, None).await.unwrap();
            let key = &response.data.metadata.cache_key;
            assert!(key.starts_with("app_url_"), "{key}");
            let digest = key.strip_prefix("app_url_").unwrap();
            assert!(
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "{key}"
            );
        })
        .await;
}

#[tokio::test]
async fn a_file_is_named_after_what_the_encoder_receives() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let avatar = service.create("Jane Doe").unwrap();
            let avatar = avatar.avatar();
            // The default JPEG quality and the same quality given explicitly are one encoding.
            let default = service
                .store_optimized(avatar, &ExportOptions::new(ImageFormat::Jpeg))
                .await
                .unwrap();
            let explicit = service
                .store_optimized(avatar, &ExportOptions::new(ImageFormat::Jpeg).quality(90))
                .await
                .unwrap();
            assert_eq!(default.path, explicit.path);
            // A quality the format ignores is no part of the name.
            let png = service
                .store_optimized(avatar, &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            let other = service
                .store_optimized(avatar, &ExportOptions::new(ImageFormat::Png).quality(10))
                .await
                .unwrap();
            assert_eq!(png.path, other.path);
            // Two JPEG settings that the encoder treats alike are one file.
            assert_eq!(
                stored_jpeg(&service, avatar, 0).await,
                stored_jpeg(&service, avatar, 1).await
            );
            assert_eq!(
                stored_jpeg(&service, avatar, 100).await,
                stored_jpeg(&service, avatar, 255).await
            );
            // A sprite sheet's file follows its quality.
            let sheet = SpriteSheet::new([
                Variation::new(),
                Variation::new().background(Color::parse("#ff0000").unwrap()),
            ]);
            let soft = service
                .create_sprite_sheet(avatar, &sheet, &ExportOptions::new(ImageFormat::Jpeg).quality(30))
                .await
                .unwrap();
            let sharp = service
                .create_sprite_sheet(avatar, &sheet, &ExportOptions::new(ImageFormat::Jpeg).quality(80))
                .await
                .unwrap();
            assert_ne!(soft.path, sharp.path);
            assert_ne!(
                std::fs::read(disks.path(&soft.path)).unwrap(),
                std::fs::read(disks.path(&sharp.path)).unwrap()
            );
        })
        .await;
}

#[tokio::test]
async fn jpeg_files_follow_the_quality_setting() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let bytes_on_disk = |url: &str| std::fs::read(stored(&disks, url)).unwrap();
            let size_on_disk = |url: &str| std::fs::metadata(stored(&disks, url)).unwrap().len();

            // A cached URL at quality 20 is a smaller JPEG of the same size than one at 95.
            let mut hd = service.create("Jane Doe").unwrap();
            hd = hd.set_quality(ImageFormat::Jpeg, 20);
            let soft_url = hd.cached_url(ImageFormat::Jpeg, Some("small")).await.unwrap();
            hd = hd.set_quality(ImageFormat::Jpeg, 95);
            let sharp_url = hd.cached_url(ImageFormat::Jpeg, Some("small")).await.unwrap();
            let (soft, sharp) = (bytes_on_disk(&soft_url), bytes_on_disk(&sharp_url));
            assert!(
                soft.starts_with(&[0xff, 0xd8]) && sharp.starts_with(&[0xff, 0xd8]),
                "JPEG files"
            );
            for bytes in [&soft, &sharp] {
                assert_eq!(dimensions(bytes), (128, 128));
            }
            assert!(
                soft.len() < sharp.len(),
                "{} and {} bytes",
                soft.len(),
                sharp.len()
            );

            // The API's main and responsive files use the quality of the request's options.
            let soft = service
                .api_response(
                    "Jane Doe",
                    &ExportOptions::new(ImageFormat::Jpeg).quality(20),
                    None,
                )
                .await
                .unwrap();
            let sharp = service
                .api_response(
                    "Jane Doe",
                    &ExportOptions::new(ImageFormat::Jpeg).quality(95),
                    None,
                )
                .await
                .unwrap();
            assert!(
                size_on_disk(&soft.data.avatar.url) < size_on_disk(&sharp.data.avatar.url),
                "the main file"
            );
            for (name, soft_url) in &soft.data.avatar.responsive_urls {
                let sharp_url = &sharp.data.avatar.responsive_urls[name];
                assert_ne!(soft_url, sharp_url, "{name}");
                assert!(
                    size_on_disk(soft_url) < size_on_disk(sharp_url),
                    "{name}: the file at quality 20 is smaller"
                );
            }
        })
        .await;
}

#[tokio::test]
async fn payloads_carry_their_documented_keys() {
    // The keys of each payload, as `serde_json` writes them, so a renamed field can't pass.

    fn json(value: &impl serde::Serialize) -> serde_json::Value {
        serde_json::to_value(value).unwrap()
    }
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let info = json(&service.create("Jane Doe").unwrap().info());
            assert_eq!(
                keys(&info),
                [
                    "configuration",
                    "dimensions",
                    "estimated_file_sizes",
                    "hash",
                    "initials",
                    "name",
                    "performance",
                    "styling"
                ]
            );
            assert_eq!(keys(&info["dimensions"]), ["height", "width"]);
            assert_eq!(
                keys(&info["styling"]),
                ["background", "border", "font_size", "foreground", "shape"]
            );
            assert_eq!(keys(&info["styling"]["border"]), ["color", "radius", "size"]);
            assert_eq!(
                keys(&info["configuration"]),
                ["export_path", "hd_enabled", "responsive_sizes"]
            );
            assert_eq!(
                keys(&info["configuration"]["responsive_sizes"]["small"]),
                ["font_size", "height", "width"]
            );
            assert_eq!(keys(&info["performance"]), ["cache_enabled", "storage_disk"]);

            let response = json(
                &service
                    .api_response("Jane Doe", &ExportOptions::new(ImageFormat::Png), None)
                    .await
                    .unwrap(),
            );
            assert_eq!(keys(&response), ["data", "success", "timestamp"]);
            assert_eq!(keys(&response["data"]), ["avatar", "metadata"]);
            assert_eq!(
                keys(&response["data"]["avatar"]),
                ["initials", "name", "placeholder", "responsive_urls", "url"]
            );
            assert_eq!(
                keys(&response["data"]["metadata"]),
                ["cache_key", "dimensions", "format", "hash", "size"]
            );

            let health = json(&service.health_check().await);
            assert_eq!(keys(&health), ["checks", "statistics", "status", "warnings"]);
            assert_eq!(
                keys(&health["checks"]),
                [
                    "cache_functional",
                    "export_formats_supported",
                    "storage_accessible",
                    "within_storage_limits"
                ]
            );

            let export = json(
                &service
                    .create_and_export("Jane Doe", &ExportOptions::new(ImageFormat::Png))
                    .await
                    .unwrap(),
            );
            assert_eq!(
                keys(&export),
                ["format", "metadata", "name", "responsive_urls", "url"]
            );
            assert_eq!(
                keys(&export["metadata"]),
                ["background", "font_size", "foreground", "hash", "height", "width"]
            );
            let batch = json(
                &service
                    .batch_create_and_export(&["Jane Doe"], &ExportOptions::new(ImageFormat::Png))
                    .await
                    .unwrap(),
            );
            assert!(batch.is_array() && batch.as_array().unwrap().len() == 1);

            let formats = json(
                &service
                    .export_all_formats(service.create("Jane Doe").unwrap().avatar())
                    .await
                    .unwrap(),
            );
            assert!(formats.is_array() && formats.as_array().unwrap().len() == 3);
            for entry in formats.as_array().unwrap() {
                assert_eq!(keys(entry), ["cached_url", "format", "url"]);
            }
        })
        .await;
}

#[tokio::test]
async fn a_cached_path_outside_the_storage_directory_is_ignored() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let options = ExportOptions::new(ImageFormat::Png);
            let response = service
                .api_response("Technical User", &options, Some("small"))
                .await
                .unwrap();
            let key = &response.data.metadata.cache_key;
            let cache = laravel::cache::manager().default_store().unwrap();
            write(&disks.path("elsewhere/keep.png"), &fill(7, 2048), DAY);
            cache
                .put(
                    key,
                    serde_json::json!({ "path": "elsewhere/keep.png" }),
                    Duration::from_secs(60),
                )
                .await
                .unwrap();
            let avatar = service
                .create("Technical User")
                .unwrap()
                .avatar()
                .clone()
                .set_dimension(128, 128)
                .set_font_size(48.0);
            let url = service.cached_or_generate(&avatar, &options).await.unwrap();
            assert!(url.contains("/files/avatars/Technical_User_"), "{url}");
            assert!(disks.path("elsewhere/keep.png").exists());
        })
        .await;
}

#[tokio::test]
async fn an_unknown_size_name_is_refused_before_anything_is_written() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let hd = service.create("Jane Doe").unwrap();
            let options = ExportOptions::new(ImageFormat::Png);
            let results = [
                service
                    .cached_url(hd.avatar(), hd.responsive_sizes(), &options, Some("a/b"))
                    .await
                    .map(|_| ()),
                service
                    .api_response("Jane Doe", &options, Some("giant"))
                    .await
                    .map(|_| ()),
                service
                    .batch_export(&["Jane Doe"], hd.responsive_sizes(), &options, Some("../x"))
                    .await
                    .map(|_| ()),
            ];
            for result in results {
                let error = result.unwrap_err();
                assert!(
                    matches!(&error, Error::UnknownResponsiveSize(name) if !name.is_empty()),
                    "{error}"
                );
            }
            assert!(!disks.path("avatars").exists());
        })
        .await;
}

#[test]
fn responsive_size_names_are_plain_labels() {
    use laravel_rust_avatar::{ResponsiveSizes, is_size_name};

    assert!(is_size_name("small"));
    assert!(is_size_name("x-2_3"));
    assert!(!is_size_name(""));
    for bad in ["a/b", "../a", "a b", "a.b", "é", "a\\b", "small.png"] {
        assert!(!is_size_name(bad), "{bad}");
        let mut sizes = ResponsiveSizes::new();
        assert!(sizes.insert(bad, ResponsiveSize::new(64)).is_none(), "{bad}");
        assert!(sizes.get(bad).is_none(), "{bad}");
    }
    assert!(serde_json::from_str::<ResponsiveSizes>(r#"{"a/b": {"width": 64}}"#).is_err());
    let sizes = serde_json::from_str::<ResponsiveSizes>(
        r#"{"tiny": {"width": 64, "height": null, "fontSize": null}}"#,
    )
    .unwrap();
    assert_eq!(sizes.get("tiny"), Some(ResponsiveSize::new(64)));
}

#[tokio::test]
async fn the_hd_quality_reaches_cached_files() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let mut hd = service.create("Jane Doe").unwrap();
            let soft = hd.clone().set_quality(ImageFormat::Jpeg, 20);
            hd = hd.set_quality(ImageFormat::Jpeg, 95);
            let soft_url = soft.cached_url(ImageFormat::Jpeg, Some("small")).await.unwrap();
            let sharp_url = hd.cached_url(ImageFormat::Jpeg, Some("small")).await.unwrap();
            assert_ne!(soft_url, sharp_url);
            assert!(stored(&disks, &soft_url).exists());
            assert!(stored(&disks, &sharp_url).exists());

            // The API's files use the quality of the request's options.
            let options = ExportOptions::new(ImageFormat::Jpeg).quality(40);
            let response = service
                .api_response("Jane Doe", &options, Some("small"))
                .await
                .unwrap();
            assert!(response.data.avatar.url.ends_with(".jpg"));
            for url in response.data.avatar.responsive_urls.values() {
                assert!(url.ends_with(".jpg"), "{url}");
            }
            assert_eq!(list(&disks, "avatars").len(), 2 + 1 + 6);
        })
        .await;
}

#[tokio::test]
async fn cached_or_generate_reuses_the_url_and_regenerates_a_missing_file() {
    // PHP: `storage-cached-or-generate-reuse`.
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let avatar = service.create("Jane Doe").unwrap().avatar().clone();
            let options = ExportOptions::new(ImageFormat::Png);
            let first = service.cached_or_generate(&avatar, &options).await.unwrap();
            assert_eq!(
                service.cached_or_generate(&avatar, &options).await.unwrap(),
                first
            );

            let today = laravel::now().strftime("%Y-%m-%d").to_string();
            let name = file_name(&first);
            assert!(
                name.starts_with(&format!("{}_", sanitize_storage_name(avatar.name())))
                    && name.ends_with(&format!("_{today}.png")),
                "{first}"
            );
            std::fs::write(stored(&disks, &first), b"marker").unwrap();
            assert_eq!(
                service.cached_or_generate(&avatar, &options).await.unwrap(),
                first
            );
            assert_eq!(std::fs::read(stored(&disks, &first)).unwrap(), b"marker");

            std::fs::remove_file(stored(&disks, &first)).unwrap();
            assert_eq!(
                service.cached_or_generate(&avatar, &options).await.unwrap(),
                first
            );
            assert!(
                std::fs::read(stored(&disks, &first))
                    .unwrap()
                    .starts_with(b"\x89PNG")
            );

            // Another style is another file, with another URL.
            let red = avatar.clone().set_background(Color::parse("#ff0000").unwrap());
            let other = service.cached_or_generate(&red, &options).await.unwrap();
            assert_ne!(other, first);
            let jpg = service
                .cached_or_generate(&avatar, &ExportOptions::new(ImageFormat::Jpeg))
                .await
                .unwrap();
            assert!(jpg.ends_with(".jpg"));
            assert_eq!(list(&disks, "avatars").len(), 3);
        })
        .await;
}

#[tokio::test]
async fn every_format_and_a_sprite_sheet_can_be_stored() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let avatar = service.create("Jane Doe").unwrap().avatar().clone();
            let exports = service.export_all_formats(&avatar).await.unwrap();
            let formats: Vec<ImageFormat> = exports.iter().map(|export| export.format).collect();
            assert_eq!(formats, [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Webp]);
            for export in &exports {
                assert!(
                    export.url.ends_with(&format!(".{}", export.format.extension())),
                    "{}",
                    export.url
                );
                assert_eq!(export.cached_url, export.url);
            }
            assert_eq!(list(&disks, "avatars").len(), 3);

            let sheet = SpriteSheet::new([
                Variation::new(),
                Variation::new().background(Color::parse("#ff0000").unwrap()),
            ]);
            let file = service
                .create_sprite_sheet(&avatar, &sheet, &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            assert!(file.path.starts_with("avatars/Jane_Doe_sprite_"), "{}", file.path);
            assert_eq!((file.width, file.height), (1024, 512));
            let bytes = std::fs::read(disks.path(&file.path)).unwrap();
            assert_eq!(&bytes[16..20], &1024u32.to_be_bytes());
            assert_eq!(&bytes[20..24], &512u32.to_be_bytes());

            let stats = service.storage_stats().await.unwrap();
            assert_eq!(
                stats.formats,
                BTreeMap::from([
                    ("jpg".to_owned(), 1),
                    ("png".to_owned(), 2),
                    ("webp".to_owned(), 1)
                ])
            );
        })
        .await;
}

#[tokio::test]
async fn sprite_sheets_follow_the_sheet_and_the_encoder() {
    let disks = app(|settings| settings.avatar.limits.max_batch_size = 2);
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let avatar = service.create("Jane Doe").unwrap().avatar().clone();
            let one = SpriteSheet::new([Variation::new()]);
            let two = SpriteSheet::new([
                Variation::new(),
                Variation::new().background(Color::parse("#ff0000").unwrap()),
            ]);
            let options = ExportOptions::new(ImageFormat::Png);
            let a = service
                .create_sprite_sheet(&avatar, &one, &options)
                .await
                .unwrap();
            let b = service
                .create_sprite_sheet(&avatar, &two, &options)
                .await
                .unwrap();
            let c = service
                .create_sprite_sheet(&avatar, &two, &ExportOptions::new(ImageFormat::Jpeg))
                .await
                .unwrap();
            assert_ne!(a.path, b.path);
            assert_ne!(b.path, c.path);
            assert_ne!((a.width, a.height), (b.width, b.height));
            for file in [&a, &b, &c] {
                assert!(disks.path(&file.path).exists());
            }

            let mut hd = service.create("Jane Doe").unwrap();
            let error = hd
                .export_multiple(&[ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Webp])
                .await
                .unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::LimitExceeded {
                        limit: Limit::BatchSize,
                        actual: 3,
                        max: 2
                    }
                ),
                "{error}"
            );
            let error = hd.export_responsive(ImageFormat::Png).await.unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::LimitExceeded {
                        limit: Limit::BatchSize,
                        ..
                    }
                ),
                "{error}"
            );
            assert_eq!(list(&disks, "avatars").len(), 3);
        })
        .await;
}

#[tokio::test]
async fn the_service_builds_responses_and_placeholders() {
    let disks = app(|_| {});
    disks
        .app
        .travel_to(laravel::time::Timestamp::from_second(1_700_000_000).unwrap());
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let avatar = service.create("Jane Doe").unwrap().avatar().clone();
            let response = service
                .to_response(&avatar, &ResponseOptions::public_for_one_year())
                .await
                .unwrap();
            assert_eq!(
                response.headers().get("cache-control").unwrap(),
                "public, max-age=31536000"
            );
            assert_eq!(
                response.headers().get("last-modified").unwrap(),
                "Tue, 14 Nov 2023 22:13:20 GMT"
            );

            let placeholder = service.to_placeholder(&avatar).await.unwrap();
            assert!(placeholder.starts_with("data:image/png;base64,"));
            let other = service.create("John Doe").unwrap().avatar().clone();
            assert_ne!(placeholder, service.to_placeholder(&other).await.unwrap());
            assert_eq!(avatar.width(), 512, "a placeholder doesn't change the avatar");
        })
        .await;
}

#[tokio::test]
async fn health_check_passes_on_a_working_disk_and_store() {
    // PHP: `hd-avatar-info-and-health-check`.
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let report = service.health_check().await;
            assert_eq!(report.status, HealthStatus::Healthy);
            assert_eq!(
                report.checks,
                BTreeMap::from([
                    ("storage_accessible".to_owned(), true),
                    ("cache_functional".to_owned(), true),
                    ("within_storage_limits".to_owned(), true),
                    ("export_formats_supported".to_owned(), true),
                ])
            );
            assert!(report.warnings.is_empty());
            assert!(report.statistics.is_some());
            assert!(list(&disks, "avatars").is_empty(), "the probe file stays behind");
            assert_eq!(
                serde_json::to_value(&report).unwrap()["status"],
                "healthy",
                "the status serializes as PHP's string"
            );
        })
        .await;
}

#[tokio::test]
async fn health_check_is_degraded_when_the_disk_is_missing_or_nearly_full() {
    let missing = app(|settings| settings.hd.storage.disk = Some("missing".into()));
    let report = missing
        .app
        .scope(async || missing.service().await.health_check().await)
        .await;
    assert_eq!(report.status, HealthStatus::Degraded);
    assert_eq!(
        report.checks,
        BTreeMap::from([
            ("storage_accessible".to_owned(), false),
            ("cache_functional".to_owned(), true),
            ("within_storage_limits".to_owned(), false),
            ("export_formats_supported".to_owned(), true),
        ])
    );
    assert!(report.statistics.is_none());
    assert!(report.warnings.is_empty());

    let full = app(|settings| settings.hd.storage.max_storage_mb = 1);
    let report = full
        .app
        .scope(async || {
            write(&full.path("avatars/big.png"), &fill(1, 1_000_000), DAY);
            full.service().await.health_check().await
        })
        .await;
    assert_eq!(report.status, HealthStatus::Degraded);
    assert!(!report.checks["within_storage_limits"]);
    assert_eq!(
        report.warnings,
        ["storage usage is at 95.37% of the quota; cleanup recommended"]
    );
}

#[tokio::test]
async fn health_probes_leave_other_files_and_cache_entries_alone() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            // A file with the probe's old, fixed name belongs to someone else.
            write(&disks.path("avatars/.avatar-health-check"), b"not ours", DAY);
            // A cache entry named like a probe's belongs to someone else too.
            let cache = laravel::cache::manager().default_store().unwrap();
            cache
                .put("avatar_health-sentinel", "keep", Duration::from_secs(600))
                .await
                .unwrap();
            let report = service.health_check().await;
            assert_eq!(report.status, HealthStatus::Healthy);
            assert_eq!(
                std::fs::read(disks.path("avatars/.avatar-health-check")).unwrap(),
                b"not ours"
            );
            assert_eq!(list(&disks, "avatars"), ["avatars/.avatar-health-check"]);
            assert_eq!(
                cache.get::<String>("avatar_health-sentinel").await.unwrap(),
                Some("keep".to_owned())
            );
        })
        .await;
}

#[tokio::test]
async fn a_private_disk_stores_files_but_refuses_urls() {
    let disks = app(|settings| settings.hd.storage.disk = Some("private".into()));
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let avatar = service.create("Jane Doe").unwrap().avatar().clone();
            let file = service
                .store_optimized(&avatar, &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            assert!(disks.root.path().join("private").join(&file.path).exists());
            let error = service.stored_url(&file).await.unwrap_err();
            assert!(matches!(error, Error::Storage(_)), "{error}");
            assert!(error.to_string().contains("no public URL"), "{error}");
            assert_eq!(service.storage_stats().await.unwrap().disk, "private");
        })
        .await;
}

#[tokio::test]
async fn info_and_api_response_describe_the_avatar() {
    let disks = app(|_| {});
    disks
        .app
        .scope(async || {
            let service = disks.service().await;
            let info = service.create("Technical User").unwrap().info();
            assert_eq!(info.name, "Technical User");
            assert_eq!(info.initials, "TU");
            assert_eq!((info.dimensions.width, info.dimensions.height), (512, 512));
            assert_eq!(info.hash.len(), 16);
            assert_eq!(info.styling.font_size, 192.0);
            assert!(info.performance.cache_enabled);
            assert_eq!(info.performance.storage_disk, "avatars");
            assert_eq!(info.configuration.export_path, "avatars");
            let small = &info.configuration.responsive_sizes["small"];
            assert_eq!((small.width, small.height, small.font_size), (128, 128, 48.0));
            assert_eq!(info.estimated_file_sizes["png"], 917_504);

            let response = service
                .api_response(
                    "Technical User",
                    &ExportOptions::new(ImageFormat::Png),
                    Some("small"),
                )
                .await
                .unwrap();
            assert!(response.success);
            assert_eq!(response.data.avatar.name, "Technical User");
            assert_eq!(response.data.avatar.initials, "TU");
            assert!(response.data.avatar.url.ends_with(".png"));
            assert!(
                response
                    .data
                    .avatar
                    .placeholder
                    .starts_with("data:image/png;base64,")
            );
            assert_eq!(response.data.avatar.responsive_urls.len(), 6);
            assert_eq!(response.data.metadata.size, "small");
            assert_eq!(response.data.metadata.format, ImageFormat::Png);
            assert_eq!(
                (
                    response.data.metadata.dimensions.width,
                    response.data.metadata.dimensions.height
                ),
                (128, 128)
            );
            assert_eq!(
                response.timestamp,
                laravel::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
            );

            // The URL is cached under the key the response names, for seven days.
            let key = &response.data.metadata.cache_key;
            assert!(key.starts_with("avatar_url_"), "{key}");
            let cache = laravel::cache::manager().default_store().unwrap();
            let cached: Option<serde_json::Value> = cache.get(key).await.unwrap();
            let path = cached.unwrap()["path"].as_str().unwrap().to_owned();
            assert!(response.data.avatar.url.ends_with(&path), "{path}");
            disks.app.travel(7 * DAY + Duration::from_secs(1));
            assert_eq!(cache.get::<serde_json::Value>(key).await.unwrap(), None);
        })
        .await;
}
