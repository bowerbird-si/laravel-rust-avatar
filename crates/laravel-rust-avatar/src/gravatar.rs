//! Optional Gravatar lookup before rendering initials.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use laravel::cache::CacheManager;
use laravel::context::Context;
use laravel::http::client::{self, Client};
use laravel::time::ExactDuration;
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
    client: Client,
    timeout: Duration,
    options: Options,
    positive_ttl: Duration,
    negative_ttl: Duration,
    #[cfg(test)]
    test_probe_url: Option<String>,
}

impl GravatarLookup {
    pub(crate) fn new(settings: &AvatarSettings, config: &GravatarConfig) -> Option<Self> {
        let group = settings.gravatar_group.clone();
        let mut options = config.core().options(&group).ok()?;
        // Serve the confirmed image even when the group's URL settings normally force a default.
        options.force_default = false;

        // exists_url() uses the service's default group. Apply the selected group's settings there
        // so its host, rating, extension and size agree with the URL returned to the caller.
        let mut probe_config = config.clone();
        probe_config.secure = options.secure;
        probe_config.size = options.size;
        probe_config.force_extension = options.force_extension;
        probe_config.maximum_rating = options.maximum_rating;
        let service = Gravatar::from_config(&probe_config);
        let timeout = service.timeout().duration();
        Some(Self {
            group,
            service,
            client: probe_client(Arc::new(PublicIpResolver::system())),
            timeout,
            options,
            positive_ttl: Duration::from_secs(settings.gravatar_positive_ttl),
            negative_ttl: Duration::from_secs(settings.gravatar_negative_ttl),
            #[cfg(test)]
            test_probe_url: None,
        })
    }

    fn ttl(&self, found: bool) -> Duration {
        if found {
            self.positive_ttl
        } else {
            self.negative_ttl
        }
    }

    fn caching_enabled(&self) -> bool {
        !self.positive_ttl.is_zero() || !self.negative_ttl.is_zero()
    }

    fn cache_key(&self, probe_url: &str) -> String {
        // The probe URL contains the dependency's SHA-256 email hash and effective probe settings.
        let mut hash = Sha256::new();
        hash.update(self.group.as_bytes());
        hash.update([0]);
        hash.update(probe_url.as_bytes());
        format!("avatar:gravatar:exists:v1:{}", hex(&hash.finalize()))
    }

    async fn probe(&self, probe_url: &str) -> Option<bool> {
        #[cfg(test)]
        let target = self.test_probe_url.as_deref().unwrap_or(probe_url);
        #[cfg(not(test))]
        let target = probe_url;

        let response = self
            .client
            .head(target)
            .timeout(ExactDuration::from(self.timeout))
            .await
            .ok()?;
        laravel_rust_gravatar::core::exists_from_status(response.status().as_u16())
    }
}

fn probe_client(resolver: Arc<dyn client::reqwest::dns::Resolve>) -> Client {
    Client::new().configure_transport(move |transport| {
        transport
            .no_proxy()
            .redirect(client::reqwest::redirect::Policy::none())
            .retry(client::reqwest::retry::never())
            .dns_resolver(Arc::clone(&resolver))
    })
}

type AddrLookup = Arc<dyn Fn(&str) -> io::Result<Vec<SocketAddr>> + Send + Sync>;

struct PublicIpResolver {
    lookup: AddrLookup,
}

impl PublicIpResolver {
    fn system() -> Self {
        Self {
            lookup: Arc::new(|host| (host, 0).to_socket_addrs().map(|addrs| addrs.collect::<Vec<_>>())),
        }
    }

    #[cfg(test)]
    fn with_lookup(lookup: AddrLookup) -> Self {
        Self { lookup }
    }
}

impl client::reqwest::dns::Resolve for PublicIpResolver {
    fn resolve(&self, name: client::reqwest::dns::Name) -> client::reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let lookup = Arc::clone(&self.lookup);
        Box::pin(async move {
            let addrs = laravel::task::spawn_blocking(move || lookup(&host))
                .await
                .map_err(|error| io::Error::other(format!("DNS lookup task failed: {error}")))??;
            let public = validate_public_addrs(addrs)?;
            let iter: client::reqwest::dns::Addrs = Box::new(public.into_iter());
            Ok(iter)
        })
    }
}

