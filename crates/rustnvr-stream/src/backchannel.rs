//! Speaking through a camera: the ONVIF « backchannel ».
//!
//! A camera with a loudspeaker announces, when the DESCRIBE request carries
//! `Require: www.onvif.org/ver20/backchannel`, one more audio stream marked
//! `a=sendonly`: it receives what the client sends. This module opens its own
//! RTSP connection for it (never the recording one: talking never touches
//! recording), sets that stream up over TCP (RTP interleaved), then sends the
//! sound as G.711 RTP packets of 20 ms.
//!
//! The whole session stays on one TCP connection: some cameras (Reolink,
//! EZVIZ) bind their Digest nonce to it. Nothing here logs the URL, its path
//! or the credentials.

use crate::g711::Law;
use base64::Engine as _;
use md5::{Digest as _, Md5};
use rustnvr_core::RtspTarget;
use rustnvr_core::rtsp::Credentials;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// Header asking the camera for its backchannel stream (ONVIF Streaming
/// Specification, « Back channel connection »).
const REQUIRE: &str = "www.onvif.org/ver20/backchannel";
/// Sample rate of the sound sent: G.711 at 8 kHz, mono.
pub const RATE: u32 = 8_000;
/// Samples per RTP packet: 20 ms.
const PACKET_SAMPLES: usize = 160;
/// Longest RTSP answer read (headers and SDP).
const MAX_RESPONSE: usize = 64 * 1024;
/// While talking, a keep-alive request goes out this often (cameras close a
/// session after 60 s without one).
const KEEPALIVE: Duration = Duration::from_secs(20);
/// Most sound waiting to be sent: beyond, the oldest is dropped (a stalled
/// camera must not make the voice lag further and further).
const MAX_PENDING: usize = RATE as usize;

/// Why the backchannel could not be used. Never includes the URL or the
/// credentials.
#[derive(Debug, thiserror::Error)]
pub enum BackchannelError {
    /// The connection to the camera failed or was lost.
    #[error("connection to the camera failed: {0}")]
    Io(#[from] std::io::Error),
    /// A step did not complete in time.
    #[error("{0} timed out")]
    Timeout(&'static str),
    /// The camera answered a request with an error status.
    #[error("{method} refused by the camera (RTSP {status})")]
    Status {
        /// RTSP request.
        method: &'static str,
        /// RTSP status code.
        status: u16,
    },
    /// The camera announces no stream to send sound to.
    #[error("the camera announces no backchannel (no loudspeaker, or not over ONVIF)")]
    NotOffered,
    /// The camera takes sound in a form RustNVR does not send.
    #[error("the camera's backchannel takes {0}, not G.711 at 8 kHz")]
    Unsupported(String),
    /// A Reolink camera refused a step of its own protocol.
    #[error("{step} refused by the camera (Reolink {status})")]
    Refused {
        /// What was asked.
        step: &'static str,
        /// Status the camera answered.
        status: u16,
    },
    /// The camera's answer could not be understood.
    #[error("unexpected answer from the camera: {0}")]
    Protocol(&'static str),
}

/// The backchannel a camera announces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    /// G.711 law the camera takes.
    pub law: Law,
    /// RTP payload type to send.
    pub payload_type: u8,
}

/// Host of the camera, to connect to.
pub(crate) fn host(target: &RtspTarget) -> Result<String, BackchannelError> {
    match target.url().host() {
        Some(url::Host::Ipv6(a)) => Ok(a.to_string()),
        Some(h) => Ok(h.to_string()),
        None => Err(BackchannelError::Protocol("no host")),
    }
}

/// What the SDP says about the backchannel. Holds URLs: never logged.
struct Described {
    offer: Offer,
    /// URL of the backchannel stream (SETUP).
    control: String,
    /// URL of the whole presentation (PLAY, keep-alive, TEARDOWN).
    session: String,
}

/// Whether the camera of `target` has a backchannel RustNVR can use: its
/// DESCRIBE announces one and it accepts to SET it UP (some announce one and
/// refuse it), then TEARDOWN at once. No sound is sent.
pub async fn offer(target: &RtspTarget, timeout: Duration) -> Result<Offer, BackchannelError> {
    let mut conn = Conn::connect(target, timeout).await?;
    let described = conn.describe(target.url().as_str()).await?;
    conn.setup(&described).await?;
    // The answer does not matter: closing the connection ends the session too.
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        conn.request("TEARDOWN", &described.session, &[("Require", REQUIRE)]),
    )
    .await;
    Ok(described.offer)
}

/// An open backchannel: [`Backchannel::send`] the sound, then
/// [`Backchannel::close`] it (dropping it closes the connection too).
pub struct Backchannel {
    writer: OwnedWriteHalf,
    /// Reads and drops what the camera sends while we talk (RTCP, answers to
    /// the keep-alives), so that its side of the connection never fills up.
    drain: tokio::task::JoinHandle<()>,
    auth: Auth,
    offer: Offer,
    channel: u8,
    session_id: String,
    session_url: String,
    cseq: u32,
    seq: u16,
    timestamp: u32,
    ssrc: u32,
    first: bool,
    pending: Vec<i16>,
    last_request: Instant,
    timeout: Duration,
}

impl std::fmt::Debug for Backchannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backchannel")
            .field("offer", &self.offer)
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

impl Backchannel {
    /// Opens the backchannel of the camera of `target`: DESCRIBE, SETUP of
    /// its sending stream over TCP, PLAY. Each step waits `timeout` at most.
    pub async fn open(target: &RtspTarget, timeout: Duration) -> Result<Self, BackchannelError> {
        let mut conn = Conn::connect(target, timeout).await?;
        let described = conn.describe(target.url().as_str()).await?;
        let (session_id, channel) = conn.setup(&described).await?;
        let play = conn
            .request(
                "PLAY",
                &described.session,
                &[("Range", "npt=0.000-"), ("Require", REQUIRE)],
            )
            .await?;
        if play.status != 200 {
            return Err(BackchannelError::Status {
                method: "PLAY",
                status: play.status,
            });
        }
        let Conn {
            mut reader,
            writer,
            cseq,
            auth,
            ..
        } = conn;
        let drain = tokio::spawn(async move {
            let mut sink = tokio::io::sink();
            let _ = tokio::io::copy(&mut reader, &mut sink).await;
        });
        Ok(Self {
            writer,
            drain,
            auth,
            offer: described.offer,
            channel,
            session_id,
            session_url: described.session,
            cseq,
            seq: random_u32() as u16,
            timestamp: random_u32(),
            ssrc: random_u32(),
            first: true,
            pending: Vec::new(),
            last_request: Instant::now(),
            timeout,
        })
    }

