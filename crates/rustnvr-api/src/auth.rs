//! Authentication: accounts with sessions (cookie), HTTP Basic for scripts.
//!
//! - The interface files are public (they contain no data): the login page
//!   must load. Everything under `/api/` requires a session or Basic
//!   credentials, except the login routes.
//! - Accounts live in the database: password hashed with Argon2, session
//!   token random (256 bits), stored as a SHA-256 hash, sent in an
//!   `HttpOnly`, `SameSite=Strict` cookie.
//! - Role `viewer`: read only (GET); `admin`: everything. Requests that change
//!   something must also come from this origin (`Origin` check, in addition
//!   to `SameSite`).
//! - A viewer may be limited to some cameras: the others do not exist for
//!   it (404 on their routes, left out of every list), and the settings
//!   (general, MQTT, storage destinations) are read by administrators only.
//! - An account may add a second step to its login: a TOTP code of an
//!   authenticator app, or one of its recovery codes. HTTP Basic with the
//!   password is then refused for it: scripts use an API token.
//! - API tokens (`Authorization: Bearer rnvr_…`, or as the password of HTTP
//!   Basic) sign in as their account, possibly for reading only; they cannot
//!   manage accounts, passwords, second steps or tokens.
//! - Logins, failed ones too, and every request that changes something are
//!   written to the activity log (`GET /audit`, administrators).
//! - Five failed logins in 15 minutes from one address or for one account
//!   block further attempts for 15 minutes. Attempts sent together do not
//!   pass the limit: a login is counted before it is checked, and Basic
//!   credentials look at the counter again just before the password hash
//!   (see [`LoginGuard`]). The routes of a signed-in account
//!   that check its password or a code have their own counters, by session
//!   (see [`OwnCheck`]).
//! - Without any account and without `web.username`, access is open (the
//!   interface then offers to create the first administrator); RustNVR only
//!   listens on loopback in that case (see `WebConfig`).
//!
//! Without a database, the `web.username`/`web.password` of the
//! configuration are checked with HTTP Basic, as before accounts existed.

use crate::routes::ApiError;
use crate::state::{ApiState, unix_ms};
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};
use axum::Json;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Name of the session cookie.
pub(crate) const SESSION_COOKIE: &str = "rustnvr_session";
/// Sessions last this long.
const SESSION_DAYS: i64 = 30;
/// Failures allowed from one address before it waits.
const MAX_FAILURES: u32 = 5;
/// Failures allowed on one account, from all addresses together: higher, so
/// that a stranger cannot lock the administrator out with a few tries, low
/// enough to slow down guessing from many addresses.
const MAX_ACCOUNT_FAILURES: u32 = 20;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
const MIN_PASSWORD: usize = 8;
/// Start of every API token, to tell it from a password.
pub(crate) const API_TOKEN_PREFIX: &str = "rnvr_";
/// The last use of a token is written at most this often.
const TOKEN_TOUCH_MS: i64 = 60_000;

/// What a request was accepted with, checked again by the long connections.
/// Hashes only: never a secret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Credential {
    /// Open access, or the credentials of the configuration file.
    #[default]
    Open,
    /// A login session (hash of its cookie).
    Session(String),
    /// An API token (its hash).
    Token(String),
    /// HTTP Basic with the password (digest of its stored hash).
    Password(String),
}

/// Who is making a request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Principal {
    /// Account name (`None` when access is open).
    pub username: Option<String>,
    /// `admin` or `viewer`.
    pub role: &'static str,
    /// Cameras this account sees (`None`: all of them; always `None` for an
    /// administrator).
    pub cameras: Option<Vec<String>>,
    /// Signed in with a read-only API token: nothing can be changed.
    pub read_only: bool,
    /// Signed in with an API token (not with the password).
    #[serde(skip)]
    pub token: bool,
    /// What it signed in with.
    #[serde(skip)]
    pub credential: Credential,
}

impl Principal {
    pub(crate) fn admin(&self) -> bool {
        self.role == "admin"
    }

    /// An account with a role, seeing `cameras` if it is a viewer.
    fn new(username: Option<String>, role: &str, cameras: Option<Vec<String>>) -> Self {
        let role = role_name(role);
        Self {
            username,
            role,
            cameras: cameras.filter(|_| role != "admin"),
            read_only: false,
            token: false,
            credential: Credential::Open,
        }
    }

    /// The same, signed in with `credential`.
    fn with(mut self, credential: Credential) -> Self {
        self.credential = credential;
        self
    }

    /// Whether this account may see `camera`.
    pub(crate) fn sees(&self, camera: &str) -> bool {
        self.cameras
            .as_ref()
            .is_none_or(|list| list.iter().any(|c| c == camera))
    }
}

/// True for a viewer account (open access, without accounts, is not one).
pub(crate) fn is_viewer(principal: Option<&axum::Extension<Principal>>) -> bool {
    principal.is_some_and(|p| !p.admin())
}

/// Whether the account of a request may see `camera` (no account: yes).
pub(crate) fn sees(principal: Option<&axum::Extension<Principal>>, camera: &str) -> bool {
    principal.is_none_or(|p| p.sees(camera))
}

/// The cameras the account of a request is limited to (`None`: all).
pub(crate) fn scope(principal: Option<&axum::Extension<Principal>>) -> Option<Vec<String>> {
    principal.and_then(|p| p.cameras.clone())
}

/// How often the long connections (WebSocket of the state, live views) read
/// the rights of their account again.
pub(crate) const RIGHTS_PERIOD: Duration = Duration::from_secs(5);

/// Tries of [`refreshed`] before an unreadable database counts as a refusal.
const RIGHTS_TRIES: u32 = 3;
/// Pause between two of these tries.
const RIGHTS_RETRY: Duration = Duration::from_millis(300);

/// The rights of `principal` as they are now, for a long connection (state
/// WebSocket, live view) opened before they changed. `None` when what opened
/// it is no longer valid: signed out, session ended, token revoked, password
/// changed, account removed, or accounts created since an open access.
pub(crate) async fn refreshed(state: &ApiState, principal: &Principal) -> Option<Principal> {
    let Some(db) = state.database.get() else {
        return Some(principal.clone());
    };
    if !state.has_users.load(std::sync::atomic::Ordering::Relaxed) {
        return Some(principal.clone());
    }
    for attempt in 1..=RIGHTS_TRIES {
        match current_rights(db, principal).await {
            Ok(now) => return now,
            Err(error) if attempt == RIGHTS_TRIES => {
                tracing::warn!(%error, "rights unreadable, long connection closed");
            }
            Err(_) => tokio::time::sleep(RIGHTS_RETRY).await,
        }
    }
    None
}

/// Checks again the credential `principal` came with.
async fn current_rights(
    db: &rustnvr_storage::Database,
    principal: &Principal,
) -> Result<Option<Principal>, rustnvr_storage::DbError> {
    let now = match &principal.credential {
        // Accounts exist now: an access without one is over.
        Credential::Open => None,
        Credential::Session(hash) => db
            .session_user(hash, unix_ms(SystemTime::now()))
            .await?
            .map(|(username, role, cameras)| Principal::new(Some(username), &role, cameras)),
        Credential::Token(hash) => db.api_token_user(hash).await?.map(token_rights),
        Credential::Password(digest) => {
            let Some(name) = principal.username.as_deref() else {
                return Ok(None);
            };
            match db.user_secret(name).await? {
                Some((hash, role)) if token_hash(&hash) == *digest => {
                    let cameras = db.user_cameras(name).await?;
                    Some(Principal::new(Some(name.to_owned()), &role, cameras))
                }
                _ => None,
            }
        }
    };
    Ok(now.map(|p| p.with(principal.credential.clone())))
}

/// Watches the rights of a long connection on one camera, in a task of its
/// own: the traffic of the connection cannot delay or cut short a check.
/// Stops when dropped.
pub(crate) struct RightsWatch {
    withdrawn: tokio_util::sync::CancellationToken,
    _stop: tokio_util::sync::DropGuard,
}

impl RightsWatch {
    /// Watches `who` on `camera`; `talking`: the right to talk too.
    pub(crate) fn start(
        state: Arc<ApiState>,
        who: Option<Principal>,
        camera: String,
        talking: bool,
    ) -> Self {
        let withdrawn = tokio_util::sync::CancellationToken::new();
        let stop = tokio_util::sync::CancellationToken::new();
        if let Some(who) = who {
            let (withdrawn, stop) = (withdrawn.clone(), stop.clone());
            tokio::spawn(async move {
                let watch = async {
                    loop {
                        tokio::time::sleep(RIGHTS_PERIOD).await;
                        let allowed = match refreshed(&state, &who).await {
                            Some(p) if p.sees(&camera) => {
                                !talking || crate::talk::may_talk(&state, Some(&p)).await
                            }
                            _ => false,
                        };
                        if !allowed {
                            return;
                        }
                    }
                };
                tokio::select! {
                    () = stop.cancelled() => {}
                    () = watch => withdrawn.cancel(),
                }
            });
        }
        Self {
            withdrawn,
            _stop: stop.drop_guard(),
        }
    }

    /// Resolves once the connection must end.
    pub(crate) async fn withdrawn(&self) {
        self.withdrawn.cancelled().await;
    }
}

fn role_name(role: &str) -> &'static str {
    if role == "admin" { "admin" } else { "viewer" }
}

/// Compares without short-circuiting on the first differing byte.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Argon2 hash (PHC string) of a password. CPU-bound: call from a blocking thread.
pub fn hash_password(password: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

/// Password hashes computed at a time. Each Argon2 computation takes about
/// 19 MiB and a core: without a bound, many requests at once (logins, Basic
/// credentials on any route, even without an account) exhaust the memory.
const PASSWORD_CHECKS: usize = 4;

fn password_slots() -> &'static tokio::sync::Semaphore {
    static SLOTS: std::sync::LazyLock<tokio::sync::Semaphore> =
        std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(PASSWORD_CHECKS));
    &SLOTS
}

