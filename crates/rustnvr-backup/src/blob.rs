//! Files of a backup: optionally compressed (zstd), optionally encrypted in
//! chunks (ChaCha20-Poly1305).
//!
//! Encrypted layout: a 56-byte header ([`MAGIC`], flags, a random 32-byte
//! salt, a random 7-byte nonce prefix), then chunks of at most [`CHUNK`] plain bytes, each
//! followed by its 16-byte tag. The nonce of a chunk is the prefix, the
//! chunk number (u32 big-endian) and 1 for the last chunk, 0 otherwise; the
//! header is the associated data of every chunk. The last chunk is always
//! there (maybe empty): a file cut after any chunk is found damaged.
//! Memory stays bounded whatever the size of the file.

use crate::MasterKey;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use std::io::{self, BufRead, BufReader, Read, Write};

/// Start of every encrypted file.
pub const MAGIC: &[u8; 16] = b"RUSTNVR-BLOB1\n\0\0";
/// Plain bytes per encrypted chunk.
pub const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
const PREFIX: usize = 7;
/// Random per file: the key of each file is derived from the master key
/// and it (HKDF-SHA256), so nonces never repeat under one key.
const SALT: usize = 32;
const HEADER: usize = MAGIC.len() + 1 + SALT + PREFIX;
const KDF_INFO: &[u8] = b"rustnvr-blob-key";
/// Flag: the encrypted bytes are zstd.
const FLAG_ZSTD: u8 = 1;
/// zstd level: fast, already most of the gain on text.
const ZSTD_LEVEL: i32 = 3;

/// Why a file cannot be read or written.
#[derive(Debug)]
pub enum BlobError {
    /// The passphrase does not open the key.
    WrongPassphrase,
    /// The recovery code is mistyped.
    BadRecoveryCode,
    /// Not a file of a RustNVR backup.
    NotABlob,
    /// Wrong key, or a file cut or changed.
    Damaged,
    /// Encryption failed (should not happen).
    Crypto,
    /// Reading or writing failed.
    Io(io::Error),
}

impl std::fmt::Display for BlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongPassphrase => f.write_str("phrase secrète incorrecte"),
            Self::BadRecoveryCode => f.write_str("clé de secours mal recopiée"),
            Self::NotABlob => f.write_str("ce fichier n'est pas un fichier de sauvegarde RustNVR"),
            Self::Damaged => f.write_str("fichier abîmé, ou clé différente"),
            Self::Crypto => f.write_str("échec du chiffrement"),
            Self::Io(e) => write!(f, "lecture ou écriture impossible : {e}"),
        }
    }
}

impl std::error::Error for BlobError {}

impl From<io::Error> for BlobError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// How the files of a backup are written.
#[derive(Clone, Debug)]
pub struct Encoding {
    /// Compressed with zstd.
    pub compress: bool,
    /// Encrypted with this key.
    pub key: Option<MasterKey>,
}

impl Encoding {
    /// Added to the name of a file written so.
    pub fn suffix(&self) -> &'static str {
        match (self.compress, self.key.is_some()) {
            (false, false) => "",
            (true, false) => ".zst",
            (false, true) => ".rnvr",
            (true, true) => ".zst.rnvr",
        }
    }
}

/// The key of one file: HKDF-SHA256 of the master key with the salt of
/// the file.
fn aead(key: &MasterKey, salt: &[u8]) -> Result<LessSafeKey, BlobError> {
    let prk = ring::hkdf::Salt::new(ring::hkdf::HKDF_SHA256, salt).extract(key.bytes());
    let okm = prk
        .expand(&[KDF_INFO], &CHACHA20_POLY1305)
        .map_err(|_| BlobError::Crypto)?;
    Ok(LessSafeKey::new(UnboundKey::from(okm)))
}

fn nonce(prefix: &[u8; PREFIX], counter: u32, last: bool) -> Nonce {
    let mut n = [0u8; 12];
    n[..PREFIX].copy_from_slice(prefix);
    n[PREFIX..PREFIX + 4].copy_from_slice(&counter.to_be_bytes());
    n[11] = u8::from(last);
    Nonce::assume_unique_for_key(n)
}

/// Encrypts chunk by chunk into `inner`.
struct Sealer<W: Write> {
    inner: W,
    key: LessSafeKey,
    header: [u8; HEADER],
    prefix: [u8; PREFIX],
    counter: u32,
    buf: Vec<u8>,
}

