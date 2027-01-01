//! Passwords encrypted in the files written by the interface (`*.ui.toml`):
//! with a key given by the environment ([`KEY_ENV`] or [`KEY_FILE_ENV`]),
//! every secret value of these files (keys in [`SECRET_KEYS`], and those of
//! [`SECRET_KEYS_IN`] in their table only) is written as
//! `enc:v1:<base64>` (ChaCha20-Poly1305, a random nonce each time, the name
//! of the key as associated data) and read back in clear. A copy of the
//! configuration folder then holds no password in clear; the key itself must
//! live elsewhere (an environment variable of the service, a Docker secret).
//!
//! Without a key nothing changes: values are written in clear, as before. A
//! file holding encrypted values cannot be read without its key: loading
//! fails and says so.

use base64::Engine as _;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use std::sync::OnceLock;

/// Environment variable holding the key (16 characters at least).
pub const KEY_ENV: &str = "RUSTNVR_SECRET_KEY";
/// Environment variable naming a file that holds the key (a Docker secret).
pub const KEY_FILE_ENV: &str = "RUSTNVR_SECRET_KEY_FILE";
/// Names of the values encrypted, wherever they are in a file.
pub const SECRET_KEYS: [&str; 7] = [
    "password",
    "secret_access_key",
    "private_key",
    "token",
    "passphrase",
    "api_key",
    "master_key",
];
/// Values encrypted only directly in the table (or the tables of the array)
/// of that name: (table, key). The address of a webhook often is its secret
/// (Discord, Slack, a private ntfy topic, `?token=…`), while the `url` of a
/// camera stream holds none and stays readable.
pub const SECRET_KEYS_IN: [(&str, &str); 1] = [("webhooks", "url")];
/// Start of an encrypted value.
pub const PREFIX: &str = "enc:v1:";
/// Shortest key accepted.
const MIN_KEY_CHARS: usize = 16;

/// The key of the encrypted values: 32 bytes derived from the text given.
#[derive(Clone)]
pub struct Key([u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(***)")
    }
}

impl Key {
    /// The key derived from `text` (SHA-256 of it): `None` when it is too
    /// short.
    pub fn from_text(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.chars().count() < MIN_KEY_CHARS {
            return None;
        }
        let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        let mut k = [0u8; 32];
        k.copy_from_slice(digest.as_ref());
        Some(Self(k))
    }

    fn aead(&self) -> Result<LessSafeKey, String> {
        UnboundKey::new(&CHACHA20_POLY1305, &self.0)
            .map(LessSafeKey::new)
            .map_err(|_| "clé de chiffrement invalide".to_owned())
    }

    /// `value` encrypted for the key named `name`.
    pub fn seal(&self, name: &str, value: &str) -> Result<String, String> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "pas de hasard disponible".to_owned())?;
        let mut body = value.as_bytes().to_vec();
        self.aead()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(name.as_bytes()),
                &mut body,
            )
            .map_err(|_| "échec du chiffrement".to_owned())?;
        let mut all = nonce.to_vec();
        all.extend_from_slice(&body);
        Ok(format!(
            "{PREFIX}{}",
            base64::engine::general_purpose::STANDARD_NO_PAD.encode(all)
        ))
    }

    /// The clear value of `sealed` (made by [`Key::seal`] for `name`).
    pub fn open(&self, name: &str, sealed: &str) -> Result<String, String> {
        let wrong = || format!("« {name} » chiffré avec une autre clé ({KEY_ENV}) ou abîmé");
        let data = base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(sealed.strip_prefix(PREFIX).unwrap_or(sealed))
            .map_err(|_| wrong())?;
        if data.len() < NONCE_LEN {
            return Err(wrong());
        }
        let (nonce, body) = data.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| wrong())?;
        let mut body = body.to_vec();
        let plain = self
            .aead()?
            .open_in_place(nonce, Aad::from(name.as_bytes()), &mut body)
            .map_err(|_| wrong())?;
        String::from_utf8(plain.to_vec()).map_err(|_| wrong())
    }
}