    /// What the camera takes.
    pub fn offer(&self) -> Offer {
        self.offer
    }

    /// Sends 16-bit mono samples at 8 kHz ([`RATE`]), in packets of 20 ms
    /// (less than a packet waits for the next call).
    pub async fn send(&mut self, samples: &[i16]) -> Result<(), BackchannelError> {
        self.pending.extend_from_slice(samples);
        if self.pending.len() > MAX_PENDING {
            let extra = self.pending.len() - MAX_PENDING;
            self.pending.drain(..extra);
        }
        let mut out = Vec::new();
        let full = self.pending.len() / PACKET_SAMPLES * PACKET_SAMPLES;
        for chunk in self.pending[..full].chunks(PACKET_SAMPLES) {
            out.extend_from_slice(&rtp_packet(
                self.channel,
                self.offer,
                self.first,
                self.seq,
                self.timestamp,
                self.ssrc,
                chunk,
            ));
            self.first = false;
            self.seq = self.seq.wrapping_add(1);
            self.timestamp = self.timestamp.wrapping_add(PACKET_SAMPLES as u32);
        }
        self.pending.drain(..full);
        if self.last_request.elapsed() >= KEEPALIVE {
            out.extend_from_slice(self.request_bytes("GET_PARAMETER").as_bytes());
            self.last_request = Instant::now();
        }
        if out.is_empty() {
            return Ok(());
        }
        tokio::time::timeout(self.timeout, self.writer.write_all(&out))
            .await
            .map_err(|_| BackchannelError::Timeout("sending the sound"))??;
        Ok(())
    }

    /// Ends the session (TEARDOWN, without waiting for the answer) and closes
    /// the connection.
    pub async fn close(mut self) {
        let teardown = self.request_bytes("TEARDOWN");
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            let _ = self.writer.write_all(teardown.as_bytes()).await;
            let _ = self.writer.shutdown().await;
        })
        .await;
    }

    /// A request on the session whose answer is not waited for (the drain
    /// reads it).
    fn request_bytes(&mut self, method: &'static str) -> String {
        self.cseq += 1;
        let mut req = format!(
            "{method} {} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: RustNVR\r\nSession: {}\r\n",
            self.session_url, self.cseq, self.session_id
        );
        if let Some(a) = self.auth.header(method, &self.session_url) {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        req.push_str("\r\n");
        req
    }
}

