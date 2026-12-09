# HD storage

The HD layer stores avatar images as files on a filesystem disk, gives each file a URL, and keeps the directory within its age and size limits.

It is PHP's `HDAvatarResponse`, `HDAvatar` and `StorageOptimization`, with the bugs fixed that make
most of those methods throw under Intervention Image 4. The service is `HdAvatarService`, registered
by the provider with the `hd` feature.

## Pick a public disk

Stored files are meant to be served to browsers, so the disk needs a public URL. The default disk
is `local`, which Laravel for Rust mounts privately; set `hd.storage.disk` to a public disk, such as
`public`:

```toml
# .env
AVATAR_STORAGE_DISK=public
```

`stored_url` and every method that returns a URL fail with `Error::Storage` on a disk without a
public URL.

## One HD avatar

`create` returns an `HdAvatar`: the avatar at the HD size (512 × 512 with font size 192 while
`hd.enabled` is on), with the responsive sizes and the HD quality attached.

```rust
use laravel::container::Inject;
use laravel_rust_avatar::{Error, HdAvatarService, ImageFormat};

async fn export(avatars: Inject<HdAvatarService>) -> Result<String, Error> {
    let mut hd = avatars.create("Jane Doe")?;
    let file = hd.export(ImageFormat::Png).await?;
    Ok(file.path)
}
```

| Method | What it does |
| --- | --- |
| `export(format)` | Writes `<export path>/<hash>_<timestamp>.<ext>` and remembers the file in `exported_files()`. |
| `export_multiple(&[formats])` | The same for several formats. |
| `export_responsive(format)` | Writes `<export path>/<hash>_<size>_<timestamp>.<ext>` for every responsive size. |
| `cached_url(format, size)` | The URL of the avatar at a size (`"medium"` when `None`), written once as `<hash>_<size>.<ext>`. |
| `to_placeholder()` | A blurred 64 × 64 PNG data URI to show while a larger image loads. |
| `to_response(&options)` | An image response, as [`AvatarManager::to_response`] gives one. |

`set_hd_mode`, `set_quality` and `set_responsive_size` change the HD avatar's own settings and
return it. `avatar()` gives the `Avatar` itself, to change with its setters.

[`AvatarManager::to_response`]: https://docs.rs/laravel-rust-avatar/latest/laravel_rust-avatar/struct.AvatarManager.html#method.to_response

## Stored files and cached URLs

The storage methods work on the storage directory (`hd.storage.directory`, `avatars` by default) and
name a file after its content: `<name>_<hash>_<date>.<ext>`. The hash covers the name, the size, the
colors, the font and the border, so the same avatar always has the same file name.

| Method | What it does |
| --- | --- |
| `store_optimized(&avatar, &options)` | Stores the avatar and returns the `StoredFile` (path, format, size). |
| `stored_url(&file)` | The file's public URL. |
| `cached_or_generate(&avatar, &options)` | The URL, from the cache when the file is still there. Otherwise it stores the file. The cache holds the file's path for seven days, and the URL is built from the disk on every call, so each host gets its own. |
| `batch_store_optimized(&[names], &options)` | Stores several avatars. |
| `create_and_export(name, &options)` | Stores the avatar and every responsive size, and returns their URLs with the dimensions and colors. |
| `batch_create_and_export(&[names], &options)` | The same for several names. |
| `export_all_formats(&avatar)` | Stores PNG, JPEG and WebP copies. |
| `create_sprite_sheet(&avatar, &sheet, &options)` | Stores a sprite sheet of the avatar's variations. |
| `api_response(name, &options, size)` | Everything an API client needs: the URL, a placeholder and the URLs of the other sizes, ready to serialize. |
| `info()` on the `HdAvatar` | The initials, dimensions, colors, responsive sizes and estimated file sizes, as PHP's `getAvatarInfo()`. |

A batch longer than `limits.max_batch_size` fails with `Error::LimitExceeded` before anything is
written.

## Cleanup

`perform_cleanup` makes three passes over the storage directory:

1. Files older than `hd.storage.max_age_days` are removed.
2. Over `hd.storage.max_storage_mb`, the largest files are removed until 80% of the quota is left.
   A quota of `0` means no limit.
3. A file whose content an older file already has is removed; the older one stays.

It returns a `CleanupReport` with the removed files per pass and the bytes they held.
`optimize_storage` runs it and returns what PHP's `optimizeStorage()` returns: the statistics from
before and after, the report, and an `optimization_summary` with the files removed, the space saved
and its share, computed from the sizes in MiB as PHP computes them. `cleanup(max_age)` removes
only the files older than `max_age` under the export path.

Both directories must hold avatars only: the cleanup methods consider every file below them, and
remove what is old, too large for the quota or a duplicate. They must be relative and free of `.`
and `..` segments; the provider refuses others when the application starts, and a service built
directly checks them at the first operation that uses them.

A store doesn't run the cleanup by itself. Run it from a scheduled task; the
[Cookbook](cookbook.md#a-cleanup-job) has the recipe.

## Statistics and health

`storage_stats` counts the files on the disk: how many, how large, per format, the used share of
the quota, and when they were counted.

`health_check` uses the disk and the cache store instead of assuming they work. It answers
`Healthy`, `Degraded` (one or two checks failed) or `Unhealthy`, the four checks, and warnings, such
as a usage over 90% of the quota.
