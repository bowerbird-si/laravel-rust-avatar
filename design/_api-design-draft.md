# Rust API design for `laravel-rust-disposable-domains`

The design has three main choices:

- **Sync and async are separate methods.** List checks are synchronous and never fail. MX checks are separate `async` methods that look up the domain first and only query DNS when it isn't already listed.
- **Reads are lock-free.** The list sits behind an `ArcSwap`.
- **The source list is stored unfiltered.** The whitelist and blacklist are applied when checking, not baked into the stored list.

I checked the facts below against `/tmp/upstream-disposable-email/src`, the captcha crate, and the `laravel-rust` 0.2 sources and docs. I did not create or edit any files.

## 1. Crate split, features and dependencies

**`laravel-rust-disposable-domains-core`** has no framework and no runtime dependency.

| Dependency | Why | Already pulled in by `laravel-rust` 0.2? |
|---|---|---|
| `idna = "1"` | Normalises domains (Unicode to punycode, lowercase) | yes (`laravel_core`, `laravel_http`) |
| `serde_json = "1"` | Strict parsing of a JSON array of strings (`from_slice::<Vec<String>>`), no serde derive | yes |
| `thiserror = "2"` | Typed errors | yes |
| `arc-swap = "1"` | Lock-free swap of the whole list | yes (it's in the captcha lockfile) |
| `tracing = "0.1"` | Warnings for DNS failures, a corrupt storage file and skipped entries | yes |
| `flate2` (optional, `default-features = false, features = ["rust_backend"]`) | Unzips the bundled list | yes |
| `hickory-resolver` (optional, tokio and system-config only) | Built-in MX resolver | **no, this is new to the tree** |
| `reqwest = "0.13"` (optional, `default-features = false`) | `ReqwestFetcher` for users outside Laravel. It takes a client the caller builds, so the crate makes no TLS choice | yes (`laravel_client`) |

Core features: `default = ["bundled-domains"]`, plus `bundled-domains = ["dep:flate2"]`, `hickory = ["dep:hickory-resolver"]` and `reqwest = ["dep:reqwest"]`. All of them only add things.

The core needs no `futures` crate and no `tempfile` crate. Futures are boxed with `std::pin::Pin`. Atomic writes use only std (see §2).

**`laravel-rust-disposable-domains`** (the adapter) depends on `laravel-rust = { version = "0.2", default-features = false }`, the core crate, and `tracing`. Its features are `default = ["bundled-domains", "mx"]`, where `bundled-domains = ["core/bundled-domains"]` and `mx = ["core/hickory"]`.

- **Why `mx` is on by default:** PHP's MX check is built in (`dns_get_record`), so `Indisposable::with_mx()` should work out of the box. Users who want a smaller build set `default-features = false`.
- **The HTTP fetcher reuses `laravel::http::client`.** That gives the framework's timeouts and `client::fake()` in tests. It never enables `core/reqwest`.

**Bundled data:** `data/domains.json.gz` (about 669 KB, 109,388 domains). The crate embeds it with `include_bytes!` and unzips it once into a `LazyLock<Domains>`, so every instance shares it. `bundled::COUNT` and `bundled::UPDATED` (the snapshot date) are build-time constants. Before shipping, confirm the licence of disposable/disposable-email-domains and add it to `NOTICE`.

Memory: a `HashSet<Box<str>>` holding about 109k entries takes roughly 6–8 MB. That buys O(1) lookups and is an acceptable cost.

## 2. Core public API

```rust
// ── Normalisation helpers ──
/// Trims one trailing '.', converts IDNA to ASCII lowercase. None if empty or invalid.
pub fn normalize_domain(input: &str) -> Option<String>;
/// The part after the LAST '@' (`rsplit_once`), or None when it is missing or empty.
pub fn email_domain(email: &str) -> Option<&str>;

// ── An immutable, normalised set of domains. Cloning is cheap (Arc). ──
#[derive(Clone, Default)]
pub struct Domains(Arc<HashSet<Box<str>>>);
impl Domains {
    pub fn new<I, S>(domains: I) -> Self where I: IntoIterator<Item = S>, S: AsRef<str>; // normalises, drops invalid entries
    pub fn parse_json(bytes: &[u8]) -> Result<Self, ParseError>; // must be an array of strings with at least one valid entry
    #[cfg(feature = "bundled-domains")] pub fn bundled() -> Self;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn contains(&self, domain: &str) -> bool;          // exact match, input is normalised first
    pub fn iter(&self) -> impl Iterator<Item = &str>;
    pub fn union(&self, other: &Domains) -> Domains;
    pub fn to_json(&self) -> Vec<u8>;                       // sorted, compact, readable by PHP
}
impl<S: AsRef<str>> FromIterator<S> for Domains;
#[cfg(feature = "bundled-domains")] pub mod bundled { pub const COUNT: usize; pub const UPDATED: &str; pub fn domains() -> Domains; }

// ── Where a list comes from ──
pub const DEFAULT_SOURCE: &str = "https://cdn.jsdelivr.net/gh/disposable/disposable-email-domains@master/domains.json";
#[derive(Debug, Clone, PartialEq, Eq, Hash)] #[non_exhaustive]
pub enum Source { Url(String), File(PathBuf) }
impl Source {
    /// Accepts `https://…` and `file:///absolute/path` only. Plain http, relative paths and other schemes are refused.
    pub fn parse(s: &str) -> Result<Self, SourceError>;
}
impl FromStr for Source; impl Display for Source;