fn validate_public_addrs(addrs: Vec<SocketAddr>) -> io::Result<Vec<SocketAddr>> {
    if addrs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "DNS lookup returned no addresses",
        ));
    }
    if addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing non-public IP address for Gravatar probe",
        ));
    }
    Ok(addrs)
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let is_this_network = a == 0;
    let is_private = a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168);
    let is_shared = a == 100 && (64..=127).contains(&b);
    let is_loopback = a == 127;
    let is_link_local = a == 169 && b == 254;
    let is_ietf_protocol = a == 192 && b == 0 && c == 0;
    let is_documentation = (a == 192 && b == 0 && c == 2)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113);
    let is_benchmarking = a == 198 && (b == 18 || b == 19);
    let is_multicast_or_reserved = a >= 224;

    !(is_this_network
        || is_private
        || is_shared
        || is_loopback
        || is_link_local
        || is_ietf_protocol
        || is_documentation
        || is_benchmarking
        || is_multicast_or_reserved)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg = ip.segments();
    // Well-known NAT64 prefix (64:ff9b::/96): validate the embedded IPv4 address.
    if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        let embedded = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_public_ipv4(embedded);
    }
    // Allow only IANA Global Unicast space (2000::/3), excluding special-purpose allocations.
    if (seg[0] & 0xe000) != 0x2000 {
        return false;
    }
    // 6to4 (2002::/16): validate the embedded IPv4 address.
    if seg[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            (seg[1] & 0xff) as u8,
            (seg[2] >> 8) as u8,
            (seg[2] & 0xff) as u8,
        );
        return is_public_ipv4(embedded);
    }
    // IETF protocol assignments (2001::/23), including Teredo, benchmarking, ORCHID(v2),
    // and documentation (2001:db8::/32).
    if seg[0] == 0x2001 && (seg[1] < 0x0200 || seg[1] == 0x0db8) {
        return false;
    }
    // RFC 9637 documentation prefix (3fff::/20).
    if seg[0] == 0x3fff && seg[1] < 0x1000 {
        return false;
    }
    true
}

impl AvatarManager {
    /// Looks up a Gravatar image or renders the name as initials SVG.
    ///
    /// The manager registered by [`AvatarServiceProvider`](crate::AvatarServiceProvider) uses
    /// the configured Gravatar group and Laravel cache store. An invalid email, an unknown group,
    /// a cache store error when caching is enabled, or an unsuccessful probe yields local SVG, as
    /// does a confirmed miss. PHP equivalents are `Gravatar::exists($email)` and
    /// `Avatar::create($name)->toSvg()`.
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
        // The outgoing Laravel HTTP client requires an application context.
        Context::current()?;
        let url = lookup.options.url(email).ok()?;
        let probe_url = lookup.service.exists_url(email).ok()?;

        let repository = if lookup.caching_enabled() {
            let cache = laravel::resolve::<CacheManager>().await.ok()?;
            let store = match self.cache_store_name() {
                Some(name) => cache.store(name).ok()?,
                None => cache.default_store().ok()?,
            };
            Some(store)
        } else {
            None
        };
        let key = lookup.cache_key(probe_url.as_str());
        if let Some(repository) = &repository {
            let cached = repository.get::<bool>(&key).await.ok()?;
            if let Some(found) = cached
                && !lookup.ttl(found).is_zero()
            {
                return found.then(|| url.into_string());
            }
        }

