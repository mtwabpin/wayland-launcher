//! The web, for plugins: https only, only the hosts the user agreed to, never a computer in the home network. Without anything of the
//! user's: no cookies, passwords or proxy settings.
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::TlsConfig;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use url::Url;

/// The longest answer, unpacked.
pub const LIMIT: usize = 4 << 20;
const REDIRECTS: usize = 5;

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    /// Names in small letters.
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

pub struct Http {
    agent: ureq::Agent,
    /// Stands in for the internet: every name leads to this address, and http is fine.
    #[cfg(feature = "testing")]
    server: Option<SocketAddr>,
}

/// Looks up a name and keeps only public addresses. ureq then connects to these very addresses, so a name that points somewhere else
/// a moment later gains nothing.
#[derive(Debug)]
struct Public {
    lookup: Lookup,
}

#[derive(Debug)]
enum Lookup {
    System(DefaultResolver),
    #[cfg(feature = "testing")]
    Server(SocketAddr),
    #[cfg(feature = "testing")]
    Fixed(Vec<SocketAddr>),
}

impl Resolver for Public {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all: Vec<SocketAddr> = match &self.lookup {
            Lookup::System(s) => s.resolve(uri, config, timeout)?.iter().copied().collect(),
            #[cfg(feature = "testing")]
            Lookup::Server(a) => {
                let mut one = self.empty();
                one.push(*a);
                return Ok(one);
            }
            #[cfg(feature = "testing")]
            Lookup::Fixed(a) => a.clone(),
        };
        let mut public = self.empty();
        all.iter().filter(|a| is_public(a.ip())).take(16).for_each(|a| public.push(*a));
        if public.is_empty() {
            let why = format!("not allowed: {} is an address in the local network", uri.host().unwrap_or_default());
            return Err(ureq::Error::Io(std::io::Error::other(why)));
        }
        Ok(public)
    }
}

/// An address on the internet that belongs to somebody, by the lists of special addresses at IANA.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public4(ip),
        IpAddr::V6(ip) => public6(ip),
    }
}

fn public4(ip: Ipv4Addr) -> bool {
    let n = u32::from(ip);
    let within = |net: [u8; 4], bits: u32| (n ^ u32::from_be_bytes(net)) >> (32 - bits) == 0;
    ![
        ([0, 0, 0, 0], 8), ([10, 0, 0, 0], 8), ([100, 64, 0, 0], 10), ([127, 0, 0, 0], 8), ([169, 254, 0, 0], 16),
        ([172, 16, 0, 0], 12), ([192, 0, 0, 0], 24), ([192, 0, 2, 0], 24), ([192, 88, 99, 0], 24), ([192, 168, 0, 0], 16),
        ([198, 18, 0, 0], 15), ([198, 51, 100, 0], 24), ([203, 0, 113, 0], 24), ([224, 0, 0, 0], 3),
    ]
    .into_iter()
    .any(|(net, bits)| within(net, bits))
}

fn public6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // An IPv4 address behind the usual translator of IPv6-only networks.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return public4(Ipv4Addr::from(((s[6] as u32) << 16) | s[7] as u32));
    }
    // 2000::/3 is all that is given out. Not in it: protocols and Teredo, documentation, 6to4.
    s[0] & 0xe000 == 0x2000
        && !(s[0] == 0x2001 && s[1] < 0x200)
        && !(s[0] == 0x2001 && s[1] == 0xdb8)
        && s[0] != 0x2002
        && !(s[0] == 0x3fff && s[1] < 0x1000)
}

fn host_allowed(rules: &[String], host: &str) -> bool {
    rules.iter().any(|r| match r.strip_prefix('*') {
        Some(end) => host.len() > end.len() && host.ends_with(end),
        None => host == r,
    })
}

/// Set by the launcher or the connection, never by a plugin.
fn header_allowed(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ours = [
        "host", "connection", "content-length", "transfer-encoding", "te", "trailer", "upgrade", "expect", "keep-alive", "accept-encoding",
        "user-agent", "via", "forwarded",
    ];
    !ours.contains(&name.as_str()) && !name.starts_with("proxy-") && !name.starts_with("sec-")
}

