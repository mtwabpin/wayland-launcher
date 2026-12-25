//! One question to one computer on the web: connect, ask, read the answer. Which computer and which question is decided in `http`.
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use ureq_proto::client::{Call, RecvResponseResult, SendRequestResult};
use ureq_proto::http::{HeaderMap, Request};

/// The longest headers, and the most that may wait without making sense.
const HEAD: usize = 64 << 10;
/// Names that are looked up for one plugin at the same time.
const LOOKUPS: usize = 8;

/// The addresses of a name. The system's own lookup can't be stopped, so it gets a thread and we stop waiting.
pub fn look_up(host: &str, port: u16, plugin: &str, end: Instant) -> Result<Vec<SocketAddr>> {
    let name = host.to_string();
    limited(plugin, end, move || (name.as_str(), port).to_socket_addrs().map(|a| a.take(16).collect()))
}
fn limited<T: Send + 'static>(plugin: &str, end: Instant, work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let lookup = Lookup::begin(plugin).ok_or(ErrorKind::TimedOut)?;
    let (tx, rx) = mpsc::channel();
    let work = move || {
        let found = work();
        drop(lookup);
        tx.send(found)
    };
    // Without room for another thread `work` is dropped here, and the lookup in it.
    std::thread::Builder::new().spawn(work).map_err(|_| ErrorKind::TimedOut)?;
    rx.recv_timeout(left(end)?).map_err(|_| Error::from(ErrorKind::TimedOut))?
}

/// The lookups that are under way, by plugin. Those that nobody waits for any more count too.
static RUNNING: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

/// One of them, of this plugin. It counts until it is dropped.
struct Lookup(String);

impl Lookup {
    /// None: this plugin has too many already.
    fn begin(plugin: &str) -> Option<Lookup> {
        let mut running = RUNNING.lock().unwrap();
        let mine = running.entry(plugin.into()).or_default();
        (*mine < LOOKUPS).then(|| {
            *mine += 1;
            Lookup(plugin.into())
        })
    }
}

impl Drop for Lookup {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap();
        let mine = running.entry(self.0.clone()).or_default();
        *mine -= 1;
        if *mine == 0 {
            running.remove(&self.0);
        }
    }
}

fn left(end: Instant) -> Result<Duration> {
    let left = end.saturating_duration_since(Instant::now());
    if left.is_zero() { Err(ErrorKind::TimedOut.into()) } else { Ok(left) }
}