        let found = lookup.probe(probe_url.as_str()).await?;
        let ttl = lookup.ttl(found);
        if let Some(repository) = &repository
            && !ttl.is_zero()
        {
            repository.put(&key, &found, ttl).await.ok()?;
        }
        found.then(|| url.into_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unit tests fail on invalid setup")]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use laravel::Application;
    use laravel::config::Env;

    use super::*;
    use crate::AvatarServiceProvider;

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

    #[test]
    fn public_ip_filter_rejects_non_public_addresses_and_accepts_public_ones() {
        let rejected = [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::127.0.0.1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::127.0.0.1",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:2::1",
            "2001:db8::1",
            "2002:7f00:0001::1",
            "3fff::1",
            "3fff:0fff::1",
            "4000::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ];
        for addr in rejected {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(!is_public_ip(ip), "expected {addr} to be rejected");
        }

        let accepted = [
            "192.0.73.2",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "::ffff:192.0.73.2",
            "64:ff9b::192.0.73.2",
        ];
        for addr in accepted {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(is_public_ip(ip), "expected {addr} to be accepted");
        }

        // Mixed public + private answers fail closed.
        let mixed = vec![
            SocketAddr::new("192.0.73.2".parse().unwrap(), 443),
            SocketAddr::new("127.0.0.1".parse().unwrap(), 443),
        ];
        assert!(validate_public_addrs(mixed).is_err());
        assert!(validate_public_addrs(Vec::new()).is_err());
    }

    #[tokio::test]
    async fn ssrf_non_public_dns_refusal_falls_back_without_connecting_or_caching() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::clone(&connections);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                if listener.accept().is_ok() {
                    accepted.fetch_add(1, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });

        let app = Application::configure()
            .replace_env(Env::default())
            .with_providers(|providers| {
                providers.add(AvatarServiceProvider::new());
            })
            .create();

        let dns_lookups = Arc::new(AtomicUsize::new(0));
        let dns_lookups_inner = Arc::clone(&dns_lookups);
        app.scope(async || {
            let mut manager = (*app.resolve::<AvatarManager>().await).clone();
            let lookup = manager.gravatar.as_mut().unwrap();
            lookup.client = probe_client(Arc::new(PublicIpResolver::with_lookup(Arc::new(move |_| {
                dns_lookups_inner.fetch_add(1, Ordering::Relaxed);
                Ok(vec![addr])
            }))));
            lookup.test_probe_url = Some(format!("http://secure.gravatar.com:{}/avatar/test", addr.port()));

            let first = manager
                .resolve_gravatar_or_svg("jane@example.com", "Jane Doe")
                .await
                .unwrap();
            assert!(matches!(first, ResolvedAvatar::LocalSvg(_)));
            assert_eq!(dns_lookups.load(Ordering::Relaxed), 1);
            assert_eq!(connections.load(Ordering::Relaxed), 0);

            // Refusal was not cached: once the probe succeeds, the next call retries and hits.
            let http = client::fake().with("*", 200).prevent_stray_requests();
            let second = manager
                .resolve_gravatar_or_svg("jane@example.com", "Jane Doe")
                .await
                .unwrap();
            assert!(matches!(second, ResolvedAvatar::GravatarUrl(_)));
            http.assert_sent_count(1);
        })
        .await;

        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
    }

    #[tokio::test]
    async fn real_transport_timeout_falls_back_and_is_not_cached() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_count = Arc::clone(&accepted);
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                accepted_count.fetch_add(1, Ordering::Relaxed);
                // Hold the socket open up to 500 ms (or until released early after timeout), then
                // write 200 OK so removing the 40 ms probe timeout would succeed and fail the test.
                let _ = release_rx.recv_timeout(Duration::from_millis(500));
                let _ = io::Write::write_all(
                    &mut stream,
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });

        let app = Application::configure()
            .replace_env(Env::default())
            .with_providers(|providers| {
                providers.add(AvatarServiceProvider::new());
            })
            .create();

        app.scope(async || {
            let mut manager = (*app.resolve::<AvatarManager>().await).clone();
            let lookup = manager.gravatar.as_mut().unwrap();
            // Bypass the public-IP filter only for this loopback timeout test.
            lookup.client = Client::new().configure_transport(|transport| {
                transport
                    .no_proxy()
                    .redirect(client::reqwest::redirect::Policy::none())
                    .retry(client::reqwest::retry::never())
            });
            lookup.timeout = Duration::from_millis(40);
            lookup.test_probe_url = Some(format!("http://{addr}/avatar/test"));

            let first = manager
                .resolve_gravatar_or_svg("jane@example.com", "Jane Doe")
                .await
                .unwrap();
            assert!(matches!(first, ResolvedAvatar::LocalSvg(_)));
            assert_eq!(accepted.load(Ordering::Relaxed), 1);
            let _ = release_tx.send(());

            // Timeout was not cached: the next call retries and receives the 200 response.
            let http = client::fake().with("*", 200).prevent_stray_requests();
            let second = manager
                .resolve_gravatar_or_svg("jane@example.com", "Jane Doe")
                .await
                .unwrap();
            assert!(matches!(second, ResolvedAvatar::GravatarUrl(_)));
            http.assert_sent_count(1);
        })
        .await;

        let _ = server.join();
    }
}
