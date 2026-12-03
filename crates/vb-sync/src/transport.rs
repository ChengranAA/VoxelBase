//! One encrypted connection between two devices (board ServerSecure 00):
//! no tunnel, no virtual network card, no routes or DNS changed, so it
//! lives happily inside a university VPN or without one.
//!
//! * First choice: QUIC on UDP (one port; survives a change of Wi-Fi;
//!   room for more streams later: bricks, follow).
//! * Fallback, where UDP does not get through: TLS 1.3 on TCP, same port
//!   number, same frames.
//!
//! Both carry the same length-prefixed postcard frames, and both prove
//! each end's device key ([`crate::tls`]).

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::identity::{DeviceKey, PublicKey};

/// Largest frame accepted (a Welcome with a long history can be big).
pub const MAX_FRAME: usize = 256 << 20;

pub type Reader = Box<dyn AsyncRead + Unpin + Send>;
pub type Writer = Box<dyn AsyncWrite + Unpin + Send>;

/// How long a silent link may stay up before it counts as lost.
const IDLE: Duration = Duration::from_secs(20);

/// How long a closing QUIC link waits for what it wrote to arrive.
const LINGER: Duration = Duration::from_secs(2);

pub async fn write_frame(w: &mut Writer, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame too large"));
    }
    w.write_all(&(bytes.len() as u32).to_le_bytes()).await?;
    w.write_all(bytes).await?;
    w.flush().await
}

/// The next frame, or `None` when the other end closed cleanly.
pub async fn read_frame(r: &mut Reader) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

/// An open link: its two halves and the key the other end proved.
pub struct Link {
    pub reader: Reader,
    pub writer: Writer,
    pub peer: PublicKey,
    /// "quic" or "tcp", for the UI and logs.
    pub via: &'static str,
    /// Keeps the QUIC connection (and a client's endpoint) alive while
    /// the link is used.
    pub(crate) hold: Hold,
}

/// What keeps a QUIC link up. Closing a QUIC connection drops whatever
/// was written but not yet delivered (TCP lets it drain), so a link is
/// closed only once the other end has hung up, or after [`LINGER`].
pub(crate) struct Hold(Option<Quic>);

pub(crate) enum Quic {
    Client(quinn::Endpoint, quinn::Connection),
    Server(quinn::Connection),
}

impl Hold {
    /// Hang up and wait (briefly) until the other end has been told, so
    /// it notices at once instead of after the idle timeout. For a client
    /// about to stop its runtime.
    pub(crate) async fn close(&mut self) {
        if let Some(q) = self.0.take() {
            q.close().await;
        }
    }
}

impl Quic {
    async fn close(self) {
        match self {
            Quic::Server(conn) => {
                let _ = tokio::time::timeout(LINGER, conn.closed()).await;
                conn.close(0u32.into(), b"bye");
            }
            Quic::Client(endpoint, conn) => {
                conn.close(0u32.into(), b"bye");
                let _ = tokio::time::timeout(LINGER, endpoint.wait_idle()).await;
            }
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // Without a runtime there is nothing left to wait with: the
        // connection closes as its handles go.
        if let Some(q) = self.0.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(q.close());
        }
    }
}

/// `host:port`, with or without a `vb://` in front.
pub fn parse_addr(url: &str) -> &str {
    let s = url.strip_prefix("vb://").unwrap_or(url);
    s.trim_end_matches('/')
}

fn transport_config() -> quinn::TransportConfig {
    let mut t = quinn::TransportConfig::default();
    t.keep_alive_interval(Some(Duration::from_secs(5)));
    t.max_idle_timeout(Some(IDLE.try_into().expect("a small timeout")));
    t
}

/// Why a link could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// The server proved a key other than the pinned one (the key it
    /// showed): an answer, not a network problem; trying again changes
    /// nothing until a person decides.
    ServerKey(PublicKey),
    Failed(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::ServerKey(k) => write!(
                f,
                "the server shows another key ({}) than the one this device knows",
                crate::identity::fingerprint(k)
            ),
            ConnectError::Failed(e) => f.write_str(e),
        }
    }
}