/// One of the [`PASSWORD_CHECKS`] places to compute a password hash.
type PasswordSlot = tokio::sync::SemaphorePermit<'static>;

/// Whether `password` is the one of `hash`, checked on a blocking thread, a
/// few at a time.
pub(crate) async fn check_password(hash: Option<String>, password: String) -> bool {
    let Ok(slot) = password_slots().acquire().await else {
        return false;
    };
    check_password_in(slot, hash, password).await.0
}

/// [`check_password`] with a slot already taken, given back with the answer
/// for the caller to release. The hash keeps the slot until it is computed,
/// even when nobody waits for it any more (client gone).
///
/// Without a `hash` (unknown account) the answer is no, at the same cost as
/// a real check: it does not reveal which accounts exist.
async fn check_password_in(
    slot: PasswordSlot,
    hash: Option<String>,
    password: String,
) -> (bool, Option<PasswordSlot>) {
    tokio::task::spawn_blocking(move || {
        let right = match hash {
            Some(hash) => verify_password(&hash, &password),
            None => {
                let _ = hash_password(&password);
                false
            }
        };
        (right, Some(slot))
    })
    .await
    .unwrap_or((false, None))
}

/// Checks a password against its stored hash. CPU-bound.
fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

/// A new session token and the hash stored in the database.
pub(crate) fn new_token() -> Result<(String, String), String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let hash = token_hash(&token);
    Ok((token, hash))
}

pub(crate) fn token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_owned())
}

/// The API token of an `Authorization: Bearer` header.
fn bearer(headers: &HeaderMap) -> Option<String> {
    let token = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")?
        .trim();
    token
        .starts_with(API_TOKEN_PREFIX)
        .then(|| token.to_owned())
}

/// The account an API token signs in as, if it is valid (and, given with
/// HTTP Basic, if it belongs to the account named there).
async fn token_principal(
    db: &rustnvr_storage::Database,
    token: &str,
    basic_user: Option<&str>,
) -> Option<Principal> {
    let hash = token_hash(token);
    let user = db.api_token_user(&hash).await.ok()??;
    if basic_user.is_some_and(|name| name != user.username) {
        return None;
    }
    let now = unix_ms(SystemTime::now());
    if user.last_used_ms.is_none_or(|t| now - t >= TOKEN_TOUCH_MS) {
        let _ = db.touch_api_token(user.id, now).await;
    }
    Some(token_rights(user).with(Credential::Token(hash)))
}

/// The rights an API token gives.
fn token_rights(user: rustnvr_storage::TokenUser) -> Principal {
    let mut principal = Principal::new(Some(user.username), &user.role, user.cameras);
    principal.read_only = user.read_only;
    principal.token = true;
    principal
}