impl<W: Write> Sealer<W> {
    fn new(mut inner: W, key: &MasterKey, zstd: bool) -> Result<Self, BlobError> {
        let rng = SystemRandom::new();
        let mut prefix = [0u8; PREFIX];
        let mut salt = [0u8; SALT];
        rng.fill(&mut prefix).map_err(|_| BlobError::Crypto)?;
        rng.fill(&mut salt).map_err(|_| BlobError::Crypto)?;
        let mut header = [0u8; HEADER];
        header[..MAGIC.len()].copy_from_slice(MAGIC);
        header[MAGIC.len()] = if zstd { FLAG_ZSTD } else { 0 };
        header[MAGIC.len() + 1..MAGIC.len() + 1 + SALT].copy_from_slice(&salt);
        header[MAGIC.len() + 1 + SALT..].copy_from_slice(&prefix);
        inner.write_all(&header)?;
        Ok(Self {
            inner,
            key: aead(key, &salt)?,
            header,
            prefix,
            counter: 0,
            buf: Vec::with_capacity(CHUNK + TAG),
        })
    }

    /// Encrypts and writes the first `len` buffered bytes.
    fn seal(&mut self, len: usize, last: bool) -> io::Result<()> {
        let mut chunk: Vec<u8> = self.buf.drain(..len).collect();
        self.key
            .seal_in_place_append_tag(
                nonce(&self.prefix, self.counter, last),
                Aad::from(&self.header),
                &mut chunk,
            )
            .map_err(|_| io::Error::other("encryption failed"))?;
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| io::Error::other("file too large"))?;
        self.inner.write_all(&chunk)
    }

    fn finish(mut self) -> io::Result<W> {
        let len = self.buf.len();
        self.seal(len, true)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        // A chunk is sealed once more bytes follow it: the last one is
        // only known at `finish`.
        while self.buf.len() > CHUNK {
            self.seal(CHUNK, false)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Below the compression: plain or encrypted.
enum Sink<W: Write> {
    Plain(W),
    Sealed(Box<Sealer<W>>),
}

impl<W: Write> Sink<W> {
    fn finish(self) -> io::Result<W> {
        match self {
            Sink::Plain(mut w) => {
                w.flush()?;
                Ok(w)
            }
            Sink::Sealed(s) => s.finish(),
        }
    }
}

impl<W: Write> Write for Sink<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Sink::Plain(w) => w.write(data),
            Sink::Sealed(s) => s.write(data),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Sink::Plain(w) => w.flush(),
            Sink::Sealed(s) => s.flush(),
        }
    }
}

enum Stage<W: Write> {
    Direct(Sink<W>),
    Zstd(zstd::stream::write::Encoder<'static, Sink<W>>),
}

/// Writes a file of a backup with an [`Encoding`]; [`Self::finish`] ends it
/// (a file not finished is unreadable when encrypted).
pub struct BlobWriter<W: Write> {
    stage: Stage<W>,
}

impl<W: Write> BlobWriter<W> {
    /// Starts a file into `inner` (the header is written at once).
    pub fn new(inner: W, enc: &Encoding) -> Result<Self, BlobError> {
        let sink = match &enc.key {
            Some(key) => Sink::Sealed(Box::new(Sealer::new(inner, key, enc.compress)?)),
            None => Sink::Plain(inner),
        };
        let stage = if enc.compress {
            Stage::Zstd(zstd::stream::write::Encoder::new(sink, ZSTD_LEVEL)?)
        } else {
            Stage::Direct(sink)
        };
        Ok(Self { stage })
    }

    /// Ends the file and gives the writer back.
    pub fn finish(self) -> io::Result<W> {
        match self.stage {
            Stage::Direct(sink) => sink.finish(),
            Stage::Zstd(z) => z.finish()?.finish(),
        }
    }
}

impl<W: Write> Write for BlobWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match &mut self.stage {
            Stage::Direct(s) => s.write(data),
            Stage::Zstd(z) => z.write(data),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.stage {
            Stage::Direct(s) => s.flush(),
            Stage::Zstd(z) => z.flush(),
        }
    }
}