/// Connect to `url` as `key`, the server's key pinned to `expect` if known.
/// QUIC first; TLS on TCP if QUIC does not answer within `quic_wait`.
pub async fn connect(
    url: &str,
    key: &DeviceKey,
    expect: Option<PublicKey>,
    quic_wait: Duration,
) -> Result<Link, ConnectError> {
    let failed = |e: String| ConnectError::Failed(e);
    let addr = tokio::net::lookup_host(parse_addr(url))
        .await
        .map_err(|e| failed(e.to_string()))?
        .next()
        .ok_or_else(|| failed(format!("{url}: no address")))?;
    let seen = Arc::new(Mutex::new(None));
    let cfg = crate::tls::client_config(key, expect, seen.clone())
        .map_err(|e| failed(e.to_string()))?;
    // The pinned key was refused if a key was seen and it is not the one.
    let refused = || {
        let shown = *seen.lock().unwrap();
        shown.filter(|k| expect.is_some_and(|e| e != *k))
    };
    let quic = tokio::time::timeout(quic_wait, connect_quic(addr, cfg.clone(), &seen)).await;
    if let Ok(Ok(link)) = quic {
        return Ok(link);
    }
    // Do not try again another way: the other door has the same key.
    if let Some(k) = refused() {
        return Err(ConnectError::ServerKey(k));
    }
    connect_tcp(addr, cfg, &seen).await.map_err(|e| match refused() {
        Some(k) => ConnectError::ServerKey(k),
        None => failed(e),
    })
}