/// The key given by the environment: from [`KEY_ENV`], else from the file
/// named by [`KEY_FILE_ENV`]; `Ok(None)` when neither is set.
pub fn key_from_env(env: impl Fn(&str) -> Option<String>) -> Result<Option<Key>, String> {
    let text = match env(KEY_ENV).filter(|v| !v.trim().is_empty()) {
        Some(t) => t,
        None => match env(KEY_FILE_ENV).filter(|v| !v.trim().is_empty()) {
            Some(path) => std::fs::read_to_string(path.trim())
                .map_err(|e| format!("{KEY_FILE_ENV} : fichier illisible ({e})"))?,
            None => return Ok(None),
        },
    };
    Key::from_text(&text)
        .map(Some)
        .ok_or_else(|| format!("{KEY_ENV} : {MIN_KEY_CHARS} caractères au moins"))
}

static KEY: OnceLock<Option<Key>> = OnceLock::new();

/// Reads the key of the environment once for the whole program (at
/// startup); the first call decides.
pub fn init_from_env() -> Result<(), String> {
    let key = key_from_env(|n| std::env::var(n).ok())?;
    let _ = KEY.set(key);
    Ok(())
}

/// The key of the program (`None` before [`init_from_env`] or without one).
pub fn current() -> Option<&'static Key> {
    KEY.get().and_then(Option::as_ref)
}

/// What [`walk`] does to a secret value (its key, its text): a new text,
/// or `None` to leave it.
type Change<'a> = dyn FnMut(&str, &str) -> Result<Option<String>, String> + 'a;

/// Whether the value `name` of the table `table` is encrypted.
fn is_secret(table: &str, name: &str) -> bool {
    SECRET_KEYS.contains(&name) || SECRET_KEYS_IN.contains(&(table, name))
}

/// Applies `f` to every secret string of `value`, at any depth; how many
/// were changed. `table` is the name `value` has in its parent (that of the
/// array for its items; empty for the whole file).
fn walk(value: &mut toml::Value, table: &str, f: &mut Change<'_>) -> Result<usize, String> {
    let mut n = 0;
    match value {
        toml::Value::Table(t) => {
            for (name, v) in t.iter_mut() {
                if let toml::Value::String(s) = v
                    && is_secret(table, name)
                {
                    if let Some(new) = f(name, s)? {
                        *s = new;
                        n += 1;
                    }
                } else {
                    n += walk(v, name, f)?;
                }
            }
        }
        toml::Value::Array(a) => {
            for v in a {
                n += walk(v, table, f)?;
            }
        }
        _ => {}
    }
    Ok(n)
}

/// `text` (a TOML file) with its secret values encrypted by `key`; how many
/// were. Values already encrypted, and empty ones, are left alone.
pub fn seal_text(text: &str, key: &Key) -> Result<(String, usize), String> {
    let mut doc: toml::Value = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    let n = walk(&mut doc, "", &mut |name, s| {
        if s.is_empty() || s.starts_with(PREFIX) {
            return Ok(None);
        }
        key.seal(name, s).map(Some)
    })?;
    if n == 0 {
        return Ok((text.to_owned(), 0));
    }
    let out = toml::to_string(&doc).map_err(|e| e.to_string())?;
    Ok((out, n))
}

/// `text` (a TOML file) with its encrypted values in clear. Unchanged when
/// it holds none; an error when it does and `key` is `None` or another key.
pub fn open_text(text: &str, key: Option<&Key>) -> Result<String, String> {
    if !text.contains(PREFIX) {
        return Ok(text.to_owned());
    }
    let mut doc: toml::Value = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    let n = walk(&mut doc, "", &mut |name, s| {
        if !s.starts_with(PREFIX) {
            return Ok(None);
        }
        match key {
            Some(k) => k.open(name, s).map(Some),
            None => Err(format!(
                "« {name} » est chiffré : donnez la clé ({KEY_ENV} ou {KEY_FILE_ENV})"
            )),
        }
    })?;
    if n == 0 {
        return Ok(text.to_owned());
    }
    toml::to_string(&doc).map_err(|e| e.to_string())
}

