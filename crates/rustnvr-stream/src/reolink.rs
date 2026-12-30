//! Speaking through a Reolink camera with its own protocol (« Baichuan »,
//! TCP port 9000), for the models with a loudspeaker that announce no ONVIF
//! backchannel (an E1 Pro).
//!
//! One connection of its own, like [`crate::backchannel`]: log in, read what
//! the loudspeaker takes ([`Ability`]), open it, send IMA ADPCM blocks, close
//! it. Recording never depends on it.
//!
//! A message is a header of 20 or 24 bytes (little-endian), then an optional
//! XML « extension » and a payload: XML, or the sound. The XML is obscured
//! (XOR) or encrypted (AES-128 CFB) as the camera asked at login; the sound
//! is sent as it is. Nothing here logs the credentials or their hashes.

use crate::backchannel::{BackchannelError, RATE, host};
use aes::Aes128;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use md5::{Digest as _, Md5};
use rustnvr_core::RtspTarget;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// What the interface shows for these cameras.
pub const CODEC: &str = "ADPCM (Reolink)";

/// Port of the protocol.
const PORT: u16 = 9000;
const MAGIC: [u8; 4] = [0xf0, 0xde, 0xbc, 0x0a];
/// Class of the first message (header of 20 bytes).
const CLASS_HELLO: u16 = 0x6514;
/// Class of the other requests (header of 24 bytes).
const CLASS_REQUEST: u16 = 0x6414;
/// Class of most answers (header of 24 bytes).
const CLASS_ANSWER: u16 = 0x0000;

const LOGIN: u32 = 1;
const LOGOUT: u32 = 2;
const TALK_ABILITY: u32 = 10;
const TALK_RESET: u32 = 11;
/// What the camera is able to do, in general.
const SUPPORT: u32 = 199;
const TALK_CONFIG: u32 = 201;
const TALK_SOUND: u32 = 202;

/// Status of an accepted request.
const OK: u16 = 200;
/// The loudspeaker is in use, or was not closed the last time.
const BUSY: u16 = 422;

/// Longest message read from the camera.
const MAX_MESSAGE: usize = 1024 * 1024;
/// A camera that is not a Reolink is found out this quickly.
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
/// Closing the loudspeaker cuts what it still holds: wait this long first.
const LAST_SOUND: Duration = Duration::from_millis(150);

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n";
const AES_IV: [u8; 16] = *b"0123456789abcdef";

/// Whether the camera of `target` is a Reolink whose loudspeaker RustNVR can
/// use; false when it does not speak this protocol. No sound is sent.
pub(crate) async fn available(
    target: &RtspTarget,
    timeout: Duration,
) -> Result<bool, BackchannelError> {
    available_on(target, PORT, timeout).await
}

async fn available_on(
    target: &RtspTarget,
    port: u16,
    timeout: Duration,
) -> Result<bool, BackchannelError> {
    let Some(mut conn) = Conn::login(target, port, timeout).await? else {
        return Ok(false);
    };
    let ability = conn.ability().await;
    conn.logout().await;
    ability.map(|_| true)
}

/// An open loudspeaker of a Reolink camera.
pub struct ReolinkTalk {
    writer: OwnedWriteHalf,
    /// Reads and drops the answers of the camera, so that its side of the
    /// connection never fills up.
    drain: tokio::task::JoinHandle<()>,
    seal: Seal,
    number: u16,
    /// Number shared by the messages of the sound.
    sound_number: u16,
    upsampler: Upsampler,
    coder: Adpcm,
    /// Bytes of ADPCM per block, without the 4 bytes of its state.
    block_bytes: usize,
    pending: Vec<i16>,
    timeout: Duration,
}

impl std::fmt::Debug for ReolinkTalk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReolinkTalk")
            .field("block_bytes", &self.block_bytes)
            .finish_non_exhaustive()
    }
}

impl ReolinkTalk {
    /// Opens the loudspeaker of the camera of `target`. `None`: it does not
    /// speak this protocol.
    pub(crate) async fn open(
        target: &RtspTarget,
        timeout: Duration,
    ) -> Result<Option<Self>, BackchannelError> {
        Self::open_on(target, PORT, timeout).await
    }

    async fn open_on(
        target: &RtspTarget,
        port: u16,
        timeout: Duration,
    ) -> Result<Option<Self>, BackchannelError> {
        let Some(mut conn) = Conn::login(target, port, timeout).await? else {
            return Ok(None);
        };
        let ability = conn.ability().await?;
        let config = ability.config();
        let mut status = conn.request(TALK_CONFIG, Some(&config)).await?.status;
        if status == BUSY {
            // Often a session that was not closed (a lost connection): the
            // camera waits for this reset. Once only.
            conn.request(TALK_RESET, None).await?;
            status = conn.request(TALK_CONFIG, Some(&config)).await?.status;
        }
        if status != OK {
            return Err(refused("opening the loudspeaker", status));
        }
        let sound_number = conn.next_number();
        let Conn {
            mut reader,
            writer,
            seal,
            number,
            ..
        } = conn;
        let drain = tokio::spawn(async move {
            let _ = tokio::io::copy(&mut reader, &mut tokio::io::sink()).await;
        });
        Ok(Some(Self {
            writer,
            drain,
            seal,
            number,
            sound_number,
            upsampler: Upsampler::new(ability.rate / RATE),
            coder: Adpcm::default(),
            block_bytes: ability.length_per_encoder / 2,
            pending: Vec::new(),
            timeout,
        }))
    }