async fn connect_quic(
    addr: SocketAddr,
    cfg: rustls::ClientConfig,
    seen: &Arc<Mutex<Option<PublicKey>>>,
) -> Result<Link, String> {
    let bind: SocketAddr = if addr.is_ipv6() {
        "[::]:0".parse().unwrap()
    } else {
        "0.0.0.0:0".parse().unwrap()
    };
    let mut endpoint = quinn::Endpoint::client(bind).map_err(|e| e.to_string())?;
    let crypto =
        quinn::crypto::rustls::QuicClientConfig::try_from(cfg).map_err(|e| e.to_string())?;
    let mut client = quinn::ClientConfig::new(Arc::new(crypto));
    client.transport_config(Arc::new(transport_config()));
    endpoint.set_default_client_config(client);
    let conn = endpoint
        .connect(addr, "voxelbase")
        .map_err(|e| e.to_string())?
        .await
        .map_err(|e| e.to_string())?;
    let (send, recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
    let peer = seen.lock().unwrap().ok_or("the server showed no key")?;
    Ok(Link {
        reader: Box::new(recv),
        writer: Box::new(send),
        peer,
        via: "quic",
        hold: Hold(Some(Quic::Client(endpoint, conn))),
    })
}

async fn connect_tcp(
    addr: SocketAddr,
    cfg: rustls::ClientConfig,
    seen: &Arc<Mutex<Option<PublicKey>>>,
) -> Result<Link, String> {
    let tcp = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
    tcp.set_nodelay(true).ok();
    let name = rustls::pki_types::ServerName::try_from("voxelbase").unwrap();
    let tls = tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(name, tcp)
        .await
        .map_err(|e| e.to_string())?;
    let peer = seen.lock().unwrap().ok_or("the server showed no key")?;
    let (reader, writer) = tokio::io::split(tls);
    Ok(Link {
        reader: Box::new(reader),
        writer: Box::new(writer),
        peer,
        via: "tcp",
        hold: Hold(None),
    })
}

/// A server's two doors on one port number: QUIC on UDP, TLS on TCP.
pub struct Listener {
    pub addr: SocketAddr,
    quic: quinn::Endpoint,
    tcp: TcpListener,
    tls: tokio_rustls::TlsAcceptor,
    /// Handshakes under way: a slow one must not hold up the next client.
    shaking: tokio::task::JoinSet<Result<Link, String>>,
}

impl Listener {
    /// Bind both on `addr` (port 0: a free port that is free on both).
    pub async fn bind(addr: &str, key: &DeviceKey) -> io::Result<Self> {
        let cfg = crate::tls::server_config(key).map_err(io::Error::other)?;
        let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(cfg.clone())
            .map_err(io::Error::other)?;
        let mut server = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        server.transport_config(Arc::new(transport_config()));
        let tls = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
        let want: SocketAddr = tokio::net::lookup_host(addr)
            .await?
            .next()
            .ok_or_else(|| io::Error::other(format!("{addr}: no address")))?;
        // With port 0 the TCP port may be taken on UDP: try a few.
        let mut last = None;
        for _ in 0..16 {
            let tcp = TcpListener::bind(want).await?;
            let at = tcp.local_addr()?;
            match quinn::Endpoint::server(server.clone(), at) {
                Ok(quic) => {
                    return Ok(Self {
                        addr: at,
                        quic,
                        tcp,
                        tls,
                        shaking: tokio::task::JoinSet::new(),
                    });
                }
                Err(e) if want.port() == 0 => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| io::Error::other("no free port")))
    }

    /// The next client, by either door.
    pub async fn accept(&mut self) -> Option<Link> {
        loop {
            tokio::select! {
                incoming = self.quic.accept() => {
                    let incoming = incoming?;
                    self.shaking.spawn(accept_quic(incoming));
                }
                tcp = self.tcp.accept() => {
                    let Ok((tcp, _)) = tcp else { continue };
                    let tls = self.tls.clone();
                    self.shaking.spawn(async move {
                        tokio::time::timeout(Duration::from_secs(10), accept_tcp(&tls, tcp))
                            .await
                            .map_err(|_| "handshake timed out".to_string())?
                    });
                }
                Some(done) = self.shaking.join_next() => {
                    if let Ok(Ok(link)) = done {
                        return Some(link);
                    }
                }
            }
        }
    }

    /// Hang up on every QUIC client and give them a moment to hear it.
    pub async fn close(&mut self) {
        self.shaking.abort_all();
        self.quic.close(0u32.into(), b"closing");
        let _ = tokio::time::timeout(LINGER, self.quic.wait_idle()).await;
    }
}

async fn accept_quic(incoming: quinn::Incoming) -> Result<Link, String> {
    let conn = tokio::time::timeout(Duration::from_secs(10), incoming)
        .await
        .map_err(|_| "handshake timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let peer = conn
        .peer_identity()
        .and_then(|id| {
            id.downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
                .ok()
        })
        .and_then(|certs| crate::tls::peer_key(&certs))
        .ok_or("no device key")?;
    let (send, recv) = tokio::time::timeout(Duration::from_secs(10), conn.accept_bi())
        .await
        .map_err(|_| "no stream".to_string())?
        .map_err(|e| e.to_string())?;
    Ok(Link {
        reader: Box::new(recv),
        writer: Box::new(send),
        peer,
        via: "quic",
        hold: Hold(Some(Quic::Server(conn))),
    })
}

async fn accept_tcp(tls: &tokio_rustls::TlsAcceptor, tcp: TcpStream) -> Result<Link, String> {
    tcp.set_nodelay(true).ok();
    let stream = tls.accept(tcp).await.map_err(|e| e.to_string())?;
    let peer = stream
        .get_ref()
        .1
        .peer_certificates()
        .and_then(crate::tls::peer_key)
        .ok_or("no device key")?;
    let (reader, writer) = tokio::io::split(stream);
    Ok(Link {
        reader: Box::new(reader),
        writer: Box::new(writer),
        peer,
        via: "tcp",
        hold: Hold(None),
    })
}