/// [`seal_text`] with the key of the program; `text` as it is without one.
pub fn seal_current(text: String) -> Result<String, String> {
    match current() {
        Some(k) => seal_text(&text, k).map(|(t, _)| t),
        None => Ok(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
[mqtt]
host = "broker"
username = "nvr"
password = "p&ss word"
password_env = "MQTT_PW"

[[cameras]]
id = "jardin"
main = { url = "rtsp://10.0.0.2/live", password = "cam pass" }
onvif = { port = 8000, username = "ptz", password = "" }

[[webhooks]]
token = "abc"
"#;

    #[test]
    fn seals_and_opens_the_secrets_only() {
        let key = Key::from_text("une clé assez longue pour l'essai").expect("key");
        let (sealed, n) = seal_text(FILE, &key).expect("seal");
        assert_eq!(n, 3, "{sealed}");
        for clear in ["p&ss word", "cam pass", "\"abc\""] {
            assert!(!sealed.contains(clear), "{clear} left in {sealed}");
        }
        // The rest stays readable, empty values too.
        assert!(sealed.contains("MQTT_PW") && sealed.contains("rtsp://10.0.0.2/live"));
        // Sealing again changes nothing.
        assert_eq!(seal_text(&sealed, &key).expect("again").1, 0);
        let open: toml::Value =
            toml::from_str(&open_text(&sealed, Some(&key)).expect("open")).expect("toml");
        let expected: toml::Value = toml::from_str(FILE).expect("toml");
        assert_eq!(open, expected);
        // Without the key, or with another one: refused, with the reason.
        assert!(
            open_text(&sealed, None)
                .expect_err("no key")
                .contains(KEY_ENV)
        );
        let other = Key::from_text("une autre clé, tout aussi longue").expect("key");
        assert!(open_text(&sealed, Some(&other)).is_err());
        // A value moved to another name does not open.
        let k = key.seal("password", "x").expect("seal");
        assert!(key.open("token", &k).is_err());
        // A file without encrypted values is read as it is.
        assert_eq!(open_text(FILE, None).expect("plain"), FILE);
    }

    #[test]
    fn seals_the_address_of_webhooks_only() {
        let key = Key::from_text("une clé assez longue pour l'essai").expect("key");
        // As written before addresses were encrypted: the token sealed, the
        // address in clear.
        let token = key.seal("token", "tk_1").expect("seal");
        let hooks = format!(
            "[[webhooks]]\nname = \"a\"\nurl = \"https://discord.com/api/webhooks/1/abc\"\n\n\
             [[webhooks]]\nname = \"b\"\nurl = \"https://ntfy.sh/topic\"\ntoken = \"{token}\"\n\n\
             [[webhooks]]\nname = \"c\"\nurl = \"\"\n"
        );
        // Still read, then sealed.
        assert!(
            open_text(&hooks, Some(&key))
                .expect("legacy")
                .contains("https://ntfy.sh/topic")
        );
        let (sealed, n) = seal_text(&hooks, &key).expect("seal");
        assert_eq!(n, 2, "{sealed}");
        assert!(!sealed.contains("://"), "{sealed}");
        assert_eq!(seal_text(&sealed, &key).expect("again").1, 0);
        let open: toml::Value =
            toml::from_str(&open_text(&sealed, Some(&key)).expect("open")).expect("toml");
        let expected: toml::Value = toml::from_str(&hooks.replace(&token, "tk_1")).expect("toml");
        assert_eq!(open, expected);
        let error = open_text(&sealed, None).expect_err("no key");
        assert!(
            error.contains("« url »") && error.contains(KEY_ENV),
            "{error}"
        );
        // The addresses of the other files are left as they are.
        for other in [
            "[[cameras]]\nid = \"rue\"\nmain = { url = \"rtsp://10.0.0.2/live\" }\n",
            "[[destinations]]\nid = \"nas\"\nurl = \"https://nas.local/dav\"\n",
            "url = \"https://example.org\"\n",
        ] {
            assert_eq!(seal_text(other, &key).expect("seal"), (other.to_owned(), 0));
        }
        // Without the key of the program, nothing is encrypted.
        assert_eq!(seal_current(hooks.clone()).expect("clear"), hooks);
    }

    #[test]
    fn takes_the_key_from_the_environment() {
        assert!(key_from_env(|_| None).expect("none").is_none());
        assert!(key_from_env(|n| (n == KEY_ENV).then(|| "court".to_owned())).is_err());
        assert!(
            key_from_env(|n| (n == KEY_ENV).then(|| "seize caractères!".to_owned()))
                .expect("key")
                .is_some()
        );
        let dir = tempfile::tempdir().expect("tmp");
        let file = dir.path().join("key");
        std::fs::write(&file, "une clé dans un fichier\n").expect("write");
        let path = file.display().to_string();
        assert!(
            key_from_env(|n| (n == KEY_FILE_ENV).then(|| path.clone()))
                .expect("file")
                .is_some()
        );
    }
}