    /// Sends 16-bit mono samples at 8 kHz ([`RATE`]); less than a block (64 ms
    /// for an E1 Pro) waits for the next call.
    pub(crate) async fn send(&mut self, samples: &[i16]) -> Result<(), BackchannelError> {
        self.upsampler.run(samples, &mut self.pending);
        let per_block = samples_per_block(self.block_bytes);
        let full = self.pending.len() / per_block * per_block;
        if full == 0 {
            return Ok(());
        }
        let mut out = Vec::new();
        for block in self.pending[..full].chunks_exact(per_block) {
            let packet = sound_packet(&self.coder.block(block));
            out.extend_from_slice(&message(
                TALK_SOUND,
                self.sound_number,
                0,
                CLASS_REQUEST,
                &self.seal.close(extension(true).as_bytes()),
                &packet,
            ));
        }
        self.pending.drain(..full);
        self.write(&out).await
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), BackchannelError> {
        tokio::time::timeout(self.timeout, self.writer.write_all(bytes))
            .await
            .map_err(|_| BackchannelError::Timeout("sending the sound"))??;
        Ok(())
    }

    /// Sends what is left, closes the loudspeaker and logs out.
    pub(crate) async fn close(mut self) {
        let per_block = samples_per_block(self.block_bytes);
        if !self.pending.is_empty() {
            self.pending.resize(per_block, 0);
            let _ = self.send(&[]).await;
        }
        tokio::time::sleep(LAST_SOUND).await;
        let reset = message(
            TALK_RESET,
            self.number.wrapping_add(1),
            0,
            CLASS_REQUEST,
            &self.seal.close(extension(false).as_bytes()),
            &[],
        );
        let _ = self.write(&reset).await;
        let _ = self
            .write(&logout_message(&self.seal, self.number.wrapping_add(2)))
            .await;
        let _ = self.writer.shutdown().await;
        // Leave the camera the time to read them before the connection goes.
        let _ = tokio::time::timeout(Duration::from_secs(1), &mut self.drain).await;
    }
}

impl Drop for ReolinkTalk {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

fn refused(step: &'static str, status: u16) -> BackchannelError {
    BackchannelError::Refused { step, status }
}

/// What the loudspeaker takes, as the camera says it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ability {
    rate: u32,
    precision: String,
    /// Samples per block, in the words of the camera: twice the bytes of
    /// ADPCM of a block.
    length_per_encoder: usize,
    track: String,
    duplex: String,
    stream_mode: String,
}

impl Ability {
    fn parse(xml: &str) -> Result<Self, BackchannelError> {
        const UNCLEAR: BackchannelError =
            BackchannelError::Protocol("the sound its loudspeaker takes is unclear");
        let mut kinds = Vec::new();
        let mut rest = xml;
        while let Some((config, after)) = element(rest, "audioConfig") {
            rest = after;
            let kind = value(config, "audioType").unwrap_or_default();
            if kind != "adpcm" {
                kinds.push(kind.to_owned());
                continue;
            }
            let number = |name| value(config, name).and_then(|v| v.parse::<u32>().ok());
            let rate = number("sampleRate").ok_or(UNCLEAR)?;
            let length = number("lengthPerEncoder").ok_or(UNCLEAR)?;
            if !rate.is_multiple_of(RATE) || !(RATE..=6 * RATE).contains(&rate) {
                return Err(BackchannelError::Unsupported(format!("adpcm/{rate}")));
            }
            if !(16..=8192).contains(&length) || !length.is_multiple_of(4) {
                return Err(UNCLEAR);
            }
            return Ok(Self {
                rate,
                precision: text(config, "samplePrecision", "16"),
                length_per_encoder: length as usize,
                track: text(config, "soundTrack", "mono"),
                duplex: text(xml, "duplex", "FDX"),
                stream_mode: text(xml, "audioStreamMode", "followVideoStream"),
            });
        }
        if kinds.is_empty() {
            return Err(BackchannelError::NotOffered);
        }
        Err(BackchannelError::Unsupported(kinds.join(", ")))
    }