fn basic_credentials(headers: &HeaderMap) -> Option<(String, String)> {
    let encoded = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Basic ")?;
    let decoded = B64.decode(encoded.trim()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (u, p) = text.split_once(':')?;
    Some((u.to_owned(), p.to_owned()))
}

/// How many failures `key` (`ip:…` or `user:…`) may have.
fn limit(key: &str) -> u32 {
    if key.starts_with("user:") {
        MAX_ACCOUNT_FAILURES
    } else {
        MAX_FAILURES
    }
}

/// Most keys the failure counter holds: past it, new keys are not counted,
/// so a flood of made-up usernames cannot fill the memory.
const MAX_GUARD_KEYS: usize = 10_000;
/// Longest key kept; a longer username is counted under its first bytes.
const MAX_GUARD_KEY_LEN: usize = 96;

/// `key` cut to [`MAX_GUARD_KEY_LEN`] bytes on a character boundary.
fn guard_key(key: &str) -> &str {
    if key.len() <= MAX_GUARD_KEY_LEN {
        return key;
    }
    let mut end = MAX_GUARD_KEY_LEN;
    while !key.is_char_boundary(end) {
        end -= 1;
    }
    &key[..end]
}

/// Seconds before failures counted since `since` are forgotten.
fn seconds_left(since: Instant) -> u64 {
    FAILURE_WINDOW
        .saturating_sub(since.elapsed())
        .as_secs()
        .max(1)
}

/// Failed attempts: logins by client address and by account
/// (`ApiState::login_guard`), checks of a signed-in account by session
/// (`ApiState::account_guard`, see [`OwnCheck`]).
///
/// Checking a password is slow, so looking at the counter before and counting
/// after lets every attempt sent meanwhile pass. Two ways around it:
/// - [`Self::attempt`] and [`Self::attempt_all`] count first: exact, but right
///   attempts sent together may be refused. For people, who send one at a
///   time;
/// - [`Self::blocked`] again once a password slot is obtained, then
///   [`Self::failed`] before releasing it: right attempts are never refused
///   because of the ones being checked, and at most [`PASSWORD_CHECKS`] - 1
///   wrong ones pass the limit. For the Basic credentials of scripts, which
///   send several requests at once.
#[derive(Default)]
pub(crate) struct LoginGuard {
    failures: std::sync::Mutex<HashMap<String, (u32, Instant)>>,
}

/// An attempt counted by [`LoginGuard::attempt_all`] before its check: the
/// keys it was counted under, with the start of their count.
#[must_use = "an attempt that is neither right nor wrong is given back"]
struct Attempt(Vec<(String, Instant)>);

impl LoginGuard {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (u32, Instant)>> {
        self.failures.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Seconds before `keys` may try again, if blocked.
    fn blocked(&self, keys: &[String]) -> Option<u64> {
        Self::wait(&mut self.lock(), keys)
    }

    /// Forgets the old failures, then [`Self::blocked`].
    fn wait(map: &mut HashMap<String, (u32, Instant)>, keys: &[String]) -> Option<u64> {
        map.retain(|_, (_, since)| since.elapsed() < FAILURE_WINDOW);
        keys.iter()
            .map(|k| guard_key(k))
            .filter_map(|k| map.get(k).map(|v| (k, v)))
            .filter(|(k, (n, _))| *n >= limit(k))
            .map(|(_, (_, since))| seconds_left(*since))
            .max()
    }

    /// Counts an attempt under `key` before it is checked, or gives the
    /// seconds to wait. Unlike [`Self::blocked`] then [`Self::failed`],
    /// parallel attempts cannot all pass while the first ones are still being
    /// checked. A right one is then cleared with [`Self::succeeded`]; one cut
    /// short (client gone) stays counted.
    fn attempt(&self, key: &str) -> Result<(), u64> {
        let key = guard_key(key);
        let mut map = self.lock();
        map.retain(|_, (_, since)| since.elapsed() < FAILURE_WINDOW);
        let (count, since) = map.entry(key.to_owned()).or_insert((0, Instant::now()));
        if *count >= limit(key) {
            return Err(seconds_left(*since));
        }
        *count += 1;
        Ok(())
    }

    /// [`Self::attempt`] under all of `keys` or none: refused by one of them,
    /// it is not counted under the others.
    fn attempt_all(&self, keys: &[String]) -> Result<Attempt, u64> {
        // One lock for both steps: nothing is counted in between.
        let mut map = self.lock();
        match Self::wait(&mut map, keys) {
            Some(wait) => Err(wait),
            None => Ok(Attempt(Self::count(&mut map, keys))),
        }
    }

    /// Takes back `attempt`, and only it: it turned out to be neither right
    /// nor wrong. Earlier failures stay; a count started again since (cleared
    /// by a right attempt, or expired) is left alone.
    fn give_back(&self, attempt: Attempt) {
        let mut map = self.lock();
        for (key, start) in attempt.0 {
            if let Some((count, since)) = map.get_mut(&key)
                && *since == start
            {
                *count -= 1;
                if *count == 0 {
                    map.remove(&key);
                }
            }
        }
    }

    fn failed(&self, keys: &[String]) {
        Self::count(&mut self.lock(), keys);
    }

    /// Adds one under each of `keys`; those counted, with the start of their
    /// count.
    fn count(map: &mut HashMap<String, (u32, Instant)>, keys: &[String]) -> Vec<(String, Instant)> {
        if map.len() >= MAX_GUARD_KEYS {
            map.retain(|_, (_, since)| since.elapsed() < FAILURE_WINDOW);
        }
        let mut counted = Vec::with_capacity(keys.len());
        for k in keys {
            let k = guard_key(k);
            if let Some((count, since)) = map.get_mut(k) {
                *count += 1;
                counted.push((k.to_owned(), *since));
            } else if map.len() < MAX_GUARD_KEYS {
                let now = Instant::now();
                map.insert(k.to_owned(), (1, now));
                counted.push((k.to_owned(), now));
            } else {
                tracing::debug!("login failure counter full, attempt not counted");
            }
        }
        counted
    }

    fn succeeded(&self, keys: &[String]) {
        let mut map = self.lock();
        for k in keys {
            map.remove(guard_key(k));
        }
    }
}

/// What a route of a signed-in account checks again, so that a stolen
/// session is not enough to take the account over. [`MAX_FAILURES`] wrong
/// ones in [`FAILURE_WINDOW`], then 429.
///
/// Counted by session, in a guard of their own:
/// - not under the `ip:` and `user:` keys of the login: whoever holds a
///   stolen session would lock the owner out of the login page, or clear the
///   login failures with a right answer here;
/// - not by account either: they would keep the owner from changing the
///   password, which is what ends the stolen session. The owner signs in
///   again and has a counter of their own; the thief cannot get another
///   session without the password;
/// - not by address, which can be changed at will.
///
/// Passwords and codes are counted apart: the thief can start a two-step
/// setup and give its right code, which must not clear the wrong passwords.
/// All the routes checking the password share one counter.
#[derive(Clone, Copy, Debug)]
pub(crate) enum OwnCheck {
    /// The current password.
    Password,
    /// A code of the authenticator app.
    Code,
}

impl OwnCheck {
    /// The key counting the wrong answers of `principal`.
    fn key(self, principal: &Principal) -> String {
        let check = match self {
            Self::Password => "password",
            Self::Code => "code",
        };
        match &principal.credential {
            Credential::Session(hash) => format!("{check}:session:{hash}"),
            // Basic with the password: its holder has nothing left to guess.
            // API tokens are refused on these routes (`refused_to_tokens`).
            Credential::Password(_) | Credential::Token(_) | Credential::Open => {
                let name = principal.username.as_deref().unwrap_or_default();
                format!("{check}:account:{name}")
            }
        }
    }
}

impl ApiState {
    /// Counts an attempt of a signed-in account, before checking it; 429
    /// after too many wrong ones.
    pub(crate) fn own_attempt(
        &self,
        principal: &Principal,
        check: OwnCheck,
    ) -> Result<(), ApiError> {
        self.account_guard
            .attempt(&check.key(principal))
            .map_err(too_many_attempts)
    }

    /// The attempt was right: forgets the wrong ones of the same kind, and
    /// those only.
    pub(crate) fn own_success(&self, principal: &Principal, check: OwnCheck) {
        self.account_guard.succeeded(&[check.key(principal)]);
    }
}

/// Whether `password` is the one of the signed-in account `username`, for a
/// route that asks for it again; 429 after too many wrong ones.
pub(crate) async fn check_own_password(
    state: &ApiState,
    db: &rustnvr_storage::Database,
    principal: &Principal,
    username: &str,
    password: String,
) -> Result<bool, ApiError> {
    let (hash, _) = db
        .user_secret(username)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?
        .ok_or_else(|| ApiError::bad_request("ce compte n'existe pas dans la base"))?;
    state.own_attempt(principal, OwnCheck::Password)?;
    let right = check_password(Some(hash), password).await;
    if right {
        state.own_success(principal, OwnCheck::Password);
    } else {
        tracing::warn!(user = %username, "wrong password given by a signed-in account");
    }
    Ok(right)
}

impl ApiState {
    /// Whether requests must be authenticated.
    pub(crate) fn auth_required(&self) -> bool {
        self.has_users.load(std::sync::atomic::Ordering::Relaxed) || self.auth.is_some()
    }

    /// Records whether accounts exist (set at startup and on changes).
    pub fn set_has_users(&self, has: bool) {
        self.has_users
            .store(has, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Result of [`identify`].
enum Identified {
    /// Valid credentials, or open access.
    Yes(Principal),
    /// No credentials, or wrong ones.
    No,
    /// Too many failures with these Basic credentials, from this address
    /// or on this account: seconds to wait.
    Blocked(u64),
}

/// The principal of a request coming from `client`: open access, its
/// session cookie, its API token, then its Basic credentials. Basic
/// passwords are the ones guessed by trying: they go through the failure
/// counter of the login page (by address and by account) on every route
/// that reads them, `/auth/status` included. Only the credentials actually
/// checked count: Basic ones next to a valid session are not looked at.
///
/// Right requests sent together are never refused because of the others being
/// checked, unlike at the login page: see [`LoginGuard`].
async fn identify(state: &ApiState, headers: &HeaderMap, client: &str) -> Identified {
    if !state.auth_required() {
        return Identified::Yes(Principal::new(None, "admin", None));
    }
    let db = state.database.get();
    if let (Some(db), Some(token)) = (db, cookie(headers, SESSION_COOKIE))
        && let hash = token_hash(&token)
        && let Ok(Some((username, role, cameras))) =
            db.session_user(&hash, unix_ms(SystemTime::now())).await
    {
        return Identified::Yes(
            Principal::new(Some(username), &role, cameras).with(Credential::Session(hash)),
        );
    }
    let has_users = state.has_users.load(std::sync::atomic::Ordering::Relaxed);
    if let (Some(db), true) = (db, has_users)
        && let Some(token) = bearer(headers)
    {
        return token_principal(db, &token, None)
            .await
            .map_or(Identified::No, Identified::Yes);
    }
    let Some((user, password)) = basic_credentials(headers) else {
        return Identified::No;
    };
    let keys = [format!("ip:{client}"), format!("user:{user}")];
    if let Some(wait) = state.login_guard.blocked(&keys) {
        return Identified::Blocked(wait);
    }
    match basic_principal(state, &keys, user.clone(), password).await {
        BasicCheck::Right(principal) => {
            state.login_guard.succeeded(&keys);
            Identified::Yes(principal)
        }
        BasicCheck::Wrong => {
            tracing::warn!(%client, "failed Basic authentication");
            state.audit(Some(&user), client, "login_failed", 401).await;
            Identified::No
        }
        BasicCheck::Blocked(wait) => Identified::Blocked(wait),
    }
}

/// Result of [`basic_principal`].
enum BasicCheck {
    /// The account, or the credentials of the configuration file.
    Right(Principal),
    /// Wrong credentials, already counted.
    Wrong,
    /// Not checked: too many failures while it was waiting for its turn.
    /// Seconds to wait.
    Blocked(u64),
}

/// Checks Basic credentials: a password or an API token of an account, or the
/// credentials of the configuration file. Wrong ones are counted under `keys`.
async fn basic_principal(
    state: &ApiState,
    keys: &[String],
    user: String,
    password: String,
) -> BasicCheck {
    let wrong = || {
        state.login_guard.failed(keys);
        BasicCheck::Wrong
    };
    let has_users = state.has_users.load(std::sync::atomic::Ordering::Relaxed);
    if let Some(db) = state.database.get()
        && has_users
    {
        if password.starts_with(API_TOKEN_PREFIX) {
            return token_principal(db, &password, Some(&user))
                .await
                .map_or_else(wrong, BasicCheck::Right);
        }
        let (hash, role) = db.user_secret(&user).await.ok().flatten().unzip();
        let digest = hash.as_deref().map(token_hash);
        let Ok(slot) = password_slots().acquire().await else {
            return wrong();
        };
        // The requests sent together all passed the first look at the counter:
        // look again now that it is this one's turn. The slot is held until
        // a failure is counted, so that the next request sees it.
        if let Some(wait) = state.login_guard.blocked(keys) {
            return BasicCheck::Blocked(wait);
        }
        let (right, slot) = check_password_in(slot, hash, password).await;
        let (true, Some(digest), Some(role)) = (right, digest, role) else {
            return wrong();
        };
        // The password alone is not enough for an account with a second
        // step, and Basic cannot carry its code: a token is needed.
        if !matches!(db.user_totp(&user).await, Ok(None)) {
            tracing::warn!(%user, "HTTP Basic refused: this account has a two-step login, use an API token");
            return wrong();
        }
        drop(slot);
        // Unreadable rights: no camera rather than all of them.
        let cameras = db.user_cameras(&user).await.unwrap_or(Some(Vec::new()));
        return BasicCheck::Right(
            Principal::new(Some(user), &role, cameras).with(Credential::Password(digest)),
        );
    }
    // Configuration credentials (no database, or no account yet).
    let Some((u, p)) = state.auth.as_ref() else {
        return wrong();
    };
    // Evaluate both comparisons to avoid revealing which one failed.
    let ok = constant_time_eq(user.as_bytes(), u.as_bytes())
        & constant_time_eq(password.as_bytes(), p.expose().as_bytes());
    if ok {
        BasicCheck::Right(Principal::new(Some(user), "admin", None))
    } else {
        wrong()
    }
}

/// The address a request comes from: the peer of the connection, or, when
/// that peer is a declared reverse proxy, the client it names.
///
/// `X-Forwarded-For` lists the client then each proxy passed, each proxy
/// appending the address it received the request from: read from the right,
/// the first address that is not a trusted proxy is the client (anything
/// further left was written by that client, or by proxies not trusted).
/// From any other peer the header is ignored: a client could name anyone
/// and never be locked out.
pub(crate) fn client_ip(
    proxies: &[rustnvr_core::config::TrustedProxy],
    peer: std::net::IpAddr,
    headers: &HeaderMap,
) -> std::net::IpAddr {
    let trusted = |ip: std::net::IpAddr| proxies.iter().any(|p| p.contains(ip));
    let peer = peer.to_canonical();
    if !trusted(peer) {
        return peer;
    }
    let named = |name: &str| {
        headers
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(|a| {
                a.trim()
                    .parse::<std::net::IpAddr>()
                    .map(|ip| ip.to_canonical())
            })
            .collect::<Vec<_>>()
    };
    for address in named("x-forwarded-for").into_iter().rev() {
        match address {
            Ok(ip) if trusted(ip) => {}
            Ok(ip) => return ip,
            // Not an address: nothing left of it can be believed.
            Err(_) => return peer,
        }
    }
    // Nginx's `X-Real-IP`, when it is the only one given.
    match named("x-real-ip").pop() {
        Some(Ok(ip)) => ip,
        _ => peer,
    }
}

impl ApiState {
    /// [`client_ip`] with the proxies of `web.trusted_proxies`.
    pub(crate) fn client_ip(
        &self,
        peer: std::net::IpAddr,
        headers: &HeaderMap,
    ) -> std::net::IpAddr {
        client_ip(
            self.trusted_proxies.get().map_or(&[], Vec::as_slice),
            peer,
            headers,
        )
    }
}

/// Routes reachable without credentials.
/// Path of the health check, always reachable without authentication.
const HEALTH_PATH: &str = "/api/v1/health";

fn public(path: &str) -> bool {
    !path.starts_with("/api/")
        || matches!(
            path,
            "/api/v1/auth/status" | "/api/v1/auth/login" | "/api/v1/auth/setup"
        )
        // Translation files: needed by the login page, they hold no secret.
        || path == "/api/v1/languages"
        || path
            .strip_prefix("/api/v1/languages/")
            .is_some_and(|f| !f.is_empty() && !f.contains('/'))
        // Event clips: their name is the secret (128 random bits), given
        // only on MQTT and to the webhooks, for Home Assistant.
        || path
            .strip_prefix("/api/v1/clips/")
            .is_some_and(|f| !f.is_empty() && !f.contains('/'))
}

/// Requests allowed to viewers: reading, their own session and password,
/// and opening a WebRTC live view (a POST, but it changes nothing).
fn viewer_may(method: &Method, path: &str) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        // The MCP endpoint: each tool is weighed against the account there
        // (`mcp::authz`), a viewer or a read-only token only reads.
        || path == MCP_PATH
        // Their own session, password, second step and tokens.
        || path.starts_with("/api/v1/auth/")
        // What they have seen of the « Quoi de neuf ».
        || (*method == Method::POST && path == "/api/v1/whats-new/seen")
        || (*method == Method::POST
            && path
                .strip_prefix("/api/v1/cameras/")
                .and_then(|p| {
                    p.strip_suffix("/live/webrtc")
                        .or_else(|| p.strip_suffix("/export"))
                })
                .is_some_and(|id| !id.is_empty() && !id.contains('/')))
        // Playing a sound through a camera: the « parler » right is checked
        // there (`talk::may_talk`).
        || (*method == Method::POST
            && path
                .strip_prefix("/api/v1/cameras/")
                .and_then(|p| p.split_once("/sounds/"))
                .is_some_and(|(id, rest)| {
                    !id.is_empty()
                        && !id.contains('/')
                        && (rest == "stop"
                            || rest
                                .strip_suffix("/play")
                                .is_some_and(|s| !s.is_empty() && !s.contains('/')))
                }))
        // Saying a text through a loudspeaker: same rights as talking.
        || (*method == Method::POST
            && path
                .strip_prefix("/api/v1/cameras/")
                .and_then(|p| p.strip_suffix("/say"))
                .is_some_and(|id| !id.is_empty() && !id.contains('/')))
        // Exporting a journey changes nothing either.
        || (*method == Method::POST
            && path
                .strip_prefix("/api/v1/journeys/")
                .and_then(|p| p.strip_suffix("/export"))
                .is_some_and(|id| !id.is_empty() && !id.contains('/')))
}

/// Settings read by administrators only: a viewer has no page showing them,
/// and they name servers, shares and accounts.
fn admin_only_read(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/settings"
            | "/api/v1/mqtt"
            | "/api/v1/storage/destinations"
            | "/api/v1/devices/video"
            | "/api/v1/audit"
            | "/api/v1/mcp/settings"
            // Known plates with the name of their owner, address of the server.
            | "/api/v1/ai"
    )
    // Face recognition: enrolled people and their thumbnails are biometric
    // data, for administrators only (people, their faces, a thumbnail).
    || biometric(path)
}

/// Enrolled people, their faces and thumbnails: refused to read-only tokens
/// too, whatever their account (they are often given to scripts).
fn biometric(path: &str) -> bool {
    path.starts_with("/api/v1/ai/faces/")
}

/// Why an API token may not use a route, whatever its account: a token is
/// given to a script or another program, and must not be enough to take
/// over the accounts, every stored password or the program itself.
fn refused_to_tokens(path: &str) -> Option<&'static str> {
    let under = |root: &str| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    if path.starts_with("/api/v1/auth/") || path.starts_with("/api/v1/users") {
        Some("un jeton d'API ne peut pas gérer les comptes, les mots de passe ni les jetons")
    } else if under("/api/v1/backup")
        || under("/api/v1/backups")
        || under("/api/v1/restore")
        || under("/api/v1/vault")
    {
        // Backup jobs, restoring, receiving: where the recordings and the
        // configuration go, and what replaces them. (The routes of the
        // senders of backups never get here: their origin code is checked
        // by the route, see `require_auth`.)
        Some(
            "un jeton d'API ne peut ni faire ni restaurer de sauvegarde : elle contient tous les mots de passe",
        )
    } else if path == "/api/v1/updates/install" {
        Some("un jeton d'API ne peut pas installer de version")
    } else if path == "/api/v1/rclone/install" {
        Some("un jeton d'API ne peut pas installer de programme")
    } else if under("/api/v1/rclone") {
        Some(
            "un jeton d'API ne peut pas régler les services en ligne : ils reçoivent les sauvegardes",
        )
    } else {
        None
    }
}

/// Path of the MCP endpoint.
const MCP_PATH: &str = "/api/v1/mcp";

/// The camera a route is about, from its path: `/cameras/{id}…`,
/// `/recordings/{destination}/{camera}/…` and `/ai/captures/{camera}/…`.
///
/// The path is read as sent: an identifier written with `%xx` matches no
/// camera of an account limited to some, which is then refused.
fn path_camera(path: &str) -> Option<&str> {
    let mut parts = path.strip_prefix("/api/v1/")?.split('/');
    match parts.next()? {
        "cameras" => parts.next(),
        "recordings" => parts.nth(1),
        "ai" => (parts.next()? == "captures")
            .then(|| parts.next())
            .flatten(),
        _ => None,
    }
}

/// Requests written to the activity log: those that change something.
/// Left out: what only looks or tests (live view, connection tests, network
/// search), camera moves, and the login routes, which write their own line.
fn audited(method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    let Some(route) = path.strip_prefix("/api/v1") else {
        return false;
    };
    // The MCP server writes `mcp:<tool>` itself, for the tools that act.
    !(matches!(
        route,
        "/mcp"
            | "/auth/login"
            | "/auth/setup"
            | "/cameras/probe"
            | "/cameras/usb/preview"
            | "/ai/test"
            | "/ai/probe"
            | "/ai/vision/models"
            | "/webhooks/test"
            | "/updates/check"
            | "/backup/inspect"
            | "/events/delete/preview"
            | "/ai/captures/delete/preview"
    ) || route.starts_with("/discovery/")
        || route.ends_with("/live/webrtc")
        || route.ends_with("/probe")
        || route.ends_with("/ptz/move")
        || route.ends_with("/ptz/stop")
        || route.ends_with("/goto"))
}

/// Lines of the activity log kept: this many days, and this many lines.
pub const AUDIT_DAYS: u64 = 180;
/// See [`AUDIT_DAYS`].
pub const AUDIT_LINES: u32 = 50_000;

impl ApiState {
    /// Adds a line to the activity log (nothing without a database).
    pub(crate) async fn audit(
        &self,
        username: Option<&str>,
        client: &str,
        action: &str,
        status: u16,
    ) {
        let Some(db) = self.database.get() else {
            return;
        };
        // A name typed at the login page is anything: keep it short.
        let username = username.map(|u| u.chars().take(64).collect::<String>());
        if let Err(e) = db
            .add_audit(
                unix_ms(SystemTime::now()),
                username.as_deref(),
                client,
                action,
                status,
            )
            .await
        {
            tracing::warn!(error = %e, "cannot write the activity log");
        }
    }
}

/// True when a state-changing request (or a WebSocket) comes from a page of
/// another origin.
///
/// The page's origin must name this server as the browser reached it (the
/// `Host` header). Behind a reverse proxy, which says so with its
/// `X-Forwarded-*` headers (a page cannot add them itself), the host may
/// come without its port: Nginx Proxy Manager forwards `Host: $host`, the
/// name only, so only names are compared there (or `X-Forwarded-Host`, when
/// the proxy gives it).
fn cross_origin(headers: &HeaderMap) -> bool {
    let get = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let (Some(origin), Some(host)) = (get(header::ORIGIN), get(header::HOST)) else {
        return false; // non-browser clients send no Origin
    };
    let Some((_, origin)) = origin.split_once("://") else {
        return true; // "null" (sandboxed page, local file)
    };
    let origin = origin.trim_end_matches('/');
    if origin.eq_ignore_ascii_case(host) {
        return false;
    }
    let proxied = [
        "x-forwarded-for",
        "x-forwarded-proto",
        "x-forwarded-host",
        "x-real-ip",
    ]
    .iter()
    .any(|h| headers.contains_key(*h));
    if !proxied {
        return true;
    }
    if let Some(forwarded) = get(header::HeaderName::from_static("x-forwarded-host")) {
        return !origin.eq_ignore_ascii_case(forwarded.split(',').next().unwrap_or("").trim());
    }
    !hostname(origin).eq_ignore_ascii_case(hostname(host))
}

/// `name` of `name:port` (`[v6]:port` too).
fn hostname(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    authority
        .rsplit_once(':')
        .map_or(authority, |(name, _)| name)
}

/// Whether `host` (`Host` header) can only be this server: an address, or a
/// name nobody can register on the Internet, or one of `names`.
///
/// Without accounts, anyone reaching RustNVR is its administrator. A web page
/// could then reach it from the browser of someone at home, by making its own
/// domain point to the address of RustNVR (« DNS rebinding »): the browser
/// takes both for the same site, but still sends the name of that domain.
fn own_host(host: &str, names: &[String]) -> bool {
    let name = hostname(host.trim()).trim_end_matches('.');
    let name = name.to_ascii_lowercase();
    if name.is_empty() {
        return false;
    }
    name.parse::<std::net::IpAddr>().is_ok()
        || !name.contains('.')
        || [
            ".local",
            ".localhost",
            ".localdomain",
            ".lan",
            ".home",
            ".home.arpa",
            ".internal",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        || names.iter().any(|n| n.eq_ignore_ascii_case(&name))
}

/// Whether a request must be refused because RustNVR has no account yet and
/// is called by a name that is not known to be its own.
fn foreign_host(state: &ApiState, req: &Request) -> bool {
    if state.auth_required() {
        return false;
    }
    // A reverse proxy declared by the user answers for its names.
    let proxied = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|c| {
            let peer = c.0.ip().to_canonical();
            state
                .trusted_proxies
                .get()
                .is_some_and(|p| p.iter().any(|p| p.contains(peer)))
        });
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        // HTTP/2 names it in the address.
        .or_else(|| req.uri().authority().map(|a| a.as_str()));
    !proxied
        && host.is_some_and(|h| !own_host(h, state.host_names.get().map_or(&[], Vec::as_slice)))
}

/// Middleware: authenticates `/api/` requests and enforces roles.
pub(crate) async fn require_auth(
    State(state): State<Arc<ApiState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_owned();
    let mutating = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    // A WebSocket (live view, real-time state) is not bound by the browser's
    // same-origin rule, and the session cookie goes with it to any page of
    // the same site (another port of the same address): checked like a change.
    let websocket = req
        .headers()
        .get(header::UPGRADE)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
    if (mutating || websocket) && path.starts_with("/api/") && cross_origin(req.headers()) {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "cross-origin request refused",
        )
        .into_response();
    }
    // The container health check, with or without accounts; and the routes
    // of the senders of backups, which check the token of their origin
    // themselves (it opens nothing else).
    if path == HEALTH_PATH || crate::vault::sender_route(&path) {
        return next.run(req).await;
    }
    if path.starts_with("/api/") && foreign_host(&state, &req) {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "tant que RustNVR n'a pas de compte, ouvrez-le par son adresse IP, ou ajoutez ce nom à web.tls_names (ou votre reverse proxy à web.trusted_proxies) dans config.toml",
        )
        .into_response();
    }
    // Without accounts there is no login page: everything stays behind Basic.
    if public(&path) && state.database.get().is_some() {
        return next.run(req).await;
    }
    let client = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| state.client_ip(c.0.ip(), req.headers()).to_string())
        .unwrap_or_default();
    let principal = match identify(&state, req.headers(), &client).await {
        Identified::Yes(principal) => principal,
        Identified::Blocked(wait) => return too_many_attempts(wait).into_response(),
        Identified::No => {
            tracing::debug!(%path, "rejected unauthenticated request");
            let mut response = ApiError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "authentication required",
            )
            .into_response();
            // Without accounts (configuration credentials only), let browsers
            // ask for them as before; with accounts, the interface shows its
            // login page instead of the browser prompt.
            if state.database.get().is_none() {
                response.headers_mut().insert(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Basic realm=\"RustNVR\", charset=\"UTF-8\""),
                );
            }
            return response;
        }
    };
    let method = req.method().clone();
    let username = principal.username.clone();
    let response = if principal.token
        && let Some(reason) = refused_to_tokens(&path)
    {
        ApiError::new(StatusCode::FORBIDDEN, "forbidden", reason).into_response()
    } else if principal.read_only && !viewer_may(&method, &path) {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "jeton d'API en lecture seule",
        )
        .into_response()
    } else if !principal.admin() && !viewer_may(&method, &path) {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "ce compte ne peut que consulter (rôle lecteur)",
        )
        .into_response()
    } else if !principal.admin() && admin_only_read(&path) {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "ces réglages sont réservés aux administrateurs",
        )
        .into_response()
    } else if principal.read_only && biometric(&path) {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "un jeton d'API en lecture seule ne peut pas lire les visages",
        )
        .into_response()
    } else if let Some(camera) = path_camera(&path)
        && !principal.sees(camera)
    {
        // As for a camera that does not exist: nothing says there is one.
        ApiError::not_found(format!("no camera {camera:?}")).into_response()
    } else {
        req.extensions_mut().insert(principal);
        next.run(req).await
    };
    if audited(&method, &path) {
        let route = path.strip_prefix("/api/v1").unwrap_or(&path);
        state
            .audit(
                username.as_deref(),
                &client,
                &format!("{method} {route}"),
                response.status().as_u16(),
            )
            .await;
    }
    response
}