#[derive(Debug, Clone, PartialEq, Eq)] #[non_exhaustive]
pub enum ListSource { Bundled, Storage(PathBuf), Custom, Updated, Cache }

// ── Pluggable I/O. Users implement these with `async fn`; the crate boxes them internally. ──
#[non_exhaustive]
pub struct FetchRequest<'a> { pub url: &'a str, pub max_bytes: usize, pub timeout: Duration }
pub trait Fetcher: Send + Sync + 'static {
    /// Transport only: return the raw body and enforce `max_bytes`. The core parses and validates it.
    fn fetch(&self, request: FetchRequest<'_>) -> impl Future<Output = Result<Vec<u8>, FetchError>> + Send;
}
pub trait MxResolver: Send + Sync + 'static {
    /// MX target hosts. NXDOMAIN or no records must return Ok(vec![]). Err means a transient failure.
    fn mx_hosts(&self, domain: &str) -> impl Future<Output = Result<Vec<String>, MxLookupError>> + Send;
}
#[cfg(feature = "hickory")]  pub struct HickoryMxResolver; // ::system() -> Result<Self, MxLookupError>, .timeout(Duration). No hickory types in the public API.
#[cfg(feature = "reqwest")]  pub struct ReqwestFetcher;    // ::new(reqwest::Client)
pub mod testing { pub struct StaticFetcher; pub struct StaticMxResolver; } // always compiled, like captcha's testing module

// ── The service. Clone is an Arc clone; it is Send + Sync and is the container singleton. ──
#[derive(Clone)] pub struct DisposableDomains { /* Arc<Inner> */ }
#[must_use] pub struct Builder;
impl DisposableDomains {
    pub fn builder() -> Builder;
    #[cfg(feature = "bundled-domains")] pub fn bundled() -> Self;     // default options
    // Synchronous list checks. They never fail.
    pub fn is_disposable(&self, email: &str) -> bool;
    pub fn is_not_disposable(&self, email: &str) -> bool;
    pub fn is_indisposable(&self, email: &str) -> bool;              // alias, as in PHP
    pub fn is_disposable_domain(&self, domain: &str) -> bool;
    // Asynchronous MX checks
    pub async fn is_disposable_with_mx(&self, email: &str) -> Result<bool, MxError>;
    pub async fn is_not_disposable_with_mx(&self, email: &str) -> Result<bool, MxError>;
    pub async fn is_indisposable_with_mx(&self, email: &str) -> Result<bool, MxError>;
    pub async fn is_disposable_domain_with_mx(&self, domain: &str) -> Result<bool, MxError>;
    // State
    pub fn domains(&self) -> Domains;            // the source list, before whitelist and blacklist
    pub fn list_source(&self) -> ListSource;
    pub fn storage_path(&self) -> Option<&Path>;
    pub fn replace(&self, domains: Domains, source: ListSource);     // swaps in place; readers are never blocked
    pub fn reload(&self) -> Result<ListSource, StorageError>;         // storage, then bundled; on error the current list stays
    pub fn save(&self, domains: &Domains) -> Result<(), StorageError>; // atomic write
    pub fn flush_storage(&self) -> Result<(), StorageError>;          // a missing file is Ok
    pub async fn update(&self, fetcher: &impl Fetcher, sources: &[Source]) -> Result<UpdateReport, UpdateError>;
    pub fn clear_mx_cache(&self);
}
impl Builder {
    pub fn include_subdomains(self, yes: bool) -> Self;
    pub fn whitelist<I, S>(self, domains: I) -> Self;   // normalised, so matching ignores case
    pub fn blacklist<I, S>(self, domains: I) -> Self;   // extra blocked domains, empty by default
    pub fn storage(self, path: impl Into<PathBuf>) -> Self;
    pub fn domains(self, domains: Domains) -> Self;     // custom starting list; storage and bundled are skipped
    pub fn mx_resolver(self, resolver: impl MxResolver) -> Self; // with `hickory` and no resolver set: HickoryMxResolver::system(), built on first use
    pub fn mx_cache(self, ttl: Duration, capacity: usize) -> Self; // defaults 5 min and 10,000; capacity 0 turns caching off
    pub fn fetch_limits(self, max_bytes: usize, timeout: Duration) -> Self; // defaults 16 MiB and 30 s
    pub fn min_domains(self, n: usize) -> Self;          // smallest merged list `update` accepts, default 1
    pub fn build(self) -> Result<DisposableDomains, Error>;
}
#[derive(Debug, Clone)] #[non_exhaustive]
pub struct UpdateReport { pub domains: usize, pub per_source: Vec<(Source, usize)>, pub skipped: usize, pub persisted: Option<PathBuf> }
```

**Errors.** All are `thiserror` enums marked `#[non_exhaustive]`:

- `Error` (from `build`): `NoDomainList`, `Storage(StorageError)`.
- `StorageError`: `NotConfigured`, `Read { path, source: io::Error }`, `Write { .. }`, `CreateDir { .. }`, `Invalid { path, source: ParseError }`.
- `ParseError`: `Json(serde_json::Error)`, `NotAnArray`, `NotAString { index }`, `NoValidDomains`.
- `SourceError`: `UnsupportedScheme(String)`, `InsecureUrl`, `RelativePath`.
- `FetchError`: `Status { url, status: u16 }`, `TooLarge { url, limit }`, `Timeout { url }`, `Transport { url, source: Box<dyn Error + Send + Sync> }`.
- `UpdateError`: `NoSources`, `Fetch { source: Source, error: FetchError }`, `Read { .. }`, `Parse { source: Source, error: ParseError }`, `TooFew { count, min }`, `Storage(StorageError)`.
- `MxError`: `NoResolver`.
- `MxLookupError` is a struct wrapping `Box<dyn Error + Send + Sync>`.

**How a check matches.** Given a normalised host `h`:

1. If `h` is on the whitelist, it is not disposable. The whitelist always wins.
2. Otherwise check each suffix `s`, starting with `h` itself. Labels are only walked when `include_subdomains` is on, or when `h` is an MX host. Each check is O(1), so a lookup is O(labels).
   - `s` on the blacklist means disposable.
   - `s` in the source list and not on the whitelist means disposable.

**How an MX check works.**

1. Run the synchronous check first. If the domain is already listed, return `true` without any DNS query.
2. Otherwise get the MX hosts from a bounded TTL cache. It is a `std::sync::Mutex<HashMap>` with FIFO eviction, and the lock is never held across an `.await`.
3. On a cache miss, call the resolver. Hosts are normalised, and the null-MX `.` target is dropped.
4. Match each host with label walking, whatever `include_subdomains` says. This is PHP's rule.

Two rules keep the cache correct:

- **It stores hosts, not verdicts,** so a list update takes effect at once without clearing it.
- **Resolver errors count as "no MX hosts".** They are logged with `tracing::warn!` and not cached, which matches PHP treating `dns_get_record` returning `false` as an empty result.
- `MxError::NoResolver` is returned only when there is no resolver at all.

**Concurrency.** `Inner` holds:

- `ArcSwap<State { domains: Domains, source: ListSource }>`,
- the policy (whitelist and blacklist as `HashSet<Box<str>>`, plus `include_subdomains`), which never changes after `build`,
- optional storage,
- the MX cache,
- a `Mutex<()>` that serialises writes to storage.