impl Drop for Backchannel {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

/// One interleaved RTP packet (RFC 2326 § 10.12, RFC 3550): `$`, channel,
/// length, then the RTP header and the G.711 bytes.
fn rtp_packet(
    channel: u8,
    offer: Offer,
    marker: bool,
    seq: u16,
    timestamp: u32,
    ssrc: u32,
    samples: &[i16],
) -> Vec<u8> {
    let length = 12 + samples.len();
    let mut p = Vec::with_capacity(4 + length);
    p.push(b'$');
    p.push(channel);
    // At most 12 + 160 bytes: fits.
    p.extend_from_slice(&(length as u16).to_be_bytes());
    p.push(0x80);
    p.push((offer.payload_type & 0x7f) | if marker { 0x80 } else { 0 });
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&timestamp.to_be_bytes());
    p.extend_from_slice(&ssrc.to_be_bytes());
    p.extend(samples.iter().map(|&s| offer.law.encode(s)));
    p
}

/// First channel of `interleaved=a-b` in a Transport header.
fn interleaved_channel(transport: &str) -> Option<u8> {
    transport
        .split(';')
        .find_map(|p| p.trim().strip_prefix("interleaved="))
        .and_then(|v| v.split('-').next())
        .and_then(|v| v.trim().parse().ok())
}

fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    if getrandom::fill(&mut b).is_err() {
        // Only identifies the stream: the time is enough.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        return nanos;
    }
    u32::from_be_bytes(b)
}

/// An RTSP answer.
struct Response {
    status: u16,
    /// Names in lower case.
    headers: Vec<(String, String)>,
    body: String,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// How to answer the camera's authentication challenge.
struct Auth {
    credentials: Option<Credentials>,
    challenge: Option<Challenge>,
}

enum Challenge {
    Basic,
    Digest {
        realm: String,
        nonce: String,
        opaque: Option<String>,
        qop: bool,
        count: u32,
        /// The challenge named its algorithm (MD5): named back. Cameras that
        /// did not name it (Reolink, EZVIZ) refuse an answer that does.
        algorithm: bool,
    },
}

impl Auth {
    /// The `Authorization` header of a request, once the camera asked.
    fn header(&mut self, method: &str, uri: &str) -> Option<String> {
        let c = self.credentials.as_ref()?;
        let user = &c.username;
        let password = c.password.expose();
        match self.challenge.as_mut()? {
            Challenge::Basic => Some(format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
            )),
            Challenge::Digest {
                realm,
                nonce,
                opaque,
                qop,
                count,
                algorithm,
            } => {
                let ha1 = md5_hex(&[user, realm, password]);
                let ha2 = md5_hex(&[method, uri]);
                let opaque = opaque
                    .as_deref()
                    .map(|o| format!(", opaque=\"{o}\""))
                    .unwrap_or_default();
                let algorithm = if *algorithm { ", algorithm=MD5" } else { "" };
                if *qop {
                    *count += 1;
                    let nc = format!("{count:08x}");
                    let cnonce = format!("{:08x}", random_u32());
                    let response = md5_hex(&[&ha1, nonce, &nc, &cnonce, "auth", &ha2]);
                    Some(format!(
                        "Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", \
                         uri=\"{uri}\", response=\"{response}\"{algorithm}, qop=auth, \
                         nc={nc}, cnonce=\"{cnonce}\"{opaque}"
                    ))
                } else {
                    let response = md5_hex(&[&ha1, nonce, &ha2]);
                    Some(format!(
                        "Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", \
                         uri=\"{uri}\", response=\"{response}\"{algorithm}{opaque}"
                    ))
                }
            }
        }
    }

