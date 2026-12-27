//! The web, for all parts of the launcher: https only, only the hosts that the caller names, never a computer in the home network. Without
//! anything of the user's: no cookies, passwords or proxy settings.
mod web;

use launcher_core::NAME;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};
use ureq_proto::http::{self, Uri, header};
use url::Url;

/// The longest answer, unless the request allows more.
pub const LIMIT: usize = 4 << 20;
/// No request can allow more than this.
pub const MOST: usize = 16 << 20;
const REDIRECTS: usize = 5;

#[derive(Clone, Default)]
pub struct Request {
    pub plugin: String,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
    /// The longest answer in bytes. 0: `LIMIT`. Never more than `MOST`.
    pub limit: usize,
}

/// Without what may be a key or private: the headers, the body, and the address after the host.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let url = Url::parse(&self.url).ok();
        let host = url.as_ref().and_then(|u| u.host_str()).unwrap_or("no host");
        let (plugin, method, body) = (&self.plugin, &self.method, self.body.as_ref().map_or(0, Vec::len));
        write!(f, "Request({plugin}: {method} {host}, {} headers, {body} bytes)", self.headers.len())
    }
}

#[derive(Debug)]
pub struct Answer<Body = String> {
    pub status: u16,
    /// Names in small letters.
    pub headers: BTreeMap<String, String>,
    pub body: Body,
}

#[derive(Clone, Default)]
pub struct Http {
    /// Stands in for the internet: every name leads to this address, and http is fine.
    #[cfg(feature = "testing")]
    server: Option<SocketAddr>,
    /// Names lead to these addresses, which are checked like any other.
    #[cfg(feature = "testing")]
    addresses: Vec<SocketAddr>,
}

/// An address on the internet that belongs to somebody, by the lists of special addresses at IANA.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public4(ip),
        IpAddr::V6(ip) => public6(ip),
    }
}

#[rustfmt::skip]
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

impl Http {
    #[cfg(feature = "testing")]
    pub fn with_server(server: SocketAddr) -> Http {
        Http { server: Some(server), ..Http::default() }
    }
    #[cfg(feature = "testing")]
    pub fn with_addresses(addresses: Vec<SocketAddr>) -> Http {
        Http { addresses, ..Http::default() }
    }