fn agent(lookup: Lookup, https_only: bool) -> ureq::Agent {
    // Marked as deprecated because it lacks keys that hold against quantum computers. The alternative is a large C library to build.
    #[allow(deprecated)]
    static CRYPTO: LazyLock<Arc<rustls::crypto::CryptoProvider>> = LazyLock::new(|| Arc::new(rustls::crypto::ring::default_provider()));
    let tls = TlsConfig::builder().unversioned_rustls_crypto_provider(CRYPTO.clone()).build();
    let config = Config::builder()
        .https_only(https_only)
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0) // Each step is checked here.
        .max_redirects_will_error(false)
        .proxy(None)
        .user_agent(concat!("launcher/", env!("CARGO_PKG_VERSION")))
        .max_response_header_size(64 * 1024)
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), Public { lookup })
}

impl Default for Http {
    fn default() -> Http {
        Http {
            agent: agent(Lookup::System(DefaultResolver::default()), true),
            #[cfg(feature = "testing")]
            server: None,
        }
    }
}

impl Http {
    #[cfg(feature = "testing")]
    pub fn with_server(server: SocketAddr) -> Http {
        Http { agent: agent(Lookup::Server(server), false), server: Some(server) }
    }
    /// Names lead to these addresses, which are checked like any other.
    #[cfg(feature = "testing")]
    pub fn with_addresses(addresses: Vec<SocketAddr>) -> Http {
        Http { agent: agent(Lookup::Fixed(addresses), false), server: None }
    }

    fn schemes(&self) -> &[&str] {
        #[cfg(feature = "testing")]
        if self.server.is_some() {
            return &["https", "http"];
        }
        &["https"]
    }

    fn check(&self, url: &Url, rules: &[String]) -> Result<(), String> {
        if !self.schemes().contains(&url.scheme()) {
            return Err(format!("not allowed: {}: is not https:", url.scheme()));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("not allowed: a name or password in the address".into());
        }
        if url.port().is_some() {
            return Err("not allowed: a port in the address".into());
        }
        match url.host() {
            Some(url::Host::Domain(host)) if host_allowed(rules, host) => Ok(()),
            Some(host) => Err(format!("not allowed: {host} isn't among the hosts in plugin.toml ({})", rules.join(", "))),
            None => Err("the address has no host".into()),
        }
    }

    /// Ask one question. Blocks for `timeout` at most, redirects included.
    pub fn fetch(&self, rules: &[String], r: &Request) -> Result<Answer, String> {
        let end = Instant::now() + r.timeout;
        let mut url = Url::parse(&r.url).map_err(|e| format!("{}: {e}", r.url))?;
        let mut method = r.method.to_ascii_uppercase();
        if !["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
            return Err(format!("there is no method {method}"));
        }
        let mut body = r.body.clone();
        let mut headers = r.headers.clone();
        if let Some((bad, _)) = headers.iter().find(|(n, _)| !header_allowed(n)) {
            return Err(format!("not allowed: the header {bad}"));
        }
        for _ in 0..=REDIRECTS {
            self.check(&url, rules)?;
            url.set_fragment(None);
            let answer = self.one(&url, &method, &headers, body.as_deref(), end)?;
            let next = answer.headers.get("location").filter(|_| [301, 302, 303, 307, 308].contains(&answer.status));
            let Some(next) = next else { return Ok(answer) };
            let next = url.join(next).map_err(|e| format!("{next}: {e}"))?;
            if next.host() != url.host() {
                headers.clear(); // A key for one host is not for another.
            }
            if answer.status == 303 || (answer.status < 303 && method == "POST") {
                (method, body) = (if method == "HEAD" { "HEAD" } else { "GET" }.into(), None);
                headers.retain(|(n, _)| !n.to_ascii_lowercase().starts_with("content-"));
            }
            url = next;
        }
        Err(format!("{}: too many redirects", r.url))
    }