    /// Takes the challenge of a 401 answer: Digest (MD5) first, else Basic.
    /// False when there is nothing usable.
    fn take_challenge(&mut self, response: &Response) -> bool {
        let offered: Vec<&str> = response
            .headers
            .iter()
            .filter(|(n, _)| n == "www-authenticate")
            .map(|(_, v)| v.trim())
            .collect();
        let digest = offered.iter().find_map(|v| {
            let (scheme, rest) = v.split_once(' ')?;
            if !scheme.eq_ignore_ascii_case("Digest") {
                return None;
            }
            let p = auth_params(rest);
            if p.get("algorithm")
                .is_some_and(|a| !a.eq_ignore_ascii_case("MD5"))
            {
                return None;
            }
            Some(Challenge::Digest {
                realm: p.get("realm").cloned().unwrap_or_default(),
                nonce: p.get("nonce").cloned()?,
                opaque: p.get("opaque").cloned(),
                qop: p
                    .get("qop")
                    .is_some_and(|q| q.split(',').any(|t| t.trim() == "auth")),
                count: 0,
                algorithm: p.contains_key("algorithm"),
            })
        });
        let basic = || {
            offered
                .iter()
                .any(|v| v.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("Basic")))
                .then_some(Challenge::Basic)
        };
        self.challenge = digest.or_else(basic);
        self.challenge.is_some()
    }
}

fn md5_hex(parts: &[&str]) -> String {
    let mut h = Md5::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            h.update(b":");
        }
        h.update(p.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Parameters of a challenge (`key="value", key=value`).
fn auth_params(s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let after = after.trim_start();
        let (value, tail) = match after.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => after.split_once(',').unwrap_or((after, "")),
        };
        out.insert(key.trim().to_ascii_lowercase(), value.trim().to_owned());
        rest = tail.trim_start_matches([',', ' ', '\t']);
    }
    out
}

/// An RTSP connection waiting for each answer (until PLAY).
struct Conn {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    cseq: u32,
    auth: Auth,
    session: Option<String>,
    timeout: Duration,
}

impl Conn {
    async fn connect(target: &RtspTarget, timeout: Duration) -> Result<Self, BackchannelError> {
        let host = host(target)?;
        let port = target.url().port().unwrap_or(554);
        let stream = tokio::time::timeout(timeout, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| BackchannelError::Timeout("connection"))??;
        stream.set_nodelay(true)?;
        let (reader, writer) = stream.into_split();
        Ok(Self {
            reader: BufReader::new(reader),
            writer,
            cseq: 0,
            auth: Auth {
                credentials: target.credentials().cloned(),
                challenge: None,
            },
            session: None,
            timeout,
        })
    }

    /// DESCRIBE asking for the backchannel; its stream, if usable.
    async fn describe(&mut self, url: &str) -> Result<Described, BackchannelError> {
        let r = self
            .request(
                "DESCRIBE",
                url,
                &[("Accept", "application/sdp"), ("Require", REQUIRE)],
            )
            .await?;
        if r.status != 200 {
            return Err(BackchannelError::Status {
                method: "DESCRIBE",
                status: r.status,
            });
        }
        let base = r
            .header("content-base")
            .or_else(|| r.header("content-location"))
            .unwrap_or(url)
            .to_owned();
        parse_sdp(&r.body, &base)
    }

    /// SETUP of the backchannel stream over this connection; the session
    /// (kept for the next requests) and the interleaved channel to send on.
    async fn setup(&mut self, described: &Described) -> Result<(String, u8), BackchannelError> {
        let setup = self
            .request(
                "SETUP",
                &described.control,
                &[
                    ("Transport", "RTP/AVP/TCP;unicast;interleaved=0-1"),
                    ("Require", REQUIRE),
                ],
            )
            .await?;
        if setup.status != 200 {
            return Err(BackchannelError::Status {
                method: "SETUP",
                status: setup.status,
            });
        }
        let session_id = setup
            .header("session")
            .and_then(|s| s.split(';').next())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .ok_or(BackchannelError::Protocol("no session in the SETUP answer"))?;
        let channel = setup
            .header("transport")
            .and_then(interleaved_channel)
            .unwrap_or(0);
        self.session = Some(session_id.clone());
        Ok((session_id, channel))
    }

    /// Sends a request and reads its answer, answering one authentication
    /// challenge on the same connection.
    async fn request(
        &mut self,
        method: &'static str,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Response, BackchannelError> {
        let mut retried = false;
        loop {
            self.cseq += 1;
            let mut req = format!(
                "{method} {url} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: RustNVR\r\n",
                self.cseq
            );
            if let Some(a) = self.auth.header(method, url) {
                req.push_str(&format!("Authorization: {a}\r\n"));
            }
            if let Some(s) = &self.session {
                req.push_str(&format!("Session: {s}\r\n"));
            }
            for (name, value) in headers {
                req.push_str(&format!("{name}: {value}\r\n"));
            }
            req.push_str("\r\n");
            let response = tokio::time::timeout(self.timeout, async {
                self.writer.write_all(req.as_bytes()).await?;
                self.read_response().await
            })
            .await
            .map_err(|_| BackchannelError::Timeout(method))??;
            if response.status == 401 && !retried && self.auth.credentials.is_some() {
                retried = true;
                if self.auth.take_challenge(&response) {
                    continue;
                }
            }
            return Ok(response);
        }
    }