fn session_cookie(token: &str, secure: bool) -> HeaderValue {
    let max_age = SESSION_DAYS * 86_400;
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static(""))
}

fn clear_cookie() -> HeaderValue {
    HeaderValue::from_static("rustnvr_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
}

/// The cookie is marked `Secure` when the browser's page is HTTPS.
fn over_https(state: &ApiState, headers: &HeaderMap) -> bool {
    browser_https(
        state.https.load(std::sync::atomic::Ordering::Relaxed),
        headers,
    )
}

/// Whether the browser reached this server over HTTPS. A reverse proxy says
/// so with `X-Forwarded-Proto` (the first one, the browser's): it wins over
/// the built-in HTTPS, which may only be the hop between the proxy and
/// RustNVR (Home Assistant on `http://…:8123` forwarding to RustNVR over
/// HTTPS). A `Secure` cookie on an HTTP page is dropped by the browser: the
/// login would succeed but the session would never come back.
fn browser_https(builtin: bool, headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map_or(builtin, |proto| proto.trim().eq_ignore_ascii_case("https"))
}

/// `GET /auth/status` (public).
#[derive(Serialize)]
pub(crate) struct StatusDto {
    /// Authentication is required.
    required: bool,
    /// Accounts can be managed (database available).
    accounts: bool,
    /// No account yet: the first administrator can be created.
    setup: bool,
    /// The current user, if logged in.
    user: Option<Principal>,
}

pub(crate) async fn status(
    State(state): State<Arc<ApiState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Json<StatusDto> {
    let has_users = state.has_users.load(std::sync::atomic::Ordering::Relaxed);
    let client = state.client_ip(peer.ip(), &headers).to_string();
    // Basic credentials here are counted like anywhere else: this public
    // route must not let a password be guessed without limit.
    let user = match identify(&state, &headers, &client).await {
        Identified::Yes(principal) => Some(principal),
        Identified::No | Identified::Blocked(_) => None,
    };
    Json(StatusDto {
        required: state.auth_required(),
        accounts: state.database.get().is_some(),
        setup: state.database.get().is_some() && !has_users,
        user,
    })
}

/// The answer to credentials guessed too many times: wait `seconds`.
fn too_many_attempts(seconds: u64) -> ApiError {
    ApiError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "too_many_attempts",
        format!(
            "trop de tentatives : réessayez dans {} min",
            seconds.div_ceil(60)
        ),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LoginInput {
    username: String,
    password: String,
    /// Code of the authenticator app, or a recovery code, for an account
    /// with a two-step login.
    #[serde(default)]
    code: Option<String>,
}

async fn open_session(
    state: &ApiState,
    username: &str,
    role: &str,
    headers: &HeaderMap,
    client: &str,
) -> Result<Response, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("no database"))?;
    let (token, hash) = new_token().map_err(ApiError::unavailable)?;
    let now = unix_ms(SystemTime::now());
    db.create_session(&hash, username, now, now + SESSION_DAYS * 86_400_000)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    let cameras = db
        .user_cameras(username)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    state.audit(Some(username), client, "login", 200).await;
    let mut response =
        Json(Principal::new(Some(username.to_owned()), role, cameras)).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        session_cookie(&token, over_https(state, headers)),
    );
    Ok(response)
}