    /// The request opening the loudspeaker with these values.
    fn config(&self) -> String {
        format!(
            "{XML_HEAD}<body>\n<TalkConfig version=\"1.1\">\n<channelId>0</channelId>\n\
             <duplex>{}</duplex>\n<audioStreamMode>{}</audioStreamMode>\n<audioConfig>\n\
             <audioType>adpcm</audioType>\n<sampleRate>{}</sampleRate>\n\
             <samplePrecision>{}</samplePrecision>\n\
             <lengthPerEncoder>{}</lengthPerEncoder>\n<soundTrack>{}</soundTrack>\n\
             </audioConfig>\n</TalkConfig>\n</body>\n",
            self.duplex,
            self.stream_mode,
            self.rate,
            self.precision,
            self.length_per_encoder,
            self.track
        )
    }
}

/// Content of the first `<name …>…</name>` of `xml`, and what follows it.
fn element<'a>(xml: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let open = format!("<{name}");
    let mut rest = xml;
    loop {
        rest = &rest[rest.find(&open)? + open.len()..];
        // `<duplexList>` is not `<duplex>`.
        if rest.starts_with(['>', ' ']) {
            break;
        }
    }
    let (_, content) = rest.split_once('>')?;
    content.split_once(&format!("</{name}>"))
}

/// Text of the first `<name>` of `xml`, or `default`.
fn text(xml: &str, name: &str, default: &str) -> String {
    value(xml, name).unwrap_or(default).to_owned()
}

/// Text of the first `<name>` of `xml`.
fn value<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    element(xml, name)
        .map(|(text, _)| text.trim())
        .filter(|text| !text.is_empty() && !text.contains('<'))
}

fn extension(binary: bool) -> String {
    let binary = if binary {
        "<binaryData>1</binaryData>\n"
    } else {
        ""
    };
    format!(
        "{XML_HEAD}<Extension version=\"1.1\">\n{binary}<channelId>0</channelId>\n</Extension>\n"
    )
}

fn message(
    id: u32,
    number: u16,
    status: u16,
    class: u16,
    extension: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let mut m = Vec::with_capacity(24 + extension.len() + payload.len());
    m.extend_from_slice(&MAGIC);
    m.extend_from_slice(&id.to_le_bytes());
    // Our messages are a few kilobytes at most: these fit.
    m.extend_from_slice(&((extension.len() + payload.len()) as u32).to_le_bytes());
    // Channel and stream: 0, the camera itself.
    m.extend_from_slice(&[0, 0]);
    m.extend_from_slice(&number.to_le_bytes());
    m.extend_from_slice(&status.to_le_bytes());
    m.extend_from_slice(&class.to_le_bytes());
    if class != CLASS_HELLO {
        m.extend_from_slice(&(extension.len() as u32).to_le_bytes());
    }
    m.extend_from_slice(extension);
    m.extend_from_slice(payload);
    m
}

fn logout_message(seal: &Seal, number: u16) -> Vec<u8> {
    let xml = format!(
        "{XML_HEAD}<body>\n<LoginUser version=\"1.1\">\n<userVer>1</userVer>\n</LoginUser>\n</body>\n"
    );
    message(
        LOGOUT,
        number,
        0,
        CLASS_REQUEST,
        &[],
        &seal.close(xml.as_bytes()),
    )
}

/// One ADPCM block as the camera takes it.
fn sound_packet(block: &[u8]) -> Vec<u8> {
    // A block is 4100 bytes at most (`Ability::parse`): the lengths fit.
    let length = (block.len() as u16 + 4).to_le_bytes();
    let mut p = Vec::with_capacity(12 + block.len() + 8);
    p.extend_from_slice(b"01wb");
    p.extend_from_slice(&length);
    p.extend_from_slice(&length);
    p.extend_from_slice(&0x0100u16.to_le_bytes());
    p.extend_from_slice(&((block.len() as u16 - 4) / 2).to_le_bytes());
    p.extend_from_slice(block);
    p.resize(12 + block.len().next_multiple_of(8), 0);
    p
}

/// How the XML of the messages is protected, as the camera asked.
enum Seal {
    None,
    Xor,
    Aes([u8; 16]),
}

impl Seal {
    fn close(&self, xml: &[u8]) -> Vec<u8> {
        match self {
            Self::None => xml.to_vec(),
            Self::Xor => xor(xml, 0),
            Self::Aes(key) => cfb(key, AES_IV, xml, true),
        }
    }

    /// The XML of an answer. Some answers are obscured whatever was agreed:
    /// whichever reading gives XML is the right one.
    fn open(&self, data: Vec<u8>, channel: u8) -> String {
        let is_xml = |d: &[u8]| {
            [&b"<?xml"[..], b"<body", b"<Extension"]
                .iter()
                .any(|start| d.starts_with(start))
        };
        let clear = if data.is_empty() || is_xml(&data) {
            data
        } else {
            let read = xor(&data, channel);
            match self {
                Self::Aes(key) if !is_xml(&read) => cfb(key, AES_IV, &data, false),
                _ => read,
            }
        };
        String::from_utf8_lossy(&clear).into_owned()
    }
}