    /// The next answer, skipping interleaved data.
    async fn read_response(&mut self) -> Result<Response, BackchannelError> {
        loop {
            let next = self.reader.fill_buf().await?.first().copied();
            match next {
                None => return Err(BackchannelError::Protocol("connection closed")),
                Some(b'$') => {
                    let mut head = [0u8; 4];
                    self.reader.read_exact(&mut head).await?;
                    let length = u64::from(u16::from_be_bytes([head[2], head[3]]));
                    let mut skipped = (&mut self.reader).take(length);
                    tokio::io::copy(&mut skipped, &mut tokio::io::sink()).await?;
                }
                Some(_) => break,
            }
        }
        let mut status = None;
        let mut headers = Vec::new();
        let mut read = 0;
        loop {
            let mut line = String::new();
            let n = self.reader.read_line(&mut line).await?;
            read += n;
            if n == 0 || read > MAX_RESPONSE {
                return Err(BackchannelError::Protocol("truncated answer"));
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if status.is_none() {
                status = line
                    .strip_prefix("RTSP/1.0 ")
                    .and_then(|r| r.split(' ').next())
                    .and_then(|c| c.parse::<u16>().ok());
                if status.is_none() {
                    return Err(BackchannelError::Protocol("not an RTSP answer"));
                }
            } else if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
        let length = headers
            .iter()
            .find(|(n, _)| n == "content-length")
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0);
        if length > MAX_RESPONSE {
            return Err(BackchannelError::Protocol("answer too long"));
        }
        let mut body = vec![0u8; length];
        self.reader.read_exact(&mut body).await?;
        Ok(Response {
            status: status.ok_or(BackchannelError::Protocol("empty answer"))?,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }
}

/// One media section of an SDP.
#[derive(Default)]
struct Media {
    kind: String,
    payload_types: Vec<u8>,
    /// Payload type → (encoding name, clock rate).
    rtpmap: HashMap<u8, (String, u32)>,
    sendonly: bool,
    control: Option<String>,
}

/// The backchannel stream of an SDP (`a=sendonly` audio), with the URLs of
/// the stream and of the presentation resolved against `base`.
fn parse_sdp(sdp: &str, base: &str) -> Result<Described, BackchannelError> {
    let mut session_control = None;
    let mut medias: Vec<Media> = Vec::new();
    for line in sdp.lines().map(str::trim) {
        if let Some(m) = line.strip_prefix("m=") {
            let mut parts = m.split_whitespace();
            let kind = parts.next().unwrap_or_default().to_owned();
            let payload_types = parts.skip(2).filter_map(|p| p.parse().ok()).collect();
            medias.push(Media {
                kind,
                payload_types,
                ..Media::default()
            });
        } else if let Some(a) = line.strip_prefix("a=") {
            let control = a.strip_prefix("control:").map(|c| c.trim().to_owned());
            match medias.last_mut() {
                None => session_control = session_control.or(control),
                Some(m) if control.is_some() => m.control = control,
                Some(m) if a == "sendonly" => m.sendonly = true,
                Some(m) => {
                    if let Some((pt, rest)) =
                        a.strip_prefix("rtpmap:").and_then(|r| r.split_once(' '))
                        && let Ok(pt) = pt.trim().parse::<u8>()
                    {
                        let mut it = rest.trim().split('/');
                        let name = it.next().unwrap_or_default().to_ascii_lowercase();
                        let rate = it.next().and_then(|r| r.parse().ok()).unwrap_or(0);
                        m.rtpmap.insert(pt, (name, rate));
                    }
                }
            }
        }
    }
    let back = medias
        .iter()
        .find(|m| m.kind == "audio" && m.sendonly)
        .ok_or(BackchannelError::NotOffered)?;
    let mut offered = Vec::new();
    for &pt in &back.payload_types {
        let (name, rate) = back.rtpmap.get(&pt).cloned().unwrap_or_else(|| match pt {
            0 => ("pcmu".to_owned(), RATE),
            8 => ("pcma".to_owned(), RATE),
            _ => (format!("payload {pt}"), 0),
        });
        if let Some(law) = Law::from_encoding(&name)
            && rate == RATE
        {
            return Ok(Described {
                offer: Offer {
                    law,
                    payload_type: pt,
                },
                control: resolve(base, back.control.as_deref()),
                session: resolve(base, session_control.as_deref()),
            });
        }
        offered.push(if rate > 0 {
            format!("{name}/{rate}")
        } else {
            name
        });
    }
    Err(BackchannelError::Unsupported(offered.join(", ")))
}

/// A control URL of the SDP, resolved against the base URL (RFC 2326
/// § C.1.1: absolute, `*` for the base itself, or relative to it).
fn resolve(base: &str, control: Option<&str>) -> String {
    match control.map(str::trim) {
        None | Some("") | Some("*") => base.to_owned(),
        Some(c)
            if c.get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("rtsp://")) =>
        {
            c.to_owned()
        }
        Some(c) => format!(
            "{}/{}",
            base.trim_end_matches('/'),
            c.trim_start_matches('/')
        ),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use rustnvr_core::Secret;
    use tokio::net::TcpListener;

    /// Like the SDP of a Reolink doorbell asked for its backchannel.
    const REOLINK: &str = "v=0\r\no=- 1 1 IN IP4 192.0.2.1\r\ns=Session\r\nt=0 0\r\n\
        a=control:*\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\na=recvonly\r\n\
        a=control:track1\r\nm=audio 0 RTP/AVP 97\r\na=rtpmap:97 MPEG4-GENERIC/16000\r\n\
        a=recvonly\r\na=control:track2\r\nm=audio 0 RTP/AVP 0\r\na=control:track3\r\n\
        a=rtpmap:0 PCMU/8000\r\na=sendonly\r\n";

    /// Like the SDP of an EZVIZ: absolute controls, PCMU or AAC.
    const EZVIZ: &str = "v=0\r\nm=video 0 RTP/AVP 96\r\n\
        a=control:rtsp://192.0.2.2:554/live?trackID=1\r\na=rtpmap:96 H265/90000\r\n\
        m=audio 0 RTP/AVP 104\r\na=recvonly\r\na=control:rtsp://192.0.2.2:554/live?trackID=2\r\n\
        a=rtpmap:104 mpeg4-generic/16000/1\r\nm=audio 0 RTP/AVP 0 104\r\n\
        a=rtpmap:0 PCMU/8000/1\r\na=sendonly\r\na=control:rtsp://192.0.2.2:554/live?trackID=4\r\n\
        a=rtpmap:104 mpeg4-generic/16000/1\r\n";

    #[test]
    fn the_backchannel_stream_is_found_in_the_sdp() {
        let d = parse_sdp(REOLINK, "rtsp://192.0.2.1:554/main/").unwrap();
        assert_eq!(
            d.offer,
            Offer {
                law: Law::Mu,
                payload_type: 0
            }
        );
        assert_eq!(d.control, "rtsp://192.0.2.1:554/main/track3");
        assert_eq!(d.session, "rtsp://192.0.2.1:554/main/");

        let d = parse_sdp(EZVIZ, "rtsp://192.0.2.2:554/live").unwrap();
        assert_eq!(d.offer.law, Law::Mu);
        assert_eq!(d.control, "rtsp://192.0.2.2:554/live?trackID=4");
        assert_eq!(d.session, "rtsp://192.0.2.2:554/live");

        // Without the backchannel (no `a=sendonly` audio), or another codec.
        let plain = REOLINK.replace("a=sendonly\r\n", "");
        assert!(matches!(
            parse_sdp(&plain, "rtsp://h/"),
            Err(BackchannelError::NotOffered)
        ));
        let aac = "m=audio 0 RTP/AVP 104\r\na=rtpmap:104 mpeg4-generic/16000/1\r\na=sendonly\r\n";
        match parse_sdp(aac, "rtsp://h/") {
            Err(BackchannelError::Unsupported(s)) => assert_eq!(s, "mpeg4-generic/16000"),
            _ => panic!("AAC only is not usable"),
        }
        // A-law announced by its static payload type only.
        let pcma = "m=audio 0 RTP/AVP 8\r\na=sendonly\r\n";
        assert_eq!(parse_sdp(pcma, "rtsp://h/").unwrap().offer.law, Law::A);
    }

    #[test]
    fn rtp_packets_carry_g711_after_the_interleaved_header() {
        let offer = Offer {
            law: Law::Mu,
            payload_type: 0,
        };
        let p = rtp_packet(2, offer, true, 7, 1000, 0xabcd_ef01, &[0; PACKET_SAMPLES]);
        assert_eq!(p.len(), 4 + 12 + PACKET_SAMPLES);
        assert_eq!(&p[..4], &[b'$', 2, 0, 172]);
        assert_eq!(p[4], 0x80);
        assert_eq!(p[5], 0x80, "marker on the first packet, payload type 0");
        assert_eq!(&p[6..8], &7u16.to_be_bytes());
        assert_eq!(&p[8..12], &1000u32.to_be_bytes());
        assert_eq!(&p[12..16], &0xabcd_ef01u32.to_be_bytes());
        assert!(p[16..].iter().all(|&b| b == 0xff), "µ-law silence");
        assert_eq!(
            interleaved_channel("RTP/AVP/TCP;unicast;interleaved=4-5"),
            Some(4)
        );
        assert_eq!(interleaved_channel("RTP/AVP/TCP;unicast"), None);
    }

    /// Reads one RTSP request from a test camera's side.
    async fn read_request(r: &mut BufReader<OwnedReadHalf>) -> (String, Vec<String>) {
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            let line = line.trim_end().to_owned();
            if line.is_empty() {
                break;
            }
            lines.push(line);
        }
        let first = lines.remove(0);
        (first, lines)
    }

    fn cseq(headers: &[String]) -> String {
        headers
            .iter()
            .find_map(|h| h.strip_prefix("CSeq: "))
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn talks_to_a_camera_asking_for_digest_on_one_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let camera = tokio::spawn(async move {
            // One connection only: the nonce belongs to it.
            let (socket, _) = listener.accept().await.unwrap();
            let (r, mut w) = socket.into_split();
            let mut r = BufReader::new(r);
            let (line, h) = read_request(&mut r).await;
            assert!(line.starts_with("DESCRIBE "));
            assert!(
                h.iter()
                    .any(|x| x == "Require: www.onvif.org/ver20/backchannel")
            );
            w.write_all(
                format!(
                    "RTSP/1.0 401 Unauthorized\r\nCSeq: {}\r\n\
                     WWW-Authenticate: Digest realm=\"cam\", nonce=\"n1\"\r\n\r\n",
                    cseq(&h)
                )
                .as_bytes(),
            )
            .await
            .unwrap();
            let (line, h) = read_request(&mut r).await;
            assert!(line.starts_with("DESCRIBE "));
            let auth = h.iter().find(|x| x.starts_with("Authorization: ")).unwrap();
            let uri = format!("rtsp://127.0.0.1:{port}/main");
            let ha1 = md5_hex(&["admin", "cam", "s3cret"]);
            let expected = md5_hex(&[&ha1, "n1", &md5_hex(&["DESCRIBE", &uri])]);
            assert!(auth.contains(&format!("response=\"{expected}\"")), "{auth}");
            // Not named by the challenge: not named back (Reolink and EZVIZ
            // refuse the answer otherwise).
            assert!(!auth.contains("algorithm"), "{auth}");
            w.write_all(
                format!(
                    "RTSP/1.0 200 OK\r\nCSeq: {}\r\nContent-Base: {uri}/\r\n\
                     Content-Length: {}\r\n\r\n{REOLINK}",
                    cseq(&h),
                    REOLINK.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
            let (line, h) = read_request(&mut r).await;
            assert_eq!(line, format!("SETUP {uri}/track3 RTSP/1.0"));
            assert!(h.iter().any(|x| x.starts_with("Authorization: Digest")));
            w.write_all(
                format!(
                    "RTSP/1.0 200 OK\r\nCSeq: {}\r\nSession: 12345678;timeout=60\r\n\
                     Transport: RTP/AVP/TCP;unicast;interleaved=4-5\r\n\r\n",
                    cseq(&h)
                )
                .as_bytes(),
            )
            .await
            .unwrap();
            let (line, h) = read_request(&mut r).await;
            assert_eq!(line, format!("PLAY {uri}/ RTSP/1.0"));
            assert!(h.iter().any(|x| x == "Session: 12345678"));
            // RTCP sent before the answer is skipped.
            w.write_all(&[b'$', 5, 0, 2, 0xaa, 0xbb]).await.unwrap();
            w.write_all(format!("RTSP/1.0 200 OK\r\nCSeq: {}\r\n\r\n", cseq(&h)).as_bytes())
                .await
                .unwrap();
            // Then the sound: two packets of 20 ms on channel 4.
            let mut packets = Vec::new();
            for _ in 0..2 {
                let mut head = [0u8; 4];
                r.read_exact(&mut head).await.unwrap();
                assert_eq!(head[0], b'$');
                assert_eq!(head[1], 4);
                let mut p = vec![0u8; usize::from(u16::from_be_bytes([head[2], head[3]]))];
                r.read_exact(&mut p).await.unwrap();
                packets.push(p);
            }
            let (line, _) = read_request(&mut r).await;
            assert!(line.starts_with("TEARDOWN "));
            packets
        });

        let target = RtspTarget::parse(
            &format!("rtsp://127.0.0.1:{port}/main"),
            Some("admin"),
            Some(Secret::new("s3cret".to_owned())),
        )
        .unwrap();
        let mut back = Backchannel::open(&target, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(back.offer().law, Law::Mu);
        // 300 samples: one packet now, the rest waits for more.
        back.send(&[1000; 300]).await.unwrap();
        back.send(&[1000; 20]).await.unwrap();
        back.close().await;
        let packets = camera.await.unwrap();
        assert_eq!(packets[0].len(), 12 + PACKET_SAMPLES);
        assert_eq!(packets[0][1], 0x80, "marker, PCMU");
        assert_eq!(packets[1][1], 0x00);
        let seq = |p: &[u8]| u16::from_be_bytes([p[2], p[3]]);
        assert_eq!(seq(&packets[1]), seq(&packets[0]).wrapping_add(1));
        let ts = |p: &[u8]| u32::from_be_bytes([p[4], p[5], p[6], p[7]]);
        assert_eq!(ts(&packets[1]), ts(&packets[0]).wrapping_add(160));
        assert!(packets[0][12..].iter().all(|&b| b == Law::Mu.encode(1000)));
    }

    /// A camera without authentication that announces its backchannel and
    /// answers SETUP with `status`; the requests it got.
    async fn camera_answering_setup(
        status: &'static str,
    ) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let camera = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let (r, mut w) = socket.into_split();
            let mut r = BufReader::new(r);
            let mut seen = Vec::new();
            loop {
                let mut first = String::new();
                if r.read_line(&mut first).await.unwrap_or(0) == 0 {
                    return seen;
                }
                let mut h = Vec::new();
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).await.unwrap();
                    let line = line.trim_end().to_owned();
                    if line.is_empty() {
                        break;
                    }
                    h.push(line);
                }
                let method = first.split(' ').next().unwrap_or_default().to_owned();
                let answer = match method.as_str() {
                    "DESCRIBE" => format!(
                        "RTSP/1.0 200 OK\r\nCSeq: {}\r\nContent-Length: {}\r\n\r\n{EZVIZ}",
                        cseq(&h),
                        EZVIZ.len()
                    ),
                    "SETUP" => format!(
                        "RTSP/1.0 {status}\r\nCSeq: {}\r\nSession: 42\r\n\r\n",
                        cseq(&h)
                    ),
                    _ => format!("RTSP/1.0 200 OK\r\nCSeq: {}\r\n\r\n", cseq(&h)),
                };
                seen.push(method);
                w.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        (port, camera)
    }

    #[tokio::test]
    async fn a_backchannel_announced_but_refused_is_not_offered() {
        // Like the EZVIZ H8c: announced in the DESCRIBE, SETUP refused (500).
        let (port, camera) = camera_answering_setup("500 Internal Server Error").await;
        let target =
            RtspTarget::parse(&format!("rtsp://127.0.0.1:{port}/live"), None, None).unwrap();
        match offer(&target, Duration::from_secs(5)).await {
            Err(BackchannelError::Status { method, status }) => {
                assert_eq!((method, status), ("SETUP", 500));
            }
            other => panic!("refused SETUP: {other:?}"),
        }
        assert_eq!(camera.await.unwrap(), ["DESCRIBE", "SETUP"]);

        // Accepted: offered, and torn down at once (no PLAY, no sound).
        let (port, camera) = camera_answering_setup("200 OK").await;
        let target =
            RtspTarget::parse(&format!("rtsp://127.0.0.1:{port}/live"), None, None).unwrap();
        let offered = offer(&target, Duration::from_secs(5)).await.unwrap();
        assert_eq!(offered.law, Law::Mu);
        assert_eq!(camera.await.unwrap(), ["DESCRIBE", "SETUP", "TEARDOWN"]);
    }
}