/// Result of [`check_login`].
enum LoginCheck {
    /// Everything is right: the role of the account.
    Right(String),
    /// Unknown account or wrong password.
    BadCredentials,
    /// Right password; the account has a second step and no code came.
    CodeMissing,
    /// Right password, wrong code or one already used.
    BadCode,
}

/// Checks the credentials of a login. An error: they could not be checked.
async fn check_login(
    db: &rustnvr_storage::Database,
    input: &LoginInput,
) -> Result<LoginCheck, ApiError> {
    let unavailable = |e: rustnvr_storage::DbError| ApiError::unavailable(e.to_string());
    let secret = db.user_secret(&input.username).await.map_err(unavailable)?;
    let (hash, role) = secret.unzip();
    let right = check_password(hash, input.password.clone()).await;
    let (true, Some(role)) = (right, role) else {
        return Ok(LoginCheck::BadCredentials);
    };
    if let Some(secret) = db.user_totp(&input.username).await.map_err(unavailable)? {
        let Some(code) = input.code.as_deref().filter(|c| !c.trim().is_empty()) else {
            return Ok(LoginCheck::CodeMissing);
        };
        if !second_step(db, &input.username, &secret, code).await? {
            return Ok(LoginCheck::BadCode);
        }
    }
    Ok(LoginCheck::Right(role))
}

/// `POST /auth/login`.
pub(crate) async fn login(
    State(state): State<Arc<ApiState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<LoginInput>,
) -> Result<Response, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    let client = state.client_ip(peer.ip(), &headers).to_string();
    let keys = [format!("ip:{client}"), format!("user:{}", input.username)];
    // Counted before the check, which is slow: attempts sent together must
    // not all pass. One cut short (client gone) stays counted.
    let attempt = state
        .login_guard
        .attempt_all(&keys)
        .map_err(too_many_attempts)?;
    let (code, message) = match check_login(db, &input).await {
        Ok(LoginCheck::Right(role)) => {
            state.login_guard.succeeded(&keys);
            tracing::info!(user = %input.username, %client, "login");
            return open_session(&state, &input.username, &role, &headers, &client).await;
        }
        Ok(LoginCheck::CodeMissing) => {
            // The password was right: the interface asks for the code. Not a
            // failure, but not a login that clears the earlier ones either.
            state.login_guard.give_back(attempt);
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "totp_required",
                "code de vérification requis",
            ));
        }
        Err(e) => {
            state.login_guard.give_back(attempt);
            return Err(e);
        }
        Ok(LoginCheck::BadCredentials) => {
            tracing::warn!(user = %input.username, %client, "failed login");
            ("bad_credentials", "identifiant ou mot de passe incorrect")
        }
        Ok(LoginCheck::BadCode) => {
            tracing::warn!(user = %input.username, %client, "failed login (code)");
            ("bad_code", "code incorrect ou déjà utilisé")
        }
    };
    state
        .audit(Some(&input.username), &client, "login_failed", 401)
        .await;
    Err(ApiError::new(StatusCode::UNAUTHORIZED, code, message))
}

/// Checks the second step of a login: a code of the authenticator app (each
/// one works once), or a recovery code (each one works once).
pub(crate) async fn second_step(
    db: &rustnvr_storage::Database,
    username: &str,
    secret: &str,
    code: &str,
) -> Result<bool, ApiError> {
    let unavailable = |e: rustnvr_storage::DbError| ApiError::unavailable(e.to_string());
    let now = unix_ms(SystemTime::now()) / 1000;
    if let Some(step) = crate::totp::matching_step(secret, code, now) {
        return db.use_totp_step(username, step).await.map_err(unavailable);
    }
    let recovery = crate::totp::normalize_recovery(code);
    if recovery.len() != 8 {
        return Ok(false);
    }
    db.use_recovery_code(username, &token_hash(&recovery))
        .await
        .map_err(unavailable)
}

