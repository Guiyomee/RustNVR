//! The master key of the backups and its envelope.
//!
//! One random 256-bit key per installation encrypts every file of every
//! backup. It is kept by the server (so that backups run unattended), and
//! in each destination wrapped by the passphrase ([`WrappedKey`]): restoring
//! needs only the passphrase, or the recovery code printed once.

use crate::blob::BlobError;
use base64::Engine as _;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
/// Authenticated with the wrapped key.
const WRAP_AAD: &[u8] = b"RUSTNVR-KEY1";
/// Bytes of the SHA-256 of the key appended to the recovery code.
const CHECK_LEN: usize = 2;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The key encrypting the files of the backups. Its `Debug` hides it.
#[derive(Clone)]
pub struct MasterKey([u8; KEY_LEN]);

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey(•••)")
    }
}

fn engine() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn aead(key: &[u8]) -> Result<LessSafeKey, BlobError> {
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key).map_err(|_| BlobError::Crypto)?;
    Ok(LessSafeKey::new(unbound))
}

fn derive(passphrase: &str, salt: &[u8]) -> Result<LessSafeKey, BlobError> {
    let mut key = [0u8; KEY_LEN];
    argon2::Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| BlobError::Crypto)?;
    aead(&key)
}

impl MasterKey {
    /// A new random key.
    pub fn generate() -> Result<Self, BlobError> {
        let mut key = [0u8; KEY_LEN];
        SystemRandom::new()
            .fill(&mut key)
            .map_err(|_| BlobError::Crypto)?;
        Ok(Self(key))
    }

    pub(crate) fn bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// The key as text (base64), for the settings file.
    pub fn to_text(&self) -> String {
        engine().encode(self.0)
    }

    /// The key written by [`Self::to_text`].
    pub fn from_text(text: &str) -> Result<Self, BlobError> {
        let bytes = engine()
            .decode(text.trim())
            .map_err(|_| BlobError::Damaged)?;
        let key: [u8; KEY_LEN] = bytes.try_into().map_err(|_| BlobError::Damaged)?;
        Ok(Self(key))
    }

    /// The key for a person to write down: base32 (no `=`) of the key and
    /// two bytes of its SHA-256 (typing mistakes are found), in groups of
    /// four letters or digits separated by `-`.
    pub fn recovery_code(&self) -> String {
        let mut bytes = self.0.to_vec();
        bytes.extend_from_slice(&checksum(&self.0));
        let text = base32_encode(&bytes);
        text.as_bytes()
            .chunks(4)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// The key from a recovery code; case, spaces and `-` do not matter.
    pub fn from_recovery_code(code: &str) -> Result<Self, BlobError> {
        let clean: String = code
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let bytes = base32_decode(&clean).ok_or(BlobError::BadRecoveryCode)?;
        if bytes.len() != KEY_LEN + CHECK_LEN {
            return Err(BlobError::BadRecoveryCode);
        }
        let (key, check) = bytes.split_at(KEY_LEN);
        let key: [u8; KEY_LEN] = key.try_into().map_err(|_| BlobError::BadRecoveryCode)?;
        if checksum(&key) != check {
            return Err(BlobError::BadRecoveryCode);
        }
        Ok(Self(key))
    }

    /// The key encrypted with `passphrase` (Argon2id, ChaCha20-Poly1305).
    /// Slow on purpose.
    pub fn wrap(&self, passphrase: &str) -> Result<WrappedKey, BlobError> {
        let rng = SystemRandom::new();
        let mut salt = [0u8; SALT_LEN];
        let mut nonce = [0u8; NONCE_LEN];
        rng.fill(&mut salt).map_err(|_| BlobError::Crypto)?;
        rng.fill(&mut nonce).map_err(|_| BlobError::Crypto)?;
        let mut data = self.0.to_vec();
        derive(passphrase, &salt)?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(WRAP_AAD),
                &mut data,
            )
            .map_err(|_| BlobError::Crypto)?;
        Ok(WrappedKey {
            salt: engine().encode(salt),
            nonce: engine().encode(nonce),
            data: engine().encode(data),
        })
    }
}