/// Each read and write gets only the time that is left, so that a server can't stretch it byte by byte.
struct Timed(TcpStream, Instant);

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.0.set_read_timeout(Some(left(self.1)?))?;
        self.0.read(buffer)
    }
}
impl Write for Timed {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        self.0.set_write_timeout(Some(left(self.1)?))?;
        self.0.write(data)
    }
    fn flush(&mut self) -> Result<()> {
        self.0.flush()
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

fn connect(addresses: &[SocketAddr], secure: Option<&str>, end: Instant) -> Result<Box<dyn Stream>> {
    static TLS: LazyLock<Arc<ClientConfig>> = LazyLock::new(|| {
        // Marked as deprecated because it lacks keys that hold against quantum computers. The alternative is a large C library to build.
        #[allow(deprecated)]
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let versions = ClientConfig::builder_with_provider(crypto).with_safe_default_protocol_versions().expect("ring has them");
        Arc::new(versions.with_root_certificates(roots).with_no_client_auth())
    });
    let mut last = Error::from(ErrorKind::NotFound);
    for (i, address) in addresses.iter().enumerate() {
        // An address that doesn't answer leaves time for the others.
        let share = left(end)? / (addresses.len() - i) as u32;
        match TcpStream::connect_timeout(address, share) {
            Ok(tcp) => {
                tcp.set_nodelay(true)?;
                let tcp = Timed(tcp, end);
                let Some(host) = secure else { return Ok(Box::new(tcp)) };
                let name = ServerName::try_from(host.to_string()).map_err(Error::other)?;
                return Ok(Box::new(StreamOwned::new(ClientConnection::new(TLS.clone(), name).map_err(Error::other)?, tcp)));
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

pub struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    /// One byte more than the limit when there was more.
    pub body: Vec<u8>,
}

/// `secure`: the name that the certificate must have. None only in tests.
pub fn ask(
    addresses: &[SocketAddr],
    secure: Option<&str>,
    request: Request<()>,
    body: &[u8],
    limit: usize,
    end: Instant,
) -> Result<Answer> {
    let wrong = |e: ureq_proto::Error| Error::other(e.to_string());
    let mut call = Call::new(request).map_err(wrong)?;
    if !body.is_empty() && call.method() == "DELETE" {
        call.force_send_body();
    }
    let mut call = call.proceed();
    let mut stream = connect(addresses, secure, end)?;
    let mut out = vec![0; HEAD * 2];
    while !call.can_proceed() {
        let n = call.write(&mut out).map_err(wrong)?;
        stream.write_all(&out[..n])?;
    }
    let mut call = match call.proceed().map_err(wrong)? {
        Some(SendRequestResult::RecvResponse(c)) => c,
        Some(SendRequestResult::SendBody(mut c)) => {
            let mut rest = body;
            while !c.can_proceed() {
                let (used, n) = c.write(rest, &mut out).map_err(wrong)?;
                rest = &rest[used..];
                stream.write_all(&out[..n])?;
            }
            c.proceed().ok_or(ErrorKind::InvalidData)?
        }
        _ => return Err(ErrorKind::InvalidData.into()), // We never ask first whether the server wants the body.
    };
    stream.flush()?;

    // What arrived and wasn't understood yet.
    let mut data: Vec<u8> = vec![];
    let mut chunk = vec![0; 16 << 10];
    let mut more = |data: &mut Vec<u8>| -> Result<bool> {
        let n = match stream.read(&mut chunk) {
            Err(e) if e.kind() == ErrorKind::Interrupted => return Ok(true),
            n => n?,
        };
        data.extend_from_slice(&chunk[..n]);
        Ok(n > 0)
    };
    let response = loop {
        let (used, response) = call.try_response(&data, false).map_err(wrong)?;
        data.drain(..used);
        if let Some(r) = response {
            break r;
        }
        if data.len() > HEAD {
            return Err(Error::other("the answer has too many headers"));
        }
        // Something like “103 Early Hints” may be followed by the answer itself.
        if used == 0 && !more(&mut data)? {
            return Err(Error::other("the connection closed before there was an answer"));
        }
    };
    let mut answer = Answer { status: response.status().as_u16(), headers: response.headers().clone(), body: vec![] };
    let Some(RecvResponseResult::RecvBody(mut call)) = call.proceed() else { return Ok(answer) };
    loop {
        let (used, n) = call.read(&data, &mut out).map_err(wrong)?;
        data.drain(..used);
        answer.body.extend_from_slice(&out[..n]);
        if answer.body.len() > limit {
            answer.body.truncate(limit + 1);
            return Ok(answer);
        }
        // `can_proceed` is also true for a body that lasts until the connection closes.
        let ended = call.can_proceed() && call.body_mode() != ureq_proto::BodyMode::CloseDelimited;
        if ended {
            return Ok(answer);
        }
        if used == 0 && n == 0 {
            if data.len() > HEAD {
                return Err(Error::other("the answer makes no sense")); // Such as the size of a chunk that never ends.
            }
            // Without a length only the goodbye of TLS says that this is all. Somebody on the line could have cut it.
            let open = match more(&mut data) {
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => None,
                open => Some(open?),
            };
            if open == Some(false) && call.can_proceed() {
                return Ok(answer);
            }
            if open != Some(true) {
                return Err(Error::other("the connection closed in the middle of the answer"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_plugins::testing::{Limit, alone};

    #[test]
    fn a_plugin_with_names_that_never_answer() {
        let soon = || Instant::now() + Duration::from_millis(20);
        let hangs = || std::thread::sleep(Duration::from_millis(300));
        for _ in 0..40 {
            assert!(limited("slow", soon(), move || Ok(hangs())).is_err());
        }
        assert_eq!(limited("other", soon(), || Ok(5)).unwrap(), 5);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(limited("slow", soon(), || Ok(5)).unwrap(), 5);
    }

    /// A lookup that never began doesn't count as one that is under way.
    #[test]
    fn no_room_for_the_thread_of_a_lookup() {
        if !alone("web::tests::no_room_for_the_thread_of_a_lookup") {
            return;
        }
        let soon = || Instant::now() + Duration::from_secs(5);
        let none = Limit::no_threads();
        for _ in 0..=LOOKUPS {
            assert!(limited("some", soon(), || Ok(5)).is_err());
        }
        drop(none);
        assert_eq!(limited("some", soon(), || Ok(5)).unwrap(), 5);
    }
}
