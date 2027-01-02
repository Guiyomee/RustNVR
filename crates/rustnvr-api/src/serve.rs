//! Accepts the connections of the interface, over HTTP or HTTPS.
//!
//! The recorder shares its open files with this server: clients, known or
//! not, must never be able to use them all. So a connection has a delay to
//! send its first request, an idle one ends, and their number is limited, in
//! total and per address. What is above is closed at once.

use crate::tls;
use axum::Router;
use axum::extract::ConnectInfo;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use rustls::ServerConfig;
use rustnvr_core::config::TrustedProxy;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

/// Connections still open at shutdown are closed after this delay.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// Open files asked from the system for the whole program.
const OPEN_FILES: u64 = 16_384;
/// Most connections at a time, when the system allows enough open files.
const MAX_CONNECTIONS: usize = 1024;
/// Pause after a failed `accept`: out of open files, it fails again at once.
const ACCEPT_PAUSE: Duration = Duration::from_millis(200);
/// At most one warning of each kind per this delay.
const WARN_EVERY: Duration = Duration::from_secs(60);

/// What clients may use.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    /// Most connections at a time.
    pub total: usize,
    /// Most connections at a time from one address.
    pub per_address: usize,
    /// Addresses without a limit of their own: everybody comes through them.
    pub proxies: Vec<TrustedProxy>,
    /// Delay to send the whole headers of the first request.
    pub first_request: Duration,
    /// Delay to send those of each following one, so also how long an idle
    /// connection stays. Above what reverse proxies keep theirs (90 s for
    /// Traefik, 120 s for Caddy): they must be the ones to close it.
    pub next_request: Duration,
}

impl Limits {
    /// Limits that leave three quarters of `open_files` to the recorder.
    pub fn new(open_files: u64, proxies: Vec<TrustedProxy>) -> Self {
        let quarter = usize::try_from(open_files / 4).unwrap_or(usize::MAX);
        let total = quarter.clamp(16, MAX_CONNECTIONS);
        Self {
            total,
            per_address: total / 4,
            proxies,
            first_request: Duration::from_secs(30),
            next_request: Duration::from_secs(150),
        }
    }
}

/// Raises the number of files this program may open (systemd starts services
/// with 1024, and lets them ask for more); returns what it may open.
pub(crate) fn raise_open_files() -> u64 {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let limit = getrlimit(Resource::Nofile);
        let current = limit.current.unwrap_or(u64::MAX);
        let wanted = limit.maximum.map_or(OPEN_FILES, |m| m.min(OPEN_FILES));
        if current >= wanted {
            return current;
        }
        let raised = Rlimit {
            current: Some(wanted),
            maximum: limit.maximum,
        };
        match setrlimit(Resource::Nofile, raised) {
            Ok(()) => wanted,
            Err(e) => {
                tracing::debug!(error = %e, "cannot raise the number of open files");
                current
            }
        }
    }
    #[cfg(not(unix))]
    1024
}

/// Connections counted per address. An IPv6 client usually has a whole /64:
/// it counts as one address.
fn counted_as(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX))),
        v4 => v4,
    }
}

#[derive(Default)]
struct Open {
    total: usize,
    per_address: HashMap<IpAddr, usize>,
    warned: Option<Instant>,
}

/// The connections open now.
struct Connections {
    limits: Limits,
    open: Mutex<Open>,
}

impl Connections {
    fn lock(&self) -> std::sync::MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A place for a connection from `peer`, `None` above the limits.
    fn take(self: &Arc<Self>, peer: IpAddr) -> Option<Slot> {
        let peer = peer.to_canonical();
        let proxy = self.limits.proxies.iter().any(|p| p.contains(peer));
        let address = (!proxy).then(|| counted_as(peer));
        let mut open = self.lock();
        let from_address = address.map_or(0, |a| open.per_address.get(&a).copied().unwrap_or(0));
        if open.total >= self.limits.total || from_address >= self.limits.per_address {
            if open.warned.is_none_or(|w| w.elapsed() >= WARN_EVERY) {
                open.warned = Some(Instant::now());
                tracing::warn!(
                    client = %peer,
                    from_this_address = from_address,
                    total = open.total,
                    "web interface: too many connections, new ones are refused"
                );
            }
            return None;
        }
        open.total += 1;
        if let Some(a) = address {
            *open.per_address.entry(a).or_default() += 1;
        }
        drop(open);
        Some(Slot {
            connections: self.clone(),
            address,
        })
    }
}

/// The place of one connection, given back when dropped.
struct Slot {
    connections: Arc<Connections>,
    address: Option<IpAddr>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = self.connections.lock();
        open.total = open.total.saturating_sub(1);
        if let Some(a) = self.address
            && let Some(n) = open.per_address.get_mut(&a)
        {
            *n -= 1;
            if *n == 0 {
                open.per_address.remove(&a);
            }
        }
    }
}

/// A connection with its place: a WebSocket keeps both after the HTTP
/// server let go of it.
struct Held<T> {
    io: T,
    _slot: Slot,
}

impl<T: AsyncRead + Unpin> AsyncRead for Held<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Held<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
}