fn xor(data: &[u8], offset: u8) -> Vec<u8> {
    const KEY: [u8; 8] = [0x1f, 0x2d, 0x3c, 0x4b, 0x5a, 0x69, 0x78, 0xff];
    data.iter()
        .zip(KEY.iter().cycle().skip(usize::from(offset) % KEY.len()))
        .map(|(byte, key)| byte ^ key ^ offset)
        .collect()
}

/// AES-128 in CFB mode (segments of 128 bits), the last one possibly partial.
fn cfb(key: &[u8; 16], iv: [u8; 16], data: &[u8], encrypt: bool) -> Vec<u8> {
    let cipher = Aes128::new(&(*key).into());
    let mut register = iv;
    let mut out = Vec::with_capacity(data.len());
    for segment in data.chunks(16) {
        let mut block = aes::Block::from(register);
        cipher.encrypt_block(&mut block);
        for ((byte, stream), kept) in segment.iter().zip(block.iter()).zip(&mut register) {
            let done = byte ^ stream;
            out.push(done);
            *kept = if encrypt { done } else { *byte };
        }
    }
    out
}

/// MD5 as the protocol writes it: upper case, 31 characters.
fn hash(text: &str) -> String {
    let mut hex: String = Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    hex.truncate(31);
    hex
}

fn aes_key(nonce: &str, password: &str) -> [u8; 16] {
    let mut key = [0u8; 16];
    let hashed = hash(&format!("{nonce}-{password}"));
    for (k, b) in key.iter_mut().zip(hashed.bytes()) {
        *k = b;
    }
    key
}

/// An answer of the camera.
struct Answer {
    id: u32,
    number: u16,
    status: u16,
    xml: String,
}

/// A connection waiting for each answer (until the loudspeaker is open).
struct Conn {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    seal: Seal,
    number: u16,
    timeout: Duration,
}

impl Conn {
    /// Connects and logs in. `None` when nothing speaks this protocol there.
    async fn login(
        target: &RtspTarget,
        port: u16,
        timeout: Duration,
    ) -> Result<Option<Self>, BackchannelError> {
        let Some(credentials) = target.credentials() else {
            return Ok(None);
        };
        if other_channel(target.url().path()) {
            return Ok(None);
        }
        let host = host(target)?;
        let hello = tokio::time::timeout(
            HELLO_TIMEOUT.min(timeout),
            Self::hello(&host, port, timeout),
        );
        let Ok(Ok((mut conn, number, nonce, level))) = hello.await else {
            return Ok(None);
        };
        let password = credentials.password.expose();
        let xml = format!(
            "{XML_HEAD}<body>\n<LoginUser version=\"1.1\">\n<userName>{}</userName>\n\
             <password>{}</password>\n<userVer>1</userVer>\n</LoginUser>\n\
             <LoginNet version=\"1.1\">\n<type>LAN</type>\n<udpPort>0</udpPort>\n\
             </LoginNet>\n</body>\n",
            hash(&format!("{}{nonce}", credentials.username)),
            hash(&format!("{password}{nonce}")),
        );
        // The login itself is only obscured, whatever was agreed.
        let login = message(
            LOGIN,
            number,
            0,
            CLASS_REQUEST,
            &[],
            &xor(xml.as_bytes(), 0),
        );
        let answer = conn.exchange("login", &login, LOGIN, number).await?;
        if answer.status != OK {
            return Err(refused("login on port 9000", answer.status));
        }
        conn.seal = match level {
            0 => Seal::None,
            1 => Seal::Xor,
            _ => Seal::Aes(aes_key(&nonce, password)),
        };
        Ok(Some(conn))
    }