/// `POST /auth/logout`.
pub(crate) async fn logout(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let (Some(db), Some(token)) = (state.database.get(), cookie(&headers, SESSION_COOKIE)) {
        let _ = db.delete_session(&token_hash(&token)).await;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, clear_cookie());
    response
}

fn check_new_password(password: &str) -> Result<(), ApiError> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(ApiError::bad_request(format!(
            "le mot de passe doit faire au moins {MIN_PASSWORD} caractères"
        )));
    }
    Ok(())
}

fn check_username(name: &str) -> Result<(), ApiError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'));
    if ok {
        Ok(())
    } else {
        Err(ApiError::bad_request(
            "identifiant : 1 à 64 caractères parmi a-z, 0-9, . _ - @",
        ))
    }
}

async fn hash(password: String) -> Result<String, ApiError> {
    let _slot = password_slots()
        .acquire()
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?
        .map_err(ApiError::unavailable)
}

/// `POST /auth/setup`: creates the first administrator (only without accounts).
pub(crate) async fn setup(
    State(state): State<Arc<ApiState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<LoginInput>,
) -> Result<Response, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    if state.has_users.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "un compte existe déjà",
        ));
    }
    let client = state.client_ip(peer.ip(), &headers).to_string();
    // With configuration credentials, only their owner may create accounts.
    if state.auth.is_some() {
        match identify(&state, &headers, &client).await {
            Identified::Yes(_) => {}
            Identified::Blocked(wait) => return Err(too_many_attempts(wait)),
            Identified::No => {
                return Err(ApiError::new(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "authentication required",
                ));
            }
        }
    }
    check_username(&input.username)?;
    check_new_password(&input.password)?;
    let hash = hash(input.password).await?;
    let created = db
        .create_user(&input.username, &hash, "admin", unix_ms(SystemTime::now()))
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    if !created {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "identifiant déjà utilisé",
        ));
    }
    new_account_seen(db, &input.username).await;
    state.set_has_users(true);
    tracing::info!(user = %input.username, "first administrator created");
    state
        .audit(Some(&input.username), &client, "POST /auth/setup", 200)
        .await;
    open_session(&state, &input.username, "admin", &headers, &client).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PasswordInput {
    current: String,
    new: String,
    /// Revoke the API tokens of the account too (absent: yes).
    #[serde(default)]
    revoke_tokens: Option<bool>,
}

/// The signed-in account of a request and its name (not open access).
pub(crate) fn signed_in(
    principal: Option<axum::Extension<Principal>>,
) -> Result<(Principal, String), ApiError> {
    principal
        .and_then(|p| p.0.username.clone().map(|name| (p.0, name)))
        .ok_or_else(|| ApiError::bad_request("aucun compte connecté"))
}

/// `PUT /auth/password`: changes one's own password. The sessions of the
/// account end and its API tokens are revoked, unless asked to keep them.
pub(crate) async fn change_password(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Json(input): Json<PasswordInput>,
) -> Result<StatusCode, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    let (principal, username) = signed_in(principal)?;
    if !check_own_password(&state, db, &principal, &username, input.current).await? {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "mot de passe actuel incorrect",
        ));
    }
    check_new_password(&input.new)?;
    let hash = hash(input.new).await?;
    let revoke_tokens = input.revoke_tokens.unwrap_or(true);
    let password = rustnvr_storage::NewPassword {
        hash: &hash,
        revoke_tokens,
    };
    db.update_user(&username, Some(password), None)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    tracing::info!(user = %username, revoke_tokens, "password changed");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(crate) struct UserDto {
    username: String,
    role: &'static str,
    created_ms: i64,
    /// Cameras a viewer sees (`null`: all of them).
    cameras: Option<Vec<String>>,
    /// The two-step login is on.
    totp: bool,
    /// May talk through the cameras (viewers; administrators always may).
    talk: bool,
}

/// `GET /users` (admin).
/// `GET /users` (administrators: the interface lists accounts to them only).
pub(crate) async fn users(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
) -> Result<Json<Vec<UserDto>>, ApiError> {
    if is_viewer(principal.as_ref()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "la liste des comptes est réservée aux administrateurs",
        ));
    }
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    let list = db
        .users()
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    Ok(Json(
        list.into_iter()
            .map(|u| UserDto {
                role: role_name(&u.role),
                username: u.username,
                created_ms: u.created_ms,
                cameras: u.cameras,
                totp: u.totp,
                talk: u.talk,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserInput {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    role: Option<String>,
    /// Cameras a viewer sees: absent, unchanged; `null`, all of them.
    #[serde(default, deserialize_with = "given")]
    cameras: Option<Option<Vec<String>>>,
    /// May talk through the cameras: absent, unchanged (no right for a new
    /// account).
    #[serde(default)]
    talk: Option<bool>,
    /// With a new password: revoke the API tokens of the account too
    /// (absent: yes). Without one, tokens are never touched.
    #[serde(default)]
    revoke_tokens: Option<bool>,
}

/// A field that was sent, `null` included (told apart from an absent one).
fn given<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// The cameras given for an account, checked: they must exist.
fn check_cameras(
    state: &ApiState,
    cameras: Option<Vec<String>>,
) -> Result<Option<Vec<String>>, ApiError> {
    let Some(mut list) = cameras else {
        return Ok(None);
    };
    list.sort();
    list.dedup();
    if let Some(unknown) = list.iter().find(|id| state.camera(id).is_none()) {
        return Err(ApiError::bad_request(format!(
            "caméra inconnue : {unknown:?}"
        )));
    }
    Ok(Some(list))
}

fn parse_role(role: Option<&str>) -> Result<Option<&'static str>, ApiError> {
    match role {
        None => Ok(None),
        Some("admin") => Ok(Some("admin")),
        Some("viewer") => Ok(Some("viewer")),
        Some(_) => Err(ApiError::bad_request("rôle : admin ou viewer")),
    }
}

async fn admins(state: &ApiState) -> Result<usize, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    Ok(db
        .users()
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?
        .iter()
        .filter(|u| u.role == "admin")
        .count())
}

/// A new account starts with the « Quoi de neuf » of the running release
/// seen: nothing to tell it.
async fn new_account_seen(db: &rustnvr_storage::Database, username: &str) {
    if let Err(e) = crate::whats_new::mark_seen(db, username).await {
        tracing::warn!(error = %e, "cannot record the release seen by a new account");
    }
}

/// `POST /users` (admin).
pub(crate) async fn create_user(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<UserInput>,
) -> Result<StatusCode, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    let username = input.username.unwrap_or_default();
    check_username(&username)?;
    let password = input
        .password
        .ok_or_else(|| ApiError::bad_request("mot de passe obligatoire"))?;
    check_new_password(&password)?;
    let role = parse_role(input.role.as_deref())?.unwrap_or("viewer");
    let cameras = check_cameras(&state, input.cameras.flatten())?;
    let hash = hash(password).await?;
    if !db
        .create_user(&username, &hash, role, unix_ms(SystemTime::now()))
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "identifiant déjà utilisé",
        ));
    }
    new_account_seen(db, &username).await;
    if cameras.is_some() {
        db.set_user_cameras(&username, cameras.as_deref())
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?;
    }
    if input.talk == Some(true) {
        db.set_user_talk(&username, true)
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?;
    }
    state.set_has_users(true);
    tracing::info!(user = %username, role, "account created");
    Ok(StatusCode::CREATED)
}

/// `PUT /users/{name}` (admin): new password, role and/or visible cameras.
/// A new password revokes the API tokens of the account, unless asked to
/// keep them.
pub(crate) async fn update_user(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
    Json(input): Json<UserInput>,
) -> Result<StatusCode, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    let role = parse_role(input.role.as_deref())?;
    let cameras = input
        .cameras
        .map(|c| check_cameras(&state, c))
        .transpose()?;
    if role == Some("viewer") {
        let (_, current) = db
            .user_secret(&name)
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?
            .ok_or_else(|| ApiError::not_found(format!("aucun compte {name:?}")))?;
        if current == "admin" && admins(&state).await? <= 1 {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "conflict",
                "il faut garder au moins un administrateur",
            ));
        }
    }
    let hash = match input.password {
        Some(p) => {
            check_new_password(&p)?;
            Some(hash(p).await?)
        }
        None => None,
    };
    let revoke_tokens = input.revoke_tokens.unwrap_or(true);
    let password = hash.as_deref().map(|hash| rustnvr_storage::NewPassword {
        hash,
        revoke_tokens,
    });
    if !db
        .update_user(&name, password, role)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?
    {
        return Err(ApiError::not_found(format!("aucun compte {name:?}")));
    }
    // Read at every request: in effect at once, without logging out.
    if let Some(cameras) = &cameras {
        db.set_user_cameras(&name, cameras.as_deref())
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?;
    }
    // Read when talking starts: in effect at the next press.
    if let Some(talk) = input.talk {
        db.set_user_talk(&name, talk)
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?;
    }
    if role.is_some() {
        // Sessions carry the old rights: log the account out everywhere (a
        // new password already did).
        let _ = db.delete_sessions_of(&name).await;
    }
    if hash.is_some() {
        tracing::info!(user = %name, revoke_tokens, "password changed by an administrator");
    }
    tracing::info!(user = %name, "account changed");
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /users/{name}` (admin).
pub(crate) async fn delete_user(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("accounts need the database"))?;
    let (_, role) = db
        .user_secret(&name)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("aucun compte {name:?}")))?;
    if role == "admin" && admins(&state).await? <= 1 {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "il faut garder au moins un administrateur",
        ));
    }
    db.delete_user(&name)
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    let remaining = db.users().await.map(|u| !u.is_empty()).unwrap_or(true);
    state.set_has_users(remaining);
    tracing::info!(user = %name, "account deleted");
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /audit` parameters.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuditQuery {
    /// Lines older than this one (the `id` of the last line received).
    before: Option<i64>,
    limit: Option<u32>,
    /// Only the actions starting so (`mcp:`: the MCP tools that acted).
    action: Option<String>,
}