/// Serves `app` until `shutdown`, over HTTPS when `config` is given.
pub(crate) async fn serve(
    listener: TcpListener,
    app: Router,
    config: Option<Arc<ServerConfig>>,
    limits: Limits,
    shutdown: CancellationToken,
) -> io::Result<()> {
    let acceptor = config.map(TlsAcceptor::from);
    let connections = Arc::new(Connections {
        limits,
        open: Mutex::default(),
    });
    let mut tasks = JoinSet::new();
    let mut warned: Option<Instant> = None;
    loop {
        let accepted = tokio::select! {
            _ = shutdown.cancelled() => break,
            // Ended connections, as they end.
            Some(_) = tasks.join_next() => continue,
            accepted = listener.accept() => accepted,
        };
        let (tcp, peer) = match accepted {
            Ok(a) => a,
            Err(e) => {
                if warned.is_none_or(|w| w.elapsed() >= WARN_EVERY) {
                    warned = Some(Instant::now());
                    tracing::warn!(error = %e, "web interface: cannot accept a connection");
                }
                tokio::time::sleep(ACCEPT_PAUSE).await;
                continue;
            }
        };
        let Some(slot) = connections.take(peer.ip()) else {
            continue;
        };
        let (app, acceptor, shutdown) = (app.clone(), acceptor.clone(), shutdown.clone());
        tasks.spawn(async move {
            match acceptor {
                Some(acceptor) => {
                    if let Some(io) = tls::accept(acceptor, tcp, peer).await {
                        connection(io, slot, peer, app, shutdown).await;
                    }
                }
                None => connection::<TcpStream>(tcp, slot, peer, app, shutdown).await,
            }
        });
    }
    drop(listener);
    // WebSockets close themselves on shutdown; give requests a moment.
    let _ = tokio::time::timeout(SHUTDOWN_GRACE, async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    tasks.abort_all();
    Ok(())
}

/// Serves the requests of one connection.
async fn connection<T>(
    io: T,
    slot: Slot,
    peer: SocketAddr,
    app: Router,
    shutdown: CancellationToken,
) where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let limits = &slot.connections.limits;
    let (first_request, next_request) = (limits.first_request, limits.next_request);
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    // Same request extension as `into_make_service_with_connect_info`.
    let service = app.map_request(move |mut req: axum::http::Request<hyper::body::Incoming>| {
        seen.store(true, Ordering::Relaxed);
        req.extensions_mut().insert(ConnectInfo(peer));
        req
    });
    let mut builder = Builder::new(TokioExecutor::new());
    // Without a timer, hyper applies no delay at all.
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(next_request);
    builder.http2().timer(TokioTimer::new());
    let mut serving = pin!(builder.serve_connection_with_upgrades(
        TokioIo::new(Held { io, _slot: slot }),
        TowerToHyperService::new(service),
    ));
    // hyper waits without limit for the bytes that tell HTTP/1 from HTTP/2,
    // and for the first request of HTTP/2: this delay covers them too.
    let mut late = pin!(tokio::time::sleep(first_request));
    let (mut waiting, mut stopping) = (true, false);
    loop {
        tokio::select! {
            ended = serving.as_mut() => {
                if let Err(e) = ended {
                    tracing::debug!(client = %peer, error = %e, "connection ended");
                }
                return;
            }
            () = late.as_mut(), if waiting => {
                waiting = false;
                if !asked.load(Ordering::Relaxed) {
                    tracing::debug!(client = %peer, "no request in time, connection closed");
                    return;
                }
            }
            () = shutdown.cancelled(), if !stopping => {
                stopping = true;
                serving.as_mut().graceful_shutdown();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use rustls::pki_types::pem::PemObject as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn limits(total: usize, per_address: usize) -> Limits {
        Limits {
            total,
            per_address,
            proxies: Vec::new(),
            first_request: Duration::from_millis(400),
            next_request: Duration::from_millis(1500),
        }
    }

    async fn start(limits: Limits, config: Option<Arc<ServerConfig>>) -> (SocketAddr, Stop) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let app = Router::new().route("/", get(|| async { "ok" })).route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(900)).await;
                "slow"
            }),
        );
        let stop = CancellationToken::new();
        tokio::spawn(serve(listener, app, config, limits, stop.clone()));
        (address, Stop(stop))
    }

    struct Stop(CancellationToken);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }

    /// Everything received until the server closes the connection.
    async fn until_closed(s: &mut TcpStream) -> String {
        let mut got = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut got))
            .await
            .expect("the server closes the connection");
        String::from_utf8_lossy(&got).into_owned()
    }

    async fn ask(address: SocketAddr, path: &str) -> String {
        let mut s = TcpStream::connect(address).await.expect("connect");
        let request = format!("GET {path} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n");
        let _ = s.write_all(request.as_bytes()).await;
        until_closed(&mut s).await
    }

    #[tokio::test]
    async fn a_connection_without_a_whole_request_is_closed() {
        let (address, _stop) = start(limits(50, 50), None).await;
        // Nothing at all, the start of HTTP/1, of HTTP/2, HTTP/2 without a
        // request.
        for start in [
            "",
            "G",
            "GET / HTTP/1.1\r\nHost: a\r\n",
            "PRI * HTTP/2",
            "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\u{4}\0\0\0\0\0",
        ] {
            let mut s = TcpStream::connect(address).await.expect("connect");
            s.write_all(start.as_bytes()).await.expect("write");
            let begun = Instant::now();
            until_closed(&mut s).await;
            assert!(begun.elapsed() < Duration::from_secs(5), "{start:?}");
        }
    }

    #[tokio::test]
    async fn headers_sent_drop_by_drop_do_not_extend_the_delay() {
        let (address, _stop) = start(limits(50, 50), None).await;
        let (mut read, mut write) = TcpStream::connect(address)
            .await
            .expect("connect")
            .into_split();
        let drops = tokio::spawn(async move {
            let _ = write.write_all(b"GET / HTTP/1.1\r\n").await;
            while write.write_all(b"X-Pad: 1\r\n").await.is_ok() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let mut got = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), read.read_to_end(&mut got))
            .await
            .expect("closed");
        drops.abort();
    }

    #[tokio::test]
    async fn a_long_answer_is_not_cut_and_the_connection_serves_again() {
        let (address, _stop) = start(limits(50, 50), None).await;
        // Longer than the delay of the first request.
        let answer = ask(address, "/slow").await;
        assert!(answer.ends_with("slow"), "{answer}");
        // Idle for longer than that delay too, then used again.
        let mut s = TcpStream::connect(address).await.expect("connect");
        for _ in 0..2 {
            s.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")
                .await
                .expect("write");
            let mut buf = [0; 512];
            let n = s.read(&mut buf).await.expect("read");
            assert!(buf[..n].starts_with(b"HTTP/1.1 200"));
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        // Left idle: ends by itself.
        until_closed(&mut s).await;
    }

    #[tokio::test]
    async fn too_many_connections_are_refused_then_served_again() {
        let mut few = limits(50, 3);
        few.first_request = Duration::from_secs(60);
        let (address, _stop) = start(few, None).await;
        let mut slow = Vec::new();
        for _ in 0..3 {
            let mut s = TcpStream::connect(address).await.expect("connect");
            s.write_all(b"GET / HTTP/1.1\r\n").await.expect("write");
            slow.push(s);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(ask(address, "/").await, "", "refused");
        drop(slow);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(ask(address, "/").await.ends_with("ok"), "places given back");
    }

    #[tokio::test]
    async fn a_silent_client_over_https_is_closed() {
        let dir = tempfile::tempdir().expect("tmp");
        let (cert, key) = tls::self_signed(dir.path(), vec!["localhost".into()]).expect("made");
        let (config, _) = tls::server_config(&cert, &key).expect("config");
        let (address, _stop) = start(limits(50, 50), Some(config)).await;
        let mut roots = rustls::RootCertStore::empty();
        let pem = rustls::pki_types::CertificateDer::from_pem_file(&cert).expect("pem");
        roots.add(pem).expect("root");
        #[allow(deprecated)]
        let client = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
        let client = tokio_rustls::TlsConnector::from(Arc::new(client));
        let tcp = TcpStream::connect(address).await.expect("connect");
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
        let mut s = client.connect(name, tcp).await.expect("handshake");
        s.write_all(b"GET / HTTP/1.1\r\nHost: a\r\n")
            .await
            .expect("write");
        let mut got = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut got))
            .await
            .expect("closed");
        assert!(got.is_empty());
    }

    #[test]
    fn places_are_counted_per_address_and_in_total() {
        let mut l = limits(6, 2);
        l.proxies = vec![TrustedProxy::parse("10.0.0.1").expect("proxy")];
        let all = Arc::new(Connections {
            limits: l,
            open: Mutex::default(),
        });
        let take = |ip: &str| all.take(ip.parse().expect("ip"));
        let a = (take("1.2.3.4"), take("::ffff:1.2.3.4"));
        assert!(a.0.is_some() && a.1.is_some());
        assert!(take("1.2.3.4").is_none(), "same address, both forms");
        let b = (take("2001:db8::1"), take("2001:db8::2"));
        assert!(b.0.is_some() && b.1.is_some());
        assert!(take("2001:db8::3").is_none(), "same /64");
        drop(b);
        let proxy: Vec<_> = (0..4).map(|_| take("10.0.0.1")).collect();
        assert!(proxy.iter().all(Option::is_some), "no limit of its own");
        assert!(take("5.6.7.8").is_none(), "the total counts for everybody");
        drop((a, proxy));
        let open = all.lock();
        assert!(open.total == 0 && open.per_address.is_empty());
    }

    #[test]
    fn most_open_files_are_left_to_the_recorder() {
        let of = |files| {
            let l = Limits::new(files, Vec::new());
            (l.total, l.per_address)
        };
        assert_eq!(of(1024), (256, 64));
        assert_eq!(of(OPEN_FILES), (1024, 256));
        assert_eq!(of(u64::MAX), (1024, 256));
        assert!(raise_open_files() >= 256);
    }
}