    /// The first exchange: the number used, the nonce and the protection the
    /// camera wants.
    async fn hello(
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<(Self, u16, String, u8), BackchannelError> {
        let stream = TcpStream::connect((host, port)).await?;
        stream.set_nodelay(true)?;
        let (reader, writer) = stream.into_split();
        let mut conn = Self {
            reader: BufReader::new(reader),
            writer,
            seal: Seal::Xor,
            number: 0,
            timeout,
        };
        let number = conn.next_number();
        // The status asks for « up to AES ».
        let hello = message(LOGIN, number, 0xdc12, CLASS_HELLO, &[], &[]);
        let answer = conn.exchange("hello", &hello, LOGIN, number).await?;
        let [level, mark] = answer.status.to_le_bytes();
        match value(&answer.xml, "nonce") {
            Some(nonce) if mark == 0xdd => Ok((conn, number, nonce.to_owned(), level)),
            _ => Err(BackchannelError::Protocol("not a Reolink login")),
        }
    }

    fn next_number(&mut self) -> u16 {
        self.number = self.number.wrapping_add(1);
        self.number
    }

    /// What the loudspeaker takes.
    async fn ability(&mut self) -> Result<Ability, BackchannelError> {
        // A camera without a loudspeaker (an RLC-410) may describe the sound
        // it would take all the same.
        let number = self.next_number();
        let request = message(SUPPORT, number, 0, CLASS_REQUEST, &[], &[]);
        let support = self
            .exchange("its abilities", &request, SUPPORT, number)
            .await?;
        if support.status == OK && cannot_talk(&support.xml) {
            return Err(BackchannelError::NotOffered);
        }
        let answer = self.request(TALK_ABILITY, None).await?;
        if answer.status != OK {
            return Err(refused("talking", answer.status));
        }
        Ability::parse(&answer.xml)
    }

    async fn request(
        &mut self,
        id: u32,
        payload: Option<&str>,
    ) -> Result<Answer, BackchannelError> {
        let number = self.next_number();
        let extension = self.seal.close(extension(false).as_bytes());
        let payload = payload.map_or_else(Vec::new, |p| self.seal.close(p.as_bytes()));
        let request = message(id, number, 0, CLASS_REQUEST, &extension, &payload);
        self.exchange("the Reolink request", &request, id, number)
            .await
    }

    /// Sends `request` and reads its answer, skipping what the camera says
    /// by itself (alarms).
    async fn exchange(
        &mut self,
        step: &'static str,
        request: &[u8],
        id: u32,
        number: u16,
    ) -> Result<Answer, BackchannelError> {
        tokio::time::timeout(self.timeout, async {
            self.writer.write_all(request).await?;
            loop {
                let answer = self.read().await?;
                if answer.id == id && answer.number == number {
                    return Ok(answer);
                }
            }
        })
        .await
        .map_err(|_| BackchannelError::Timeout(step))?
    }

    async fn read(&mut self) -> Result<Answer, BackchannelError> {
        let mut h = [0u8; 20];
        self.reader.read_exact(&mut h).await?;
        if h[..4] != MAGIC {
            return Err(BackchannelError::Protocol("not a Reolink message"));
        }
        let long = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        let short = |at: usize| u16::from_le_bytes([h[at], h[at + 1]]);
        let length = long(8) as usize;
        let extension = match short(18) {
            CLASS_REQUEST | CLASS_ANSWER => self.reader.read_u32_le().await? as usize,
            _ => 0,
        };
        if length > MAX_MESSAGE || extension > length {
            return Err(BackchannelError::Protocol("message too long"));
        }
        let mut body = vec![0u8; length];
        self.reader.read_exact(&mut body).await?;
        let payload = body.split_off(extension);
        Ok(Answer {
            id: long(4),
            number: short(14),
            status: short(16),
            xml: self.seal.open(payload, h[12]),
        })
    }

    /// Without waiting for the answer: closing the connection ends the
    /// session too.
    async fn logout(mut self) {
        let number = self.next_number();
        let bye = logout_message(&self.seal, number);
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            let _ = self.writer.write_all(&bye).await;
            let _ = self.writer.shutdown().await;
        })
        .await;
    }
}

/// Whether the abilities of a camera say it cannot talk. One that says
/// nothing of it is given the benefit of the doubt.
fn cannot_talk(support: &str) -> bool {
    let says = |name| value(support, name).and_then(|v| v.parse::<u32>().ok());
    says("audioTalk") == Some(0) && says("ipcAudioTalk").unwrap_or(0) == 0
}

/// Whether an RTSP path is another channel than the first (`Preview_02_main`):
/// a Reolink recorder, where channel 0 would be the wrong camera.
fn other_channel(path: &str) -> bool {
    path.to_ascii_lowercase()
        .split_once("preview_")
        .and_then(|(_, rest)| rest.split('_').next()?.parse::<u32>().ok())
        .is_some_and(|channel| channel > 1)
}

/// Raises 8 kHz sound to a multiple of it, in straight lines.
struct Upsampler {
    factor: i32,
    last: i32,
}

impl Upsampler {
    fn new(factor: u32) -> Self {
        // 6 at most (`Ability::parse`).
        Self {
            factor: factor.clamp(1, 6) as i32,
            last: 0,
        }
    }

    fn run(&mut self, samples: &[i16], out: &mut Vec<i16>) {
        for &sample in samples {
            let next = i32::from(sample);
            for step in 1..=self.factor {
                // Between two 16-bit values: fits.
                out.push((self.last + (next - self.last) * step / self.factor) as i16);
            }
            self.last = next;
        }
    }
}

/// Samples in a block of `bytes` of ADPCM: two per byte, and the one its
/// state starts from.
fn samples_per_block(bytes: usize) -> usize {
    bytes * 2 + 1
}

/// IMA ADPCM coder. Each block starts with the state of the decoder.
#[derive(Default)]
struct Adpcm {
    index: usize,
}

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