/// Counts what goes through.
struct Counted<W> {
    inner: W,
    bytes: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(data)?;
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Reads as many bytes as there are, up to `buf.len()`.
fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn zstd_damaged(e: io::Error) -> BlobError {
    if e.kind() == io::ErrorKind::Other || e.kind() == io::ErrorKind::InvalidData {
        BlobError::Damaged
    } else {
        BlobError::Io(e)
    }
}

/// Decodes a file written with `enc` into `output`; returns the bytes
/// written. An encrypted file says itself whether it is compressed.
pub fn decode<R: Read, W: Write>(input: R, output: W, enc: &Encoding) -> Result<u64, BlobError> {
    let mut out = Counted {
        inner: output,
        bytes: 0,
    };
    let Some(key) = &enc.key else {
        if enc.compress {
            zstd::stream::copy_decode(input, &mut out).map_err(zstd_damaged)?;
        } else {
            io::copy(&mut BufReader::new(input), &mut out)?;
        }
        out.flush()?;
        return Ok(out.bytes);
    };
    let mut input = BufReader::with_capacity(CHUNK + TAG, input);
    let mut header = [0u8; HEADER];
    if read_full(&mut input, &mut header)? < HEADER || &header[..MAGIC.len()] != MAGIC {
        return Err(BlobError::NotABlob);
    }
    let zstd = header[MAGIC.len()] & FLAG_ZSTD != 0;
    let salt = &header[MAGIC.len() + 1..MAGIC.len() + 1 + SALT];
    let mut prefix = [0u8; PREFIX];
    prefix.copy_from_slice(&header[MAGIC.len() + 1 + SALT..]);
    let aead = aead(key, salt)?;
    let mut plain: Box<dyn Write + '_> = if zstd {
        Box::new(zstd::stream::write::Decoder::new(&mut out).map_err(zstd_damaged)?)
    } else {
        Box::new(&mut out)
    };
    let mut chunk = vec![0u8; CHUNK + TAG];
    let mut counter = 0u32;
    loop {
        let n = read_full(&mut input, &mut chunk)?;
        if n < TAG {
            // Ended without its last chunk.
            return Err(BlobError::Damaged);
        }
        let last = input.fill_buf()?.is_empty();
        let opened = aead
            .open_in_place(
                nonce(&prefix, counter, last),
                Aad::from(&header),
                &mut chunk[..n],
            )
            .map_err(|_| BlobError::Damaged)?;
        plain.write_all(opened).map_err(zstd_damaged)?;
        if last {
            break;
        }
        counter = counter.checked_add(1).ok_or(BlobError::Damaged)?;
    }
    plain.flush().map_err(zstd_damaged)?;
    drop(plain);
    out.flush()?;
    Ok(out.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MasterKey;

    fn encode(data: &[u8], enc: &Encoding) -> Vec<u8> {
        let mut w = BlobWriter::new(Vec::new(), enc).expect("writer");
        // Uneven writes, to cross chunk boundaries.
        for part in data.chunks(7_777) {
            w.write_all(part).expect("write");
        }
        w.finish().expect("finish")
    }

    fn decoded(blob: &[u8], enc: &Encoding) -> Result<Vec<u8>, BlobError> {
        let mut out = Vec::new();
        let n = decode(blob, &mut out, enc)?;
        assert_eq!(n, out.len() as u64);
        Ok(out)
    }

    fn encodings() -> Vec<Encoding> {
        let key = MasterKey::generate().expect("key");
        vec![
            Encoding {
                compress: false,
                key: None,
            },
            Encoding {
                compress: true,
                key: None,
            },
            Encoding {
                compress: false,
                key: Some(key.clone()),
            },
            Encoding {
                compress: true,
                key: Some(key),
            },
        ]
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn roundtrip_every_encoding() {
        for enc in encodings() {
            for len in [0, 1, 65_536, 65_537, 300_000] {
                let data = sample(len);
                let blob = encode(&data, &enc);
                assert_eq!(
                    decoded(&blob, &enc).expect("decode"),
                    data,
                    "{len} {}",
                    enc.suffix()
                );
            }
        }
    }

    #[test]
    fn truncated_blob_is_refused() {
        let enc = &encodings()[2];
        let blob = encode(&sample(100_000), enc);
        let cut = &blob[..blob.len() - (100_000 - 65_536) - 16];
        assert!(matches!(decoded(cut, enc), Err(BlobError::Damaged)));
        let header_only = &blob[..HEADER];
        assert!(matches!(decoded(header_only, enc), Err(BlobError::Damaged)));
    }

    #[test]
    fn tampered_byte_is_refused() {
        let enc = &encodings()[3];
        let mut blob = encode(&sample(100_000), enc);
        let mid = blob.len() / 2;
        blob[mid] ^= 0x40;
        assert!(matches!(decoded(&blob, enc), Err(BlobError::Damaged)));
    }

    #[test]
    fn wrong_key_is_refused() {
        let enc = &encodings()[2];
        let blob = encode(&sample(1_000), enc);
        let other = Encoding {
            compress: false,
            key: Some(MasterKey::generate().expect("key")),
        };
        assert!(matches!(decoded(&blob, &other), Err(BlobError::Damaged)));
    }

    #[test]
    fn not_a_blob() {
        let enc = &encodings()[2];
        assert!(matches!(decoded(b"hello", enc), Err(BlobError::NotABlob)));
    }

    #[test]
    fn every_file_has_its_own_salt() {
        let enc = &encodings()[2];
        let a = encode(b"", enc);
        let b = encode(b"", enc);
        assert_eq!(
            a.len(),
            56 + 16,
            "header with a 32-byte salt, one empty last chunk"
        );
        assert_ne!(a[17..49], b[17..49]);
    }

    #[test]
    fn suffixes() {
        let e = encodings();
        assert_eq!(e[0].suffix(), "");
        assert_eq!(e[1].suffix(), ".zst");
        assert_eq!(e[2].suffix(), ".rnvr");
        assert_eq!(e[3].suffix(), ".zst.rnvr");
    }

    #[test]
    fn compression_shrinks_text() {
        let text = "camera = \"jardin\"\n".repeat(10_000);
        let blob = encode(text.as_bytes(), &encodings()[1]);
        assert!(blob.len() < text.len() / 10);
    }
}