/// The master key encrypted with the passphrase, as written in the manifest
/// of each destination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedKey {
    /// Argon2id salt (base64).
    pub salt: String,
    /// ChaCha20-Poly1305 nonce (base64).
    pub nonce: String,
    /// Encrypted key and its tag (base64).
    pub data: String,
}

impl WrappedKey {
    /// The master key, with the right passphrase.
    pub fn unwrap(&self, passphrase: &str) -> Result<MasterKey, BlobError> {
        let decode = |s: &str| engine().decode(s).map_err(|_| BlobError::Damaged);
        let salt = decode(&self.salt)?;
        let nonce = Nonce::try_assume_unique_for_key(&decode(&self.nonce)?)
            .map_err(|_| BlobError::Damaged)?;
        let mut data = decode(&self.data)?;
        let plain = derive(passphrase, &salt)?
            .open_in_place(nonce, Aad::from(WRAP_AAD), &mut data)
            .map_err(|_| BlobError::WrongPassphrase)?;
        let key: [u8; KEY_LEN] = (&*plain).try_into().map_err(|_| BlobError::Damaged)?;
        Ok(MasterKey(key))
    }
}

fn checksum(key: &[u8]) -> [u8; CHECK_LEN] {
    let d = ring::digest::digest(&ring::digest::SHA256, key);
    let mut out = [0u8; CHECK_LEN];
    out.copy_from_slice(&d.as_ref()[..CHECK_LEN]);
    out
}

/// RFC 4648 base32, without padding.
fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in data {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((acc >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(BASE32[((acc << (5 - bits)) & 31) as usize]));
    }
    out
}

/// Inverse of [`base32_encode`]; `None` on a letter outside the alphabet or
/// leftover bits that are not zero.
fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = BASE32.iter().position(|&a| a == c)?;
        acc = ((acc << 5) | v as u32) & 0xFFFF;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    (acc & ((1 << bits) - 1) == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_code_roundtrip_and_typo() {
        let k = MasterKey::generate().expect("key");
        let code = k.recovery_code();
        assert_eq!(code.split('-').count(), 14, "{code}");
        let back = MasterKey::from_recovery_code(&code.to_lowercase()).expect("code");
        assert_eq!(back.to_text(), k.to_text());
        let spaced = code.replace('-', " ");
        assert!(MasterKey::from_recovery_code(&spaced).is_ok());
        let mut typo: Vec<char> = code.chars().collect();
        typo[0] = if typo[0] == 'A' { 'B' } else { 'A' };
        let typo: String = typo.into_iter().collect();
        assert!(matches!(
            MasterKey::from_recovery_code(&typo),
            Err(BlobError::BadRecoveryCode)
        ));
    }

    #[test]
    fn text_roundtrip() {
        let k = MasterKey::generate().expect("key");
        let back = MasterKey::from_text(&k.to_text()).expect("text");
        assert_eq!(back.to_text(), k.to_text());
        assert!(MasterKey::from_text("pas une clé").is_err());
    }

    #[test]
    fn wrap_unwrap() {
        let k = MasterKey::generate().expect("key");
        let w = k.wrap("bonne phrase").expect("wrap");
        assert_eq!(
            w.unwrap("bonne phrase").expect("unwrap").to_text(),
            k.to_text()
        );
        assert!(matches!(
            w.unwrap("autre phrase"),
            Err(BlobError::WrongPassphrase)
        ));
    }

    #[test]
    fn debug_hides_key() {
        let k = MasterKey::generate().expect("key");
        let shown = format!("{k:?}");
        assert!(!shown.contains(&k.to_text()));
        assert_eq!(shown, "MasterKey(•••)");
    }
}
