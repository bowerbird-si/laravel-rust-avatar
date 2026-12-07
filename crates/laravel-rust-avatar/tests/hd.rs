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

/// The files directly under `directory`, as the disk names them.
fn list(disks: &Disks, directory: &str) -> Vec<String> {
    let entries = std::fs::read_dir(disks.path(directory)).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| format!("{directory}/{name}"))
        .collect()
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
            assert_eq!(png.path, format!("avatars/{hash}_1700000000.png"));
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

            let call = || service.cached_url(&avatar, &sizes, ImageFormat::Png, Some("small"));
            let first = call().await.unwrap();
            assert_eq!(call().await.unwrap(), first);

            let small = sizes.get("small").unwrap();
            let sized = avatar
                .clone()
                .set_dimension(small.width, small.effective_height())
                .set_font_size(small.effective_font_size());
            let path = format!("avatars/{}_small.png", sized.content_hash());
            assert!(first.ends_with(&format!("/files/{path}")), "{first}");
            std::fs::write(disks.path(&path), b"marker").unwrap();
            assert_eq!(call().await.unwrap(), first);
            assert_eq!(
                std::fs::read(disks.path(&path)).unwrap(),
                b"marker",
                "the file was written again"
            );

            // `medium` is the default size; an unknown size keeps the avatar's own dimensions.
            let medium = service
                .cached_url(&avatar, &sizes, ImageFormat::Png, None)
                .await
                .unwrap();
            assert!(medium.contains("_medium.png"));
            let giant = service
                .cached_url(&avatar, &sizes, ImageFormat::Png, Some("giant"))
                .await
                .unwrap();
            assert!(giant.contains(&format!("/{}_giant.png", avatar.content_hash())));

            let files = service
                .export_responsive(&avatar, &sizes, &ExportOptions::new(ImageFormat::Png))
                .await
                .unwrap();
            assert_eq!(files.len(), 6);
            let now = laravel::now().timestamp().as_second();
            for (file, (size, _)) in files.iter().zip(sizes.iter()) {
                assert!(file.path.starts_with("avatars/"), "{}", file.path);
                assert!(
                    file.path.ends_with(&format!("_{size}_{now}.png")),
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
            let hash = exported.metadata.hash.clone();
            let expected = format!("Jane_Doe_{hash}_{today}.png");
            assert!(
                exported.url.ends_with(&format!("/files/avatars/{expected}")),
                "{}",
                exported.url
            );
            assert!(disks.path(&format!("avatars/{expected}")).exists());
            assert_eq!(exported.metadata.width, 512);
            assert_eq!(exported.metadata.font_size, 192.0);

            let names: Vec<&str> = exported.responsive_urls.keys().map(String::as_str).collect();
            assert_eq!(names, ["large", "medium", "small", "thumbnail", "xl", "xxl"]);
            for (size, url) in &exported.responsive_urls {
                assert!(url.contains(&format!("Jane_Doe_{size}_")), "{size}: {url}");
                assert!(url.ends_with(&format!("_{today}.png")), "{size}: {url}");
            }
            assert_eq!(list(&disks, "avatars").len(), 7);

            let stats = service.storage_stats().await.unwrap();
            assert_eq!((stats.file_count, stats.formats.get("png")), (7, Some(&7)));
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
            assert_eq!(list(&disks, "avatars").len(), 4);
        })
        .await;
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

            let before = service.storage_stats().await.unwrap();
            assert_eq!((before.file_count, before.total_size_bytes), (2, 3072));
            assert_eq!(before.average_file_size_kb, 1.5);

            let report = service.cleanup(30 * DAY).await.unwrap();
            assert_eq!(report.old_files, ["avatars/old.png"]);
            assert_eq!(report.freed_bytes, 2048);
            let after = service.storage_stats().await.unwrap();
            assert_eq!(
                (
                    after.file_count,
                    after.total_size_bytes,
                    after.average_file_size_kb
                ),
                (1, 1024, 1.0)
            );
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
            assert_eq!(service.storage_stats().await.unwrap().file_count, 2);

            // Nothing left to clean: the older duplicate stays.
            let again = service.perform_cleanup().await.unwrap();
            assert!(
                again.old_files.is_empty()
                    && again.large_files.is_empty()
                    && again.duplicate_files.is_empty()
            );
            assert_eq!(
                list(&disks, "avatars"),
                ["avatars/dup_older.png", "avatars/medium.png"]
            );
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
                (stats.storage_limit_mb, stats.usage_percentage, stats.file_count),
                (0, 0.0, 2)
            );

            let report = service.perform_cleanup().await.unwrap();
            assert!(report.large_files.is_empty());
            assert_eq!(list(&disks, "avatars").len(), 2);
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
            let name = format!(
                "{}_{}_{}.png",
                sanitize_storage_name(avatar.name()),
                avatar.content_hash(),
                today
            );
            assert!(first.ends_with(&format!("/files/avatars/{name}")), "{first}");
            std::fs::write(disks.path(&format!("avatars/{name}")), b"marker").unwrap();
            assert_eq!(
                service.cached_or_generate(&avatar, &options).await.unwrap(),
                first
            );
            assert_eq!(
                std::fs::read(disks.path(&format!("avatars/{name}"))).unwrap(),
                b"marker"
            );

            std::fs::remove_file(disks.path(&format!("avatars/{name}"))).unwrap();
            assert_eq!(
                service.cached_or_generate(&avatar, &options).await.unwrap(),
                first
            );
            assert!(
                std::fs::read(disks.path(&format!("avatars/{name}")))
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
            assert!(key.starts_with("avatar_url_"));
            let cache = laravel::cache::manager().default_store().unwrap();
            let cached: Option<serde_json::Value> = cache.get(key).await.unwrap();
            assert_eq!(cached.unwrap()["url"], response.data.avatar.url);
            disks.app.travel(7 * DAY + Duration::from_secs(1));
            assert_eq!(cache.get::<serde_json::Value>(key).await.unwrap(), None);
        })
        .await;
}