    /// Where to connect to. The connection goes to these very addresses, so a name that leads somewhere else a moment later gains
    /// nothing.
    fn look_up(&self, host: &str, plugin: &str, end: Instant) -> Result<Vec<SocketAddr>, String> {
        #[cfg(feature = "testing")]
        if let Some(server) = self.server {
            return Ok(vec![server]);
        }
        #[cfg(feature = "testing")]
        let fixed = Some(self.addresses.clone()).filter(|a| !a.is_empty());
        #[cfg(not(feature = "testing"))]
        let fixed = None;
        let mut all = fixed.map_or_else(|| web::look_up(host, 443, plugin, end), Ok).map_err(|e| match e.kind() {
            ErrorKind::TimedOut => format!("{host} didn't answer in time"),
            _ => format!("{host} wasn't found. Is there an internet connection?"),
        })?;
        all.retain(|a| is_public(a.ip()));
        if all.is_empty() { Err(format!("not allowed: {host} is an address in the local network")) } else { Ok(all) }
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
            Some(host @ (url::Host::Ipv4(_) | url::Host::Ipv6(_))) => {
                Err(format!("not allowed: {host} is a number and not a name. Computers in your own network can't be reached"))
            }
            Some(host) => Err(format!("not allowed: {host} isn't among the hosts that may be asked ({})", rules.join(", "))),
            None => Err("the address has no host".into()),
        }
    }

    /// Ask one question. Blocks for `timeout` at most, redirects included. An error names the host and never the address: there may be a key in it.
    pub fn fetch(&self, rules: &[String], r: &Request) -> Result<Answer, String> {
        let Answer { status, headers, body } = self.fetch_bytes(rules, r)?;
        let body = String::from_utf8(body).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(Answer { status, headers, body })
    }

    /// The same for what isn't text, such as a picture.
    pub fn fetch_bytes(&self, rules: &[String], r: &Request) -> Result<Answer<Vec<u8>>, String> {
        self.fetch_seen(rules, r, &mut vec![])
    }

    /// The same, and `seen` gets the name of every host that was asked on the way, also when there is no answer in the end. As in the rules: in small
    /// letters, in punycode, and without the dot that a name can have at its end.
    pub fn fetch_seen(&self, rules: &[String], r: &Request, seen: &mut Vec<String>) -> Result<Answer<Vec<u8>>, String> {
        let end = Instant::now() + r.timeout;
        let mut url = Url::parse(&r.url).map_err(|e| format!("this isn't an address: {e}"))?;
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
            seen.push(url.host_str().unwrap_or_default().trim_end_matches('.').into());
            let answer = self.one(r, &url, &method, &headers, body.as_deref(), end)?;
            let next = answer.headers.get("location").filter(|_| [301, 302, 303, 307, 308].contains(&answer.status));
            let Some(next) = next else { return Ok(answer) };
            let next = url
                .join(next)
                .map_err(|e| format!("{} sends to something that isn't an address: {e}", url.host_str().unwrap_or_default()))?;
            if next.host() != url.host() {
                headers.clear(); // A key for one host is not for another.
            }
            if answer.status == 303 || (answer.status < 303 && method == "POST") {
                (method, body) = (if method == "HEAD" { "HEAD" } else { "GET" }.into(), None);
                headers.retain(|(n, _)| !n.to_ascii_lowercase().starts_with("content-"));
            }
            url = next;
        }
        Err(format!("{}: too many redirects", url.host_str().unwrap_or_default()))
    }

    fn one(
        &self,
        r: &Request,
        url: &Url,
        method: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        end: Instant,
    ) -> Result<Answer<Vec<u8>>, String> {
        let host = url.host_str().unwrap_or_default();
        let uri: Uri = url.as_str().parse().map_err(|e| format!("{host}: {e}"))?;
        // Two readers of addresses have to agree on the host, or the check would be worth nothing.
        if uri.host() != Some(host) {
            return Err(format!("not allowed: the host of this address isn't clear ({host})"));
        }
        let body = body.unwrap_or_default();
        if !body.is_empty() && matches!(method, "GET" | "HEAD") {
            return Err(format!("{method} has no body. Use POST"));
        }
        let mut request = http::Request::builder()
            .method(method)
            .uri(uri)
            .header(header::USER_AGENT, format!("{NAME}/{}", env!("CARGO_PKG_VERSION")))
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::CONNECTION, "close");
        if !matches!(method, "GET" | "HEAD") {
            request = request.header(header::CONTENT_LENGTH, body.len());
        }
        if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("accept")) {
            request = request.header(header::ACCEPT, "*/*");
        }
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let request = request.body(()).map_err(|e| format!("{host}: {e}"))?;
        let addresses = self.look_up(host, &r.plugin, end)?;
        #[cfg(feature = "testing")]
        let plain = self.server.is_some();
        #[cfg(not(feature = "testing"))]
        let plain = false;
        let secure = (url.scheme() == "https" && !plain).then_some(host);
        let limit = if r.limit == 0 { LIMIT } else { r.limit.min(MOST) };
        let answer = web::ask(&addresses, secure, request, body, limit, end).map_err(|e| match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => format!("{host} didn't answer in time"),
            ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable | ErrorKind::NetworkDown => {
                format!("{host} can't be reached. Is there an internet connection?")
            }
            _ => format!("{host}: {e}"),
        })?;
        if answer.body.len() > limit {
            return Err(format!("{host} sent more than {} MB", limit >> 20));
        }
        let mut names = BTreeMap::<String, String>::new();
        for (name, value) in &answer.headers {
            let value = String::from_utf8_lossy(value.as_bytes());
            names.entry(name.as_str().into()).and_modify(|v| *v += &format!(", {value}")).or_insert(value.into());
        }
        if names.get("content-encoding").is_some_and(|e| e != "identity") && !answer.body.is_empty() {
            return Err(format!("{host} sent a compressed answer, which wasn't asked for"));
        }
        Ok(Answer { status: answer.status, headers: names, body: answer.body })
    }
}

/// The address with these after the question mark, so that no plugin has to know how a space or an & is written there.
pub fn with_query(url: &str, query: &BTreeMap<String, String>) -> Result<String, String> {
    if query.is_empty() {
        return Ok(url.into());
    }
    let mut url = Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
    url.query_pairs_mut().extend_pairs(query);
    Ok(url.into())
}