Reads take `load()` and never lock. Async methods call `load_full()` before any `.await` so their futures stay `Send`. Concurrent updates fetch without the lock, then save and swap under the lock; each is atomic and the last writer wins.

**Loading at `build`.** The order is the `domains(..)` list, then the storage file, then the bundled list, else `Error::NoDomainList`. A corrupt storage file at `build` logs a warning and falls back to the bundled list, so the app still boots. An explicit `reload()` returns the error instead and keeps the current list.

**`update` steps:**

1. Fetch every source in order. A `File` source is read with std under the same size limit; a `Url` source goes through the `Fetcher`.
2. Parse each one strictly. **Any failure aborts the update and nothing is written.**
3. Merge the results and check them against `min_domains`.
4. Save atomically: create the parent directory, write a temp file in the same directory (opened with `create_new`, named with the pid and a counter), call `sync_all`, then `rename`.
5. Swap the new list in.

## 3. Laravel adapter

```rust
#[derive(Debug, Clone, Section)] #[non_exhaustive]
pub struct DisposableDomainsConfig {
    #[env("DISPOSABLE_EMAIL_SOURCES", separator = ",", default = vec![DEFAULT_SOURCE.into()])] pub sources: Vec<String>,
    /// When unset: app.storage_path("framework/disposable_domains.json"), the same file PHP uses.
    #[env("DISPOSABLE_EMAIL_STORAGE")] pub storage: Option<String>,
    #[env("DISPOSABLE_EMAIL_WHITELIST", separator = ",", default = vec![])] pub whitelist: Vec<String>,
    #[env("DISPOSABLE_EMAIL_BLACKLIST", separator = ",", default = vec![])] pub blacklist: Vec<String>,
    #[env("DISPOSABLE_EMAIL_INCLUDE_SUBDOMAINS", default = false)] pub include_subdomains: bool,
    #[env("DISPOSABLE_EMAIL_CACHE", default = true)] pub cache_enabled: bool,
    #[env("DISPOSABLE_EMAIL_CACHE_STORE")] pub cache_store: Option<String>,   // None = default store (PHP 'default')
    #[env("DISPOSABLE_EMAIL_CACHE_KEY", default = "disposable_email:domains")] pub cache_key: String,
    #[env("DISPOSABLE_EMAIL_CACHE_TTL", seconds, default = 2_592_000)] pub cache_ttl: ExactDuration, // 30 days; cache::put requires a TTL
    #[env("DISPOSABLE_EMAIL_RELOAD_INTERVAL", minutes, default = 60)] pub reload_interval: ExactDuration, // 0 = off
    #[env("DISPOSABLE_EMAIL_FETCH_TIMEOUT", seconds, default = 30)] pub fetch_timeout: ExactDuration,
    #[env("DISPOSABLE_EMAIL_FETCH_MAX_BYTES", default = 16_777_216)] pub fetch_max_bytes: usize,
    #[env("DISPOSABLE_EMAIL_MIN_DOMAINS", default = 1)] pub min_domains: usize,
    #[env("DISPOSABLE_EMAIL_MX_CACHE_TTL", seconds, default = 300)] pub mx_cache_ttl: ExactDuration,
    #[env("DISPOSABLE_EMAIL_MX_CACHE_SIZE", default = 10_000)] pub mx_cache_capacity: usize,
}
```

The env prefix follows PHP's config name (`disposable-email`), the way captcha uses `CAPTCHA_`.