impl Adpcm {
    /// One block from an odd number of samples ([`samples_per_block`]).
    fn block(&mut self, samples: &[i16]) -> Vec<u8> {
        let Some((&first, rest)) = samples.split_first() else {
            return Vec::new();
        };
        let mut predicted = i32::from(first);
        let mut out = Vec::with_capacity(4 + rest.len() / 2);
        out.extend_from_slice(&first.to_le_bytes());
        // 88 at most.
        out.extend_from_slice(&[self.index as u8, 0]);
        for pair in rest.chunks(2) {
            // The first sample of a byte is in its low half.
            let mut byte = 0;
            for (i, &sample) in pair.iter().enumerate() {
                byte |= self.code(i32::from(sample), &mut predicted) << (4 * i);
            }
            out.push(byte);
        }
        out
    }

    fn code(&mut self, sample: i32, predicted: &mut i32) -> u8 {
        let step = STEPS[self.index];
        let negative = sample < *predicted;
        let mut left = (sample - *predicted).abs();
        let mut change = step >> 3;
        let mut code = 0u8;
        for (bit, part) in [(4, step), (2, step >> 1), (1, step >> 2)] {
            if left >= part {
                code |= bit;
                left -= part;
                change += part;
            }
        }
        self.index = if code < 4 {
            self.index.saturating_sub(1)
        } else {
            (self.index + 2 * usize::from(code - 3)).min(STEPS.len() - 1)
        };
        let next = if negative {
            *predicted - change
        } else {
            *predicted + change
        };
        *predicted = next.clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        if negative { code | 8 } else { code }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use rustnvr_core::Secret;
    use tokio::net::TcpListener;

    const NONCE: &str = "abc-123-nonce";
    const PASSWORD: &str = "p@ss&word";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Values of the trial program that made a real E1 Pro ring (30/12).
    #[test]
    fn hashes_and_protection_are_those_a_camera_accepted() {
        assert_eq!(
            hash(&format!("admin{NONCE}")),
            "21DBBF6E8F84BCE6970374ACD70807A"
        );
        let key = aes_key(NONCE, PASSWORD);
        assert_eq!(&key, b"7C7A17AF748138FA");
        let text = b"<Extension version=\"1.1\">";
        assert_eq!(
            hex(&xor(text, 0)),
            "2368443f3f070b9670431c3d3f1b0b96704301696b4749dd21"
        );
        assert_eq!(
            hex(&xor(text, 3)),
            "741c120f99725d5627374a0d996e5d5627375759cd321f1d76"
        );
        let closed = cfb(&key, AES_IV, text, true);
        assert_eq!(
            hex(&closed),
            "8b497724ba1ca06016db1e065680bb33f620d712128dd26b28"
        );
        assert_eq!(cfb(&key, AES_IV, &closed, false), text);
    }

    /// NIST SP 800-38A, F.3.13 (CFB128-AES128, first two segments).
    #[test]
    fn aes_cfb_is_the_standard_one() {
        let key = 0x2b7e_1516_28ae_d2a6_abf7_1588_09cf_4f3c_u128.to_be_bytes();
        let iv = 0x0001_0203_0405_0607_0809_0a0b_0c0d_0e0f_u128.to_be_bytes();
        let mut clear = 0x6bc1_bee2_2e40_9f96_e93d_7e11_7393_172a_u128
            .to_be_bytes()
            .to_vec();
        clear.extend_from_slice(&0xae2d_8a57_1e03_ac9c_9eb7_6fac_45af_8e51_u128.to_be_bytes());
        assert_eq!(
            hex(&cfb(&key, iv, &clear, true)),
            "3b3fd92eb72dad20333449f8e83cfb4ac8a64537a0b3a93fcde3cdad9f1ce58b"
        );
    }

    /// The same blocks as the trial program, the state kept between them.
    #[test]
    fn adpcm_blocks_are_those_a_camera_played() {
        let samples: Vec<i16> = (0..66)
            .map(|i: i32| (i * i * 37 % 20_001 - 10_000) as i16)
            .collect();
        let mut coder = Adpcm::default();
        assert_eq!(samples_per_block(16), 33);
        assert_eq!(
            hex(&coder.block(&samples[..33])),
            "f0d800007777773334445333443344f3af112021"
        );
        assert_eq!(
            hex(&coder.block(&samples[33..])),
            "13da4200223334f31e11f100110e01d101111d10"
        );
    }

    #[test]
    fn sound_packets_are_padded() {
        let p = sound_packet(&[7; 516]);
        assert_eq!(&p[..12], b"01wb\x08\x02\x08\x02\x00\x01\x00\x01");
        assert_eq!(p.len(), 12 + 520);
        assert_eq!(&p[12 + 516..], &[0; 4]);
    }

    #[test]
    fn eight_khz_is_raised_in_straight_lines() {
        let mut out = Vec::new();
        let mut up = Upsampler::new(2);
        up.run(&[100, 200], &mut out);
        up.run(&[i16::MIN, i16::MAX], &mut out);
        assert_eq!(
            out,
            [50, 100, 150, 200, -16284, i16::MIN, -1, i16::MAX],
            "the last sample is kept between two calls"
        );
    }

    const ABILITY: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n\
        <TalkAbility version=\"1.1\">\n<duplexList>\n<duplex>FDX</duplex>\n</duplexList>\n\
        <audioStreamModeList>\n<audioStreamMode>followVideoStream</audioStreamMode>\n\
        </audioStreamModeList>\n<audioConfigList>\n<audioConfig>\n<priority>0</priority>\n\
        <audioType>adpcm</audioType>\n<sampleRate>16000</sampleRate>\n\
        <samplePrecision>16</samplePrecision>\n<lengthPerEncoder>1024</lengthPerEncoder>\n\
        <soundTrack>mono</soundTrack>\n</audioConfig>\n</audioConfigList>\n</TalkAbility>\n\
        </body>\n";

    #[test]
    fn the_ability_of_the_loudspeaker_is_read() {
        let a = Ability::parse(ABILITY).unwrap();
        assert_eq!((a.rate, a.length_per_encoder), (16_000, 1024));
        assert_eq!(a.duplex, "FDX");
        assert_eq!(a.stream_mode, "followVideoStream");
        assert!(matches!(
            Ability::parse("<body>\n</body>"),
            Err(BackchannelError::NotOffered)
        ));
        assert!(matches!(
            Ability::parse(&ABILITY.replace("adpcm", "aac")),
            Err(BackchannelError::Unsupported(kind)) if kind == "aac"
        ));
        assert!(Ability::parse(&ABILITY.replace("1024", "9999999")).is_err());
        assert!(Ability::parse(&ABILITY.replace("16000", "22050")).is_err());
    }

    #[test]
    fn a_camera_saying_it_cannot_talk_is_believed() {
        let support =
            |fields| format!("<body>\n<Support version=\"1.1\">\n{fields}</Support>\n</body>");
        assert!(cannot_talk(&support(
            "<audioNum>1</audioNum>\n<audioTalk>0</audioTalk>\n"
        )));
        assert!(!cannot_talk(&support("<audioTalk>1</audioTalk>\n")));
        assert!(!cannot_talk(&support(
            "<audioTalk>0</audioTalk>\n<ipcAudioTalk>1</ipcAudioTalk>\n"
        )));
        assert!(!cannot_talk(&support("<audioNum>1</audioNum>\n")));
    }

    #[test]
    fn only_the_first_channel_is_tried() {
        assert!(!other_channel("/h264Preview_01_main"));
        assert!(!other_channel("/Preview_01_sub"));
        assert!(!other_channel("/live"));
        assert!(other_channel("/Preview_02_main"));
        assert!(other_channel("/h264Preview_12_sub"));
    }

    fn target(password: &str) -> RtspTarget {
        RtspTarget::parse(
            "rtsp://127.0.0.1/Preview_01_main",
            Some("admin"),
            Some(Secret::new(password.to_owned())),
        )
        .unwrap()
    }

    /// What a fake camera got: the message numbers of the requests, and the
    /// packets of sound.
    #[derive(Default)]
    struct Got {
        ids: Vec<u32>,
        sound: Vec<Vec<u8>>,
    }

    /// A camera asking for `level` of protection, whose loudspeaker is busy
    /// until a reset when `busy`.
    async fn camera(level: u8, busy: bool) -> (u16, tokio::task::JoinHandle<Got>) {
        camera_saying(level, busy, 1).await
    }

    /// The same, giving `talk` as its ability to talk.
    async fn camera_saying(
        level: u8,
        mut busy: bool,
        talk: u8,
    ) -> (u16, tokio::task::JoinHandle<Got>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut got = Got::default();
            let seal = match level {
                0 => Seal::None,
                1 => Seal::Xor,
                _ => Seal::Aes(aes_key(NONCE, PASSWORD)),
            };
            loop {
                let mut h = [0u8; 20];
                if socket.read_exact(&mut h).await.is_err() {
                    return got;
                }
                assert_eq!(h[..4], MAGIC);
                let id = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
                let length = u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as usize;
                let number = u16::from_le_bytes([h[14], h[15]]);
                let hello = h[18..] == CLASS_HELLO.to_le_bytes();
                let split = if hello {
                    0
                } else {
                    socket.read_u32_le().await.unwrap() as usize
                };
                let mut extension = vec![0u8; length];
                socket.read_exact(&mut extension).await.unwrap();
                let payload = extension.split_off(split);
                got.ids.push(id);
                let (status, class, xml) = match id {
                    LOGIN if hello => {
                        assert_eq!(h[16..18], [0x12, 0xdc]);
                        let xml = format!("<body>\n<nonce>{NONCE}</nonce>\n</body>\n");
                        let status = u16::from_le_bytes([level, 0xdd]);
                        (status, 0x6614, xor(xml.as_bytes(), 0))
                    }
                    LOGIN => {
                        let xml = String::from_utf8(xor(&payload, 0)).unwrap();
                        let known = value(&xml, "userName")
                            == Some(hash(&format!("admin{NONCE}")).as_str())
                            && value(&xml, "password")
                                == Some(hash(&format!("{PASSWORD}{NONCE}")).as_str());
                        (if known { OK } else { 401 }, CLASS_ANSWER, Vec::new())
                    }
                    SUPPORT => {
                        assert!(extension.is_empty());
                        let xml = format!("<body>\n<audioTalk>{talk}</audioTalk>\n</body>\n");
                        (OK, CLASS_ANSWER, seal.close(xml.as_bytes()))
                    }
                    TALK_ABILITY => (OK, CLASS_ANSWER, seal.close(ABILITY.as_bytes())),
                    TALK_CONFIG => {
                        let xml = seal.open(payload, 0);
                        assert_eq!(value(&xml, "lengthPerEncoder"), Some("1024"));
                        (if busy { BUSY } else { OK }, CLASS_ANSWER, Vec::new())
                    }
                    TALK_RESET => {
                        busy = false;
                        (OK, CLASS_ANSWER, Vec::new())
                    }
                    TALK_SOUND => {
                        let xml = seal.open(extension, 0);
                        assert_eq!(value(&xml, "binaryData"), Some("1"));
                        got.sound.push(payload);
                        (OK, CLASS_ANSWER, Vec::new())
                    }
                    _ => return got,
                };
                // Said by the camera itself in between: skipped.
                let alarm = message(33, 0, OK, CLASS_ANSWER, &[], b"<body></body>");
                let answer = message(id, number, status, class, &[], &xml);
                // The 20-byte header of the first answer.
                let answer = if hello {
                    [&answer[..20], &answer[24..]].concat()
                } else {
                    answer
                };
                socket.write_all(&alarm).await.unwrap();
                socket.write_all(&answer).await.unwrap();
            }
        });
        (port, task)
    }

    #[tokio::test]
    async fn talks_whatever_the_protection() {
        for (level, busy) in [(0, false), (1, false), (2, true), (0x12, false)] {
            let (port, camera) = camera(level, busy).await;
            let mut talk = ReolinkTalk::open_on(&target(PASSWORD), port, Duration::from_secs(5))
                .await
                .unwrap()
                .unwrap();
            // 1200 samples at 16 kHz: a block of 1025, the rest at the end.
            for _ in 0..4 {
                talk.send(&[1000; 150]).await.unwrap();
            }
            talk.close().await;
            let got = camera.await.unwrap();
            let opening: &[u32] = if busy {
                &[1, 1, 199, 10, 201, 11, 201]
            } else {
                &[1, 1, 199, 10, 201]
            };
            assert_eq!(got.ids, [opening, &[202, 202, 11, 2]].concat(), "{level}");
            for packet in &got.sound {
                assert_eq!(packet.len(), 12 + 520);
                assert_eq!(&packet[..4], b"01wb");
            }
            assert_eq!(got.sound[1][12..14], 1000i16.to_le_bytes());
        }
    }

    #[tokio::test]
    async fn the_check_opens_nothing() {
        let (port, camera) = camera(2, false).await;
        let found = available_on(&target(PASSWORD), port, Duration::from_secs(5)).await;
        assert!(matches!(found, Ok(true)));
        assert_eq!(camera.await.unwrap().ids, [1, 1, 199, 10, 2]);
    }

    #[tokio::test]
    async fn a_camera_without_a_loudspeaker_offers_none() {
        let (port, camera) = camera_saying(2, false, 0).await;
        let found = available_on(&target(PASSWORD), port, Duration::from_secs(5)).await;
        assert!(matches!(found, Err(BackchannelError::NotOffered)));
        assert_eq!(camera.await.unwrap().ids, [1, 1, 199, 2]);

        let (port, _camera) = camera_saying(2, false, 0).await;
        let opened = ReolinkTalk::open_on(&target(PASSWORD), port, Duration::from_secs(5)).await;
        assert!(matches!(opened, Err(BackchannelError::NotOffered)));
    }

    #[tokio::test]
    async fn a_wrong_password_is_told_and_another_device_is_not_a_reolink() {
        let (port, _camera) = camera(2, false).await;
        assert!(matches!(
            available_on(&target("other"), port, Duration::from_secs(5)).await,
            Err(BackchannelError::Refused { status: 401, .. })
        ));

        // Something else on that port.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let other = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
            socket
        });
        let found = available_on(&target(PASSWORD), port, Duration::from_secs(5)).await;
        assert!(matches!(found, Ok(false)));
        drop(other.await.unwrap());

        // Nothing there any more.
        let found = available_on(&target(PASSWORD), port, Duration::from_secs(5)).await;
        assert!(matches!(found, Ok(false)));
    }
}