    fn one(&self, url: &Url, method: &str, headers: &[(String, String)], body: Option<&[u8]>, end: Instant) -> Result<Answer, String> {
        let host = url.host_str().unwrap_or_default();
        let failed = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => format!("{host} didn't answer in time"),
            ureq::Error::HostNotFound => format!("{host} wasn't found. Is there an internet connection?"),
            ureq::Error::Io(e) => format!("{host}: {e}"),
            e => format!("{host}: {e}"),
        };
        let uri: Uri = url.as_str().parse().map_err(|e| format!("{url}: {e}"))?;
        // Two readers of addresses have to agree on the host, or the check would be worth nothing.
        if uri.host() != Some(host) {
            return Err(format!("not allowed: {url}"));
        }
        let mut request = ureq::http::Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(failed(ureq::Error::Timeout(ureq::Timeout::Global)));
        }
        fn run(
            agent: &ureq::Agent, request: ureq::http::Result<ureq::http::Request<impl ureq::AsSendBody>>, left: Duration,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            agent.run(agent.configure_request(request?).timeout_global(Some(left)).build())
        }
        let answer = match body {
            Some(b) => run(&self.agent, request.body(b), left),
            None => run(&self.agent, request.body(()), left),
        };
        let mut answer = answer.map_err(failed)?;
        let mut names = BTreeMap::<String, String>::new();
        for (name, value) in answer.headers() {
            let value = String::from_utf8_lossy(value.as_bytes());
            names.entry(name.as_str().to_ascii_lowercase()).and_modify(|v| *v += &format!(", {value}")).or_insert(value.into());
        }
        let status = answer.status().as_u16();
        let mut data = Vec::new();
        let reader = answer.body_mut().with_config().limit(LIMIT as u64 * 2).reader();
        std::io::Read::read_to_end(&mut std::io::Read::take(reader, LIMIT as u64 + 1), &mut data).map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut || end <= Instant::now() { format!("{host} didn't answer in time") } else { format!("{host}: {e}") }
        })?;
        if data.len() > LIMIT {
            return Err(format!("{host} sent more than {} MB", LIMIT >> 20));
        }
        let body = String::from_utf8(data).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(Answer { status, headers: names, body })
    }
}

/// Can this be handed to the browser? Other schemes start other programs.
pub fn check_link(link: &str) -> Result<String, String> {
    let url = Url::parse(link).map_err(|e| format!("{link}: {e}"))?;
    match url.scheme() {
        "https" | "http" if url.host().is_some() && link.len() <= 4000 => Ok(url.into()),
        _ => Err(format!("not allowed: only http and https links can be opened, not {}", launcher_core::entry::clean(link))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for ip in ["1.1.1.1", "8.8.8.8", "172.32.0.1", "100.128.0.1", "2606:4700::1111", "2a00:1450::1", "64:ff9b::808:808"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0", "127.0.0.1", "127.8.9.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "100.64.0.1",
            "224.0.0.1", "255.255.255.255", "240.0.0.1", "192.0.0.1", "198.18.0.1", "::", "::1", "::ffff:127.0.0.1", "::ffff:1.1.1.1", "::1.1.1.1",
            "fe80::1", "fc00::1", "fd12::1", "ff02::1", "64:ff9b::7f00:1", "64:ff9b::c0a8:101", "64:ff9b:1::1", "2002:7f00:1::", "2001::1",
            "2001:db8::1", "3fff::1", "5f00::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn which_addresses_are_allowed() {
        let rules = ["api.example.org".to_string(), "*.example.net".to_string()];
        let http = Http::default();
        let check = |u: &str| Url::parse(u).map_err(|e| e.to_string()).and_then(|u| http.check(&u, &rules));
        for good in ["https://api.example.org/x?y", "https://API.example.org", "https://a.example.net", "https://a.b.example.net/", "https://api.example.org:443/"] {
            check(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        for bad in [
            "http://api.example.org", "ftp://api.example.org", "file:///etc/hostname", "https://example.org", "https://example.net",
            "https://xexample.net", "https://api.example.org.evil.example", "https://evil.example/api.example.org", "https://api.example.org@evil.example",
            "https://user@api.example.org", "https://user:pw@api.example.org", "https://api.example.org:8080", "https://127.0.0.1", "https://[::1]",
            "https://2130706433", "https://evil.example#api.example.org", "https://evil.example\\@api.example.org", "https://api.example.org.", "nonsense",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
        assert!(header_allowed("X-Key") && !header_allowed("HOST") && !header_allowed("Proxy-Authorization"));
        assert!(check_link("https://example.org/a b").is_ok());
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "/usr/bin/true", "steam://run/1", "-x", "https:"] {
            assert!(check_link(bad).is_err(), "{bad}");
        }
    }

    /// The names all lead home, whatever they are called.
    #[test]
    fn a_name_that_points_home() {
        let home = ["127.0.0.1:80", "[::1]:80", "192.168.1.1:80", "169.254.169.254:80"].map(|a| a.parse().unwrap()).to_vec();
        let http = Http::with_addresses(home);
        let r = Request { method: "GET".into(), url: "https://api.example.org/".into(), timeout: Duration::from_secs(2), ..Request::default() };
        let e = http.fetch(&["api.example.org".into()], &r).unwrap_err();
        assert!(e.contains("local network"), "{e}");
    }
}