**`DisposableDomainsServiceProvider`** is `#[derive(Clone, Default)]` and has `new()`, `.fetcher(impl Fetcher)` (replaces PHP's `fetcher` class setting), `.mx_resolver(impl MxResolver)` and `.domains(Domains)`.

- **`config`:** `config.discover(env!("CARGO_CRATE_NAME"), env)`.
- **`register`:**
  - Registers a singleton `DisposableDomains`. It loads from the cache if enabled, then the storage file, then the bundled list. If the cache store is down or holds a value of the wrong shape, it logs a warning, calls `forget`, and carries on, so the app still boots.
  - Registers a private `FetcherHandle(Arc<…>)` singleton. It defaults to `LaravelFetcher`.
  - Calls `app.discover(env!("CARGO_CRATE_NAME"))` to pick up the command.
  - Registers `app.ticks().every(reload_interval, …)`. Each tick checks the storage file's mtime and a `{cache_key}:version` stamp, and calls `reload()` only when one of them changed.
- **`boot`:** resolves the singleton and checks every source with `Source::parse`. Bad config fails at startup.

**`LaravelFetcher`** is public. It uses `laravel::http::client` with `.timeout(..)` and `stream()`, rejects early on `Content-Length` and stops once the body passes `max_bytes`. It requires a 2xx status and ignores the content type, because raw GitHub serves `text/plain`.

**`Indisposable`**: `#[derive(Debug, Clone, Default)]`, with `new()`, `with_mx()`, `.inspect_mx_records()`, `.message(m) -> Rule` and `From<Indisposable> for Rule`. It is not implicit, matching PHP.

1. A value that isn't a string, or isn't a valid email, gets `"The :attribute field must be a valid email address."` The email check reuses the framework's own rule: `Rules::new().field("value", [Rule::email()]).validate(..)` on a one-field map.
2. If the address is disposable, it gets `pub const MESSAGE = "Disposable email addresses are not allowed."` (the 2.x message that PHP's UPGRADING.md suggests).
3. A missing MX resolver becomes a 500 with a message that names the `mx` feature.
4. The docs recommend `#[validate(required, bail, email, Indisposable::new())]` so a bad address shows one message, not two.

**`disposable:update`** is a `#[command("disposable:update")]` function that takes `&mut Console`, `Inject<DisposableDomains>`, `Inject<FetcherHandle>` and `Section<DisposableDomainsConfig>`, and returns `laravel::Result<u8>`. It prints the same lines as PHP.

1. Parse the sources.
2. Run `domains.update(..)`. On error, print it and exit 1; the stored list is left untouched.
3. Write the list to the cache with `put(key, list, ttl)` and set the version stamp.
4. Print "Disposable domains list updated successfully."

If writing to the cache fails, the command warns and still exits 0, because the stored list did update.

The adapter also offers `pub async fn domains() -> laravel::Result<DisposableDomains>` as a facade-like helper, and re-exports the core's public types by name. It does not re-export the core crate itself.

## 4. Divergences from PHP to document

1. **Splitting at the last `@`.** `"a@b"@x.com` gives `x.com`; PHP's `explode` gives `b"@x.com`. A bare domain passed to `is_disposable` still returns `false`, as in PHP; use `is_disposable_domain` for domains.
2. **Normalisation.** IDNA and punycode conversion, case and one trailing dot are handled the same way for list entries, the whitelist, the blacklist, inputs and MX hosts.
3. **The whitelist always wins.** A whitelisted `sub.x.com` is allowed even when `x.com` is listed and `include_subdomains` is on. PHP would still match it through `x.com`.
4. **New features:** the blacklist, `is_disposable_domain`, `min_domains`, fetch limits and reloading through ticks.
5. **MX checks.** They are async and only run when the domain isn't already listed. The cache is bounded with a TTL; PHP's `$mxCache` grows forever. DNS errors are not cached.
6. **The cache holds the unfiltered list,** so changing the whitelist no longer needs a cache flush. The bundled list is never cached; it would add 2.5 MB per write and every instance already has it. The TTL is 30 days because the cache API has no "forever"; when it expires, loading falls back to the storage file. Very large values may exceed some stores' item limits (for example 1 MB on memcached).
7. **Fetching is strict.** Sources must be `https://` or `file:///`, so there are no `php://` wrappers or local reads by accident. Responses must be an array of strings, under a size limit and a timeout.
8. **`update` is all-or-nothing and the write is atomic.** PHP calls `file_put_contents` directly and doesn't create the directory.
9. **Updates reach a running server through ticks.** In PHP every request re-reads the list. In Rust the command runs in its own process, so a running server picks up the change through the reload tick or a restart.
10. **No `'indisposable:mx'` string rule.** The Rust equivalent is `Indisposable::with_mx()`. The default message is built in, since PHP 3 relies on a translation key.

**One finding for you (I am read-only and did not file it):** `laravel_http::validation::valid_email` is public, but `laravel::validation` doesn't re-export it, so packages have to go through `Rules`/`Rule::email()` to check an address. Per AGENTS.md, this is worth a searched, generic issue on `laravel/rust-framework`. `hickory-resolver` is the only dependency not already in the `laravel-rust` tree; everything else listed in §1 is already pulled in.