/// A line of the activity log.
#[derive(Serialize)]
pub(crate) struct AuditDto {
    id: i64,
    at_ms: i64,
    /// Account (`null`: none known).
    username: Option<String>,
    /// Address of the client.
    client: String,
    /// `login`, `login_failed`, or `METHOD /path` of a request.
    action: String,
    /// HTTP status of the answer.
    status: u16,
}

/// `GET /audit?before=&limit=` (administrators): the activity of the
/// accounts, newest first.
pub(crate) async fn audit(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    axum::extract::Query(q): axum::extract::Query<AuditQuery>,
) -> Result<Json<Vec<AuditDto>>, ApiError> {
    if is_viewer(principal.as_ref()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "le journal d'activité est réservé aux administrateurs",
        ));
    }
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("the activity log needs the database"))?;
    let list = db
        .audit(
            q.before,
            q.limit.unwrap_or(100).clamp(1, 500),
            q.action.as_deref().filter(|a| !a.is_empty()),
        )
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    Ok(Json(
        list.into_iter()
            .map(|e| AuditDto {
                id: e.id,
                at_ms: e.at_ms,
                username: e.username,
                client: e.client,
                action: e.action,
                status: e.status,
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                *k,
                HeaderValue::from_str(v).unwrap_or(HeaderValue::from_static("")),
            );
        }
        h
    }

    #[test]
    fn origins_are_checked_strictly_unless_a_proxy_dropped_the_port() {
        let direct = |origin: &str, host: &str| {
            cross_origin(&headers(&[("origin", origin), ("host", host)]))
        };
        assert!(!direct("https://192.168.1.211:8080", "192.168.1.211:8080"));
        assert!(!direct("https://NVR.lan", "nvr.lan"));
        // Another service of the same address: refused.
        assert!(direct("https://192.168.1.211:9443", "192.168.1.211:8080"));
        assert!(direct("https://evil.example", "192.168.1.211:8080"));
        assert!(direct("null", "192.168.1.211:8080"));
        // No Origin (scripts, curl): not a browser page.
        assert!(!cross_origin(&headers(&[("host", "nvr.lan")])));
        // Nginx Proxy Manager: `Host: $host`, without the port.
        let npm = |origin: &str, host: &str| {
            cross_origin(&headers(&[
                ("origin", origin),
                ("host", host),
                ("x-forwarded-proto", "https"),
                ("x-forwarded-for", "192.168.1.20"),
            ]))
        };
        assert!(!npm("https://nvr.example.org:8443", "nvr.example.org"));
        assert!(!npm("https://nvr.example.org", "nvr.example.org"));
        assert!(npm("https://evil.example", "nvr.example.org"));
        // A proxy giving X-Forwarded-Host: that one, exactly.
        let fwd = |origin: &str| {
            cross_origin(&headers(&[
                ("origin", origin),
                ("host", "127.0.0.1:8080"),
                ("x-forwarded-host", "nvr.example.org:8443"),
            ]))
        };
        assert!(!fwd("https://nvr.example.org:8443"));
        assert!(fwd("https://nvr.example.org:9000"));
        assert_eq!(hostname("[::1]:8080"), "::1");
        assert_eq!(hostname("nvr.lan"), "nvr.lan");
    }

    #[test]
    fn the_cookie_follows_the_browsers_scheme() {
        let none = HeaderMap::new();
        assert!(browser_https(true, &none), "built-in HTTPS, no proxy");
        assert!(!browser_https(false, &none), "plain HTTP, no proxy");
        let proto = |v: &str| headers(&[("x-forwarded-proto", v)]);
        // Home Assistant on HTTP, RustNVR behind it over HTTPS: no `Secure`.
        assert!(!browser_https(true, &proto("http")));
        // An HTTPS proxy in front of plain HTTP: `Secure`.
        assert!(browser_https(false, &proto("https")));
        assert!(browser_https(false, &proto("HTTPS, http")));
        assert!(!browser_https(true, &proto("http, https")));
    }

    /// The counter never holds more than its cap, and a very long username
    /// is counted under its first bytes.
    #[test]
    fn login_guard_is_bounded() {
        let guard = LoginGuard::default();
        for i in 0..MAX_GUARD_KEYS + 50 {
            guard.failed(&[format!("user:u{i}")]);
        }
        assert_eq!(guard.lock().len(), MAX_GUARD_KEYS);
        let long = format!("user:{}", "é".repeat(500));
        let guard = LoginGuard::default();
        for _ in 0..MAX_ACCOUNT_FAILURES {
            guard.failed(std::slice::from_ref(&long));
        }
        assert!(guard.lock().keys().all(|k| k.len() <= MAX_GUARD_KEY_LEN));
        assert!(guard.blocked(&[long]).is_some());
    }

    /// One address waits after 5 failures; the account itself only after
    /// 20 failures from all addresses, so a stranger cannot lock it with 5.
    #[test]
    fn addresses_lock_sooner_than_accounts() {
        let guard = LoginGuard::default();
        let from = |ip: u8| [format!("ip:10.0.0.{ip}"), "user:admin".to_owned()];
        for _ in 0..5 {
            guard.failed(&from(1));
        }
        assert!(
            guard.blocked(&from(1)).is_some(),
            "the guessing address waits"
        );
        assert!(
            guard.blocked(&from(2)).is_none(),
            "the owner elsewhere does not"
        );
        for ip in 2..=4 {
            for _ in 0..5 {
                guard.failed(&from(ip));
            }
        }
        assert!(
            guard.blocked(&from(9)).is_some(),
            "20 failures: the account waits"
        );
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn the_client_behind_a_declared_proxy_is_the_one_it_names() {
        use rustnvr_core::config::TrustedProxy;
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        let proxies = [
            TrustedProxy::parse("192.168.1.5").unwrap(),
            TrustedProxy::parse("10.0.0.0/8").unwrap(),
        ];
        let from = |peer: &str, pairs: &[(&'static str, &str)]| {
            client_ip(&proxies, ip(peer), &headers(pairs))
        };
        // No proxy involved.
        assert_eq!(from("203.0.113.7", &[]), ip("203.0.113.7"));
        // A client naming itself someone else is not believed.
        assert_eq!(
            from("203.0.113.7", &[("x-forwarded-for", "198.51.100.1")]),
            ip("203.0.113.7")
        );
        // Through the declared proxy: the client it names.
        assert_eq!(
            from("192.168.1.5", &[("x-forwarded-for", "203.0.113.7")]),
            ip("203.0.113.7")
        );
        // What the client itself wrote on the left is not believed either.
        assert_eq!(
            from(
                "192.168.1.5",
                &[("x-forwarded-for", "198.51.100.1, 203.0.113.7")]
            ),
            ip("203.0.113.7")
        );
        // A chain of declared proxies; IPv4 seen through an IPv6 socket.
        assert_eq!(
            from(
                "::ffff:192.168.1.5",
                &[("x-forwarded-for", "203.0.113.7, 10.1.2.3")]
            ),
            ip("203.0.113.7")
        );
        // Only proxies named, garbage, or nothing: the proxy itself.
        assert_eq!(
            from("192.168.1.5", &[("x-forwarded-for", "10.1.2.3")]),
            ip("192.168.1.5")
        );
        assert_eq!(
            from(
                "192.168.1.5",
                &[("x-forwarded-for", "203.0.113.7, pas-une-adresse")]
            ),
            ip("192.168.1.5")
        );
        assert_eq!(from("192.168.1.5", &[]), ip("192.168.1.5"));
        assert_eq!(
            from("192.168.1.5", &[("x-real-ip", "203.0.113.9")]),
            ip("203.0.113.9")
        );

        // Two clients behind the proxy no longer share one lockout.
        let guard = LoginGuard::default();
        let key = |client: &str| {
            vec![format!(
                "ip:{}",
                from("192.168.1.5", &[("x-forwarded-for", client)])
            )]
        };
        for _ in 0..MAX_FAILURES {
            guard.failed(&key("203.0.113.7"));
        }
        assert!(guard.blocked(&key("203.0.113.7")).is_some());
        assert!(guard.blocked(&key("203.0.113.8")).is_none());

        assert!(TrustedProxy::parse("0.0.0.0/0").is_err());
        assert!(TrustedProxy::parse("192.168.1.0/33").is_err());
        assert!(TrustedProxy::parse("proxy.lan").is_err());
        assert!(
            TrustedProxy::parse("fd00::/8")
                .unwrap()
                .contains(ip("fd12::1"))
        );
        assert!(
            !TrustedProxy::parse("192.168.1.0/24")
                .unwrap()
                .contains(ip("192.168.2.1"))
        );
    }

    #[test]
    fn compares_bytes() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secre"));
    }

    #[test]
    fn hashes_and_verifies_passwords() {
        let h = hash_password("correct horse").expect("hash");
        assert!(h.starts_with("$argon2"));
        assert!(verify_password(&h, "correct horse"));
        assert!(!verify_password(&h, "wrong horse"));
        let (t1, h1) = new_token().expect("token");
        let (t2, _) = new_token().expect("token");
        assert_ne!(t1, t2);
        assert_eq!(token_hash(&t1), h1);
        assert_eq!(h1.len(), 64);
    }

    #[test]
    fn reads_cookies_and_blocks_after_failures() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; rustnvr_session=abc; b=2"),
        );
        assert_eq!(cookie(&h, SESSION_COOKIE).as_deref(), Some("abc"));
        let guard = LoginGuard::default();
        let keys = ["ip:1.2.3.4".to_owned()];
        for _ in 0..MAX_FAILURES {
            assert!(guard.blocked(&keys).is_none());
            guard.failed(&keys);
        }
        assert!(guard.blocked(&keys).is_some());
        guard.succeeded(&keys);
        assert!(guard.blocked(&keys).is_none());
    }

    /// Counted before being checked: attempts still being checked count too.
    /// Each session, and each kind of check, has its own counter.
    #[test]
    fn own_checks_are_counted_first_and_by_session() {
        let session = |hash: &str| {
            Principal::new(Some("anne".to_owned()), "viewer", None)
                .with(Credential::Session(hash.to_owned()))
        };
        let (stolen, owner) = (session(&"a".repeat(64)), session(&"b".repeat(64)));
        let guard = LoginGuard::default();
        let password = OwnCheck::Password.key(&stolen);
        assert!(password.len() <= MAX_GUARD_KEY_LEN, "the key is not cut");
        for _ in 0..MAX_FAILURES {
            assert!(guard.attempt(&password).is_ok());
        }
        assert!(guard.attempt(&password).is_err_and(|wait| wait > 0));
        assert!(guard.attempt(&OwnCheck::Password.key(&owner)).is_ok());
        let code = OwnCheck::Code.key(&stolen);
        assert!(guard.attempt(&code).is_ok());
        guard.succeeded(&[code]);
        assert!(guard.attempt(&password).is_err(), "a right code clears it");
        guard.succeeded(std::slice::from_ref(&password));
        assert!(guard.attempt(&password).is_ok());
    }

    fn login_keys(ip: u8, user: &str) -> [String; 2] {
        [format!("ip:10.0.0.{ip}"), format!("user:{user}")]
    }

    fn counted(guard: &LoginGuard, key: &str) -> u32 {
        guard.lock().get(key).map_or(0, |(n, _)| *n)
    }

    /// A login refused by one of its keys is not counted under the other: a
    /// blocked address cannot use up the attempts of an account, nor can
    /// attempts on a blocked account block the address.
    #[test]
    fn logins_are_counted_first_under_both_keys_or_none() {
        let guard = LoginGuard::default();
        for _ in 0..40 {
            let _ = guard.attempt_all(&login_keys(1, "admin"));
        }
        assert_eq!(counted(&guard, "ip:10.0.0.1"), MAX_FAILURES);
        assert_eq!(counted(&guard, "user:admin"), MAX_FAILURES);
        for ip in 2..=4 {
            for _ in 0..40 {
                let _ = guard.attempt_all(&login_keys(ip, "admin"));
            }
        }
        assert_eq!(counted(&guard, "user:admin"), MAX_ACCOUNT_FAILURES);
        assert!(guard.attempt_all(&login_keys(5, "admin")).is_err());
        assert_eq!(counted(&guard, "ip:10.0.0.5"), 0);
        assert!(guard.attempt_all(&login_keys(5, "anne")).is_ok());
    }

    /// Threads racing on the counter get exactly the limit.
    #[test]
    fn racing_logins_get_exactly_the_limit() {
        let guard = LoginGuard::default();
        let passed = std::sync::atomic::AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..50 {
                        if guard.attempt_all(&login_keys(1, "admin")).is_ok() {
                            passed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        assert_eq!(passed.into_inner(), MAX_FAILURES);
    }

    /// Giving an attempt back takes that one only, and never touches a count
    /// started again since.
    #[test]
    fn an_attempt_given_back_leaves_the_other_failures() {
        let guard = LoginGuard::default();
        let keys = login_keys(1, "admin");
        let give_one_back = || match guard.attempt_all(&keys) {
            Ok(attempt) => guard.give_back(attempt),
            Err(_) => panic!("blocked"),
        };
        give_one_back();
        assert!(guard.lock().is_empty(), "nothing left behind");
        for _ in 0..MAX_FAILURES - 1 {
            guard.failed(&keys);
        }
        for _ in 0..10 {
            give_one_back();
        }
        assert_eq!(counted(&guard, "ip:10.0.0.1"), MAX_FAILURES - 1);
        assert_eq!(counted(&guard, "user:admin"), MAX_FAILURES - 1);

        let Ok(old) = guard.attempt_all(&keys) else {
            panic!("blocked");
        };
        guard.succeeded(&keys);
        std::thread::sleep(Duration::from_millis(2));
        guard.failed(&keys);
        guard.give_back(old);
        assert_eq!(counted(&guard, "ip:10.0.0.1"), 1);
        assert_eq!(counted(&guard, "user:admin"), 1);
    }

    /// Logins counted first keep the table bounded too; one that found no
    /// room gives back nothing.
    #[test]
    fn counted_logins_are_bounded() {
        let guard = LoginGuard::default();
        for i in 0..MAX_GUARD_KEYS {
            guard.failed(&[format!("user:u{i}")]);
        }
        let Ok(attempt) = guard.attempt_all(&login_keys(1, "u0")) else {
            panic!("blocked");
        };
        assert_eq!(guard.lock().len(), MAX_GUARD_KEYS);
        assert_eq!(counted(&guard, "user:u0"), 2);
        guard.give_back(attempt);
        assert_eq!(counted(&guard, "user:u0"), 1);
        assert_eq!(guard.lock().len(), MAX_GUARD_KEYS);
    }

    #[test]
    fn without_accounts_only_known_names_are_served() {
        let names = ["nvr.example.com".to_owned()];
        for host in [
            "192.168.1.20:8080",
            "[fd00::1]:8080",
            "[::1]",
            "localhost:8080",
            "nas",
            "NAS.local:8080",
            "rustnvr.home.arpa.",
            "nvr.example.com:443",
            "NVR.example.com",
        ] {
            assert!(own_host(host, &names), "{host}");
        }
        for host in [
            "evil.example",
            "evil.example:8080",
            "192.168.1.20.evil.example",
            "local.evil.example",
            "a.nvr.example.com",
            "",
        ] {
            assert!(!own_host(host, &names), "{host}");
        }
    }

    #[test]
    fn detects_cross_origin_requests() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static("nvr.local:8080"));
        assert!(!cross_origin(&h), "no Origin: not a browser form");
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://nvr.local:8080"),
        );
        assert!(!cross_origin(&h));
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(cross_origin(&h));
        for path in [
            "/api/v1/backup",
            "/api/v1/backup/restore",
            "/api/v1/backup/auto/run",
            "/api/v1/updates/install",
            "/api/v1/rclone/install",
            "/api/v1/rclone/remotes/drive",
            "/api/v1/backups",
            "/api/v1/backups/jobs/nas/run",
            "/api/v1/restore/open",
            "/api/v1/vault/origins",
            "/api/v1/users/anne",
            "/api/v1/auth/tokens",
        ] {
            assert!(refused_to_tokens(path).is_some(), "{path}");
        }
        for path in [
            "/api/v1/updates",
            "/api/v1/cameras",
            "/api/v1/mcp",
            "/api/v1/backupsx",
        ] {
            assert!(refused_to_tokens(path).is_none(), "{path}");
        }
        assert!(admin_only_read("/api/v1/ai"));
        assert!(!admin_only_read("/api/v1/ai/captures"));
        // Face recognition (biometric): people, faces and thumbnails are
        // administrators-only even on GET.
        assert!(admin_only_read("/api/v1/ai/faces/people"));
        assert!(admin_only_read("/api/v1/ai/faces/people/7"));
        assert!(admin_only_read("/api/v1/ai/faces/thumb/42"));
        assert!(viewer_may(&Method::GET, "/api/v1/cameras"));
        assert!(viewer_may(&Method::POST, "/api/v1/journeys/41/export"));
        assert!(!viewer_may(&Method::POST, "/api/v1/journeys/41/x/export"));
        assert!(!viewer_may(&Method::PUT, "/api/v1/journeys/settings"));
        assert!(!viewer_may(&Method::PUT, "/api/v1/cameras/a"));
        assert!(viewer_may(&Method::POST, "/api/v1/auth/logout"));
        assert!(viewer_may(&Method::POST, "/api/v1/whats-new/seen"));
        assert!(!viewer_may(&Method::POST, "/api/v1/whats-new"));
        assert!(viewer_may(
            &Method::POST,
            "/api/v1/cameras/a/sounds/builtin-beep/play"
        ));
        assert!(viewer_may(&Method::POST, "/api/v1/cameras/a/sounds/stop"));
        assert!(!viewer_may(
            &Method::POST,
            "/api/v1/cameras/a/sounds/x/y/play"
        ));
        assert!(!viewer_may(&Method::POST, "/api/v1/cameras/a/sounds//play"));
        assert!(!viewer_may(&Method::POST, "/api/v1/sounds"));
        assert!(!viewer_may(&Method::DELETE, "/api/v1/sounds/x"));
        assert!(viewer_may(&Method::POST, "/api/v1/cameras/a/say"));
        assert!(!viewer_may(&Method::POST, "/api/v1/cameras/a/b/say"));
        assert!(!viewer_may(&Method::POST, "/api/v1/speech/install"));
        assert!(viewer_may(
            &Method::POST,
            "/api/v1/cameras/jardin/live/webrtc"
        ));
        assert!(!viewer_may(
            &Method::POST,
            "/api/v1/cameras/a/b/live/webrtc"
        ));
        assert!(!viewer_may(&Method::POST, "/api/v1/cameras"));
        assert!(!viewer_may(&Method::PUT, "/api/v1/cameras/jardin/audio"));
        // Exporting an extract changes nothing.
        assert!(viewer_may(&Method::POST, "/api/v1/cameras/jardin/export"));
        assert!(!viewer_may(&Method::PUT, "/api/v1/cameras/jardin/export"));
    }

    #[test]
    fn only_the_login_and_the_event_clips_are_public() {
        assert!(public("/index.html"));
        assert!(public("/api/v1/auth/login"));
        assert!(public("/api/v1/clips/0123456789abcdef0123456789abcdef.mp4"));
        assert!(!public("/api/v1/clips/"));
        assert!(!public("/api/v1/clips/a/b.mp4"));
        assert!(!public("/api/v1/cameras"));
        assert!(!public("/api/v1/exports/x.mp4"));
    }
}