/// Can this be handed to the browser? Other schemes start other programs.
pub fn check_link(link: &str) -> Result<String, String> {
    let url = Url::parse(link).map_err(|e| format!("{link}: {e}"))?;
    match url.scheme() {
        // `https://bank.example@other.example` looks like the bank and opens the other one. Links for people have no name of a user in them.
        "https" | "http" if !url.username().is_empty() || url.password().is_some() => {
            Err(format!("not allowed: this link has the name of a user in it and leads to {}", url.host_str().unwrap_or("another website")))
        }
        "https" | "http" if url.host().is_some() && link.len() <= 4000 => Ok(url.into()),
        _ => Err(format!("not allowed: only http and https links can be opened, not {}", launcher_core::entry::clean(link))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_in_a_message_holds_no_key() {
        let r = Request {
            plugin: "some".into(),
            method: "POST".into(),
            url: "https://user:made-up@api.example.org/made-up?key=made-up".into(),
            headers: vec![("authorization".into(), "Bearer made-up".into())],
            body: Some(b"made-up".into()),
            ..Request::default()
        };
        assert_eq!(format!("{r:?}"), "Request(some: POST api.example.org, 1 headers, 7 bytes)");
        assert_eq!(format!("{:?}", Request { url: "made-up".into(), ..r }), "Request(some: POST no host, 1 headers, 7 bytes)");
    }

    #[test]
    fn addresses() {
        for ip in ["1.1.1.1", "8.8.8.8", "172.32.0.1", "100.128.0.1", "2606:4700::1111", "2a00:1450::1", "64:ff9b::808:808"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0", "127.0.0.1", "127.8.9.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254",
            "100.64.0.1", "224.0.0.1", "255.255.255.255", "240.0.0.1", "192.0.0.1", "198.18.0.1", "::", "::1", "::ffff:127.0.0.1",
            "::ffff:1.1.1.1", "::1.1.1.1", "fe80::1", "fc00::1", "fd12::1", "ff02::1", "64:ff9b::7f00:1", "64:ff9b::c0a8:101",
            "64:ff9b:1::1", "2002:7f00:1::", "2001::1", "2001:db8::1", "3fff::1", "5f00::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    /// Also when the last one gives no answer, and one that must not be asked isn't among them.
    #[test]
    fn the_hosts_on_the_way() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let http = Http::with_server(listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let head: Vec<String> = BufReader::new(&stream).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let answer = match head[0].split(' ').nth(1).unwrap() {
                    "/good" => "302 Found\r\nLocation: http://B.Example.org./there",
                    "/bad" => "302 Found\r\nLocation: http://b.example.org/nothing",
                    "/there" => "200 OK",
                    _ => continue, // It hangs up.
                };
                let _ = write!(&stream, "HTTP/1.1 {answer}\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let ask = |path: &str, rules: &str| {
            let (url, timeout) = (format!("http://A.example.org/{path}"), std::time::Duration::from_secs(20));
            let request = Request { plugin: "x".into(), method: "GET".into(), url, headers: vec![], body: None, timeout, limit: 0 };
            let mut seen = vec![];
            (http.fetch_seen(&[rules.into()], &request, &mut seen).map(|a| a.status).ok(), seen.join(" "))
        };
        assert_eq!(ask("good", "*"), (Some(200), "a.example.org b.example.org".into()));
        assert_eq!(ask("bad", "*"), (None, "a.example.org b.example.org".into()));
        assert_eq!(ask("bad", "a.example.org"), (None, "a.example.org".into()));
    }

    #[test]
    fn which_addresses_are_allowed() {
        let rules = ["api.example.org".to_string(), "*.example.net".to_string()];
        let http = Http::default();
        let check = |u: &str| Url::parse(u).map_err(|e| e.to_string()).and_then(|u| http.check(&u, &rules));
        for good in [
            "https://api.example.org/x?y", "https://API.example.org", "https://a.example.net", "https://a.b.example.net/",
            "https://api.example.org:443/",
        ] {
            check(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        for bad in [
            "http://api.example.org", "ftp://api.example.org", "file:///etc/hostname", "https://example.org", "https://example.net",
            "https://xexample.net", "https://api.example.org.evil.example", "https://evil.example/api.example.org",
            "https://api.example.org@evil.example", "https://user@api.example.org", "https://user:pw@api.example.org",
            "https://api.example.org:8080", "https://127.0.0.1", "https://[::1]", "https://2130706433",
            "https://evil.example#api.example.org", "https://evil.example\\@api.example.org", "https://api.example.org.", "nonsense",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
        assert!(header_allowed("X-Key") && !header_allowed("HOST") && !header_allowed("Proxy-Authorization"));
        assert!(check_link("https://example.org/a b").is_ok() && check_link("https://example.org/@user?mail=a@example.net").is_ok());
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "/usr/bin/true", "steam://run/1", "-x", "https:"] {
            assert!(check_link(bad).is_err(), "{bad}");
        }
        for bad in ["https://bank.example@evil.example/", "https://bank.example:login@evil.example/", "http://:pw@evil.example"] {
            assert!(check_link(bad).unwrap_err().contains("leads to evil.example"), "{bad}");
        }
    }

    /// cargo test -p launcher-plugins -- --ignored
    #[test]
    #[ignore = "needs the internet"]
    fn certificates() {
        let get = |host: &str| {
            let r =
                Request { method: "GET".into(), url: format!("https://{host}/"), timeout: Duration::from_secs(20), ..Request::default() };
            Http::default().fetch(&[host.into()], &r)
        };
        let a = get("example.org").unwrap();
        assert!(a.status == 200 && a.body.contains("</html>"), "{a:?}");
        for bad in ["expired", "wrong.host", "self-signed", "untrusted-root"] {
            let e = get(&format!("{bad}.badssl.com")).unwrap_err();
            println!("{e}");
            assert!(e.contains("certificate"), "{e}");
        }
        assert!(get("no-such-name.example.org").unwrap_err().contains("wasn't found"));
    }

    /// The names all lead home, whatever they are called.
    #[test]
    fn a_name_that_points_home() {
        let home = ["127.0.0.1:80", "[::1]:80", "192.168.1.1:80", "169.254.169.254:80"].map(|a| a.parse().unwrap()).to_vec();
        let http = Http::with_addresses(home);
        let r =
            Request { method: "GET".into(), url: "https://api.example.org/".into(), timeout: Duration::from_secs(2), ..Request::default() };
        let e = http.fetch(&["api.example.org".into()], &r).unwrap_err();
        assert!(e.contains("local network"), "{e}");
    }
}
