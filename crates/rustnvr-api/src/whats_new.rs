//! « Quoi de neuf »: what each release brings, shown once to every account
//! after an update (a small banner, then a window), and kept in « À propos ».
//!
//! - The texts are in `whatsnew/<release>.toml` (next to this crate's
//!   `Cargo.toml`), built into the program by `build.rs`: nothing is fetched,
//!   it works without internet. One file per final release (never a
//!   pre-release); `scripts/release.sh` refuses a release without it.
//! - Each entry has a kind (`new`, `improved`, `fixed`, `changed`,
//!   `action`), an audience (`all`, `admin`), its text in French and English
//!   and possibly a page of the interface (`link`, a path such as
//!   `/settings`). The tests check every file.
//! - What an account has seen is kept in the database (`last_seen_version`).
//!   An account that has seen nothing yet is shown the running release only;
//!   a new account starts with it seen. Without the database or an account
//!   (open access, configuration credentials), the interface keeps it in the
//!   browser and sends it as `seen`.
//! - A viewer is not shown the entries for administrators (`admin`).
//! - Under a pre-release nothing is unread: the texts are final with the
//!   release.

use crate::auth::Principal;
use crate::routes::ApiError;
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use rustnvr_core::config::{OFFICIAL_REPOSITORY, is_newer_version};
use rustnvr_storage::Database;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, LazyLock};

include!(concat!(env!("OUT_DIR"), "/whatsnew.rs"));

/// What an entry is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    New,
    Improved,
    Fixed,
    Changed,
    /// Something to do by hand (a change that breaks a setup).
    Action,
}

/// Who an entry is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Audience {
    #[default]
    All,
    Admin,
}

/// One `whatsnew/<release>.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseFile {
    /// Publication day, `2026-12-20`.
    date: String,
    #[serde(default, rename = "entry")]
    entries: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    kind: Kind,
    #[serde(default)]
    audience: Audience,
    fr: String,
    en: String,
    link: Option<String>,
}

#[derive(Debug)]
struct Release {
    version: &'static str,
    date: String,
    entries: Vec<Entry>,
}

/// `2026.12.02`: a final release as tags name it.
fn release_name(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    matches!(parts.as_slice(), [y, m, n]
        if y.len() == 4 && m.len() == 2 && n.len() == 2
            && [y, m, n].iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())))
}

/// `2026-12-20`.
fn day(date: &str) -> bool {
    date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Reads and checks one file.
fn parse(version: &'static str, text: &str) -> Result<Release, String> {
    if !release_name(version) {
        return Err(format!(
            "{version}: the file must be named after a final release (2026.12.02.toml)"
        ));
    }
    let file: ReleaseFile = toml::from_str(text).map_err(|e| format!("{version}: {e}"))?;
    if !day(&file.date) {
        return Err(format!("{version}: date must read 2026-12-20"));
    }
    for (i, e) in file.entries.iter().enumerate() {
        let n = i + 1;
        if e.fr.trim().is_empty() || e.en.trim().is_empty() {
            return Err(format!("{version}, entry {n}: fr and en are both required"));
        }
        if let Some(link) = &e.link
            && (!link.starts_with('/') || link.starts_with("//") || link.contains("://"))
        {
            return Err(format!(
                "{version}, entry {n}: link must be a page of the interface (/settings)"
            ));
        }
    }
    Ok(Release {
        version,
        date: file.date,
        entries: file.entries,
    })
}

/// Every release, newest first. A broken file is left out (the tests
/// refuse it before a release).
fn releases() -> &'static [Release] {
    static RELEASES: LazyLock<Vec<Release>> = LazyLock::new(|| {
        let mut list: Vec<Release> = FILES
            .iter()
            .filter_map(|(version, text)| {
                parse(version, text)
                    .inspect_err(|e| tracing::warn!(error = %e, "« Quoi de neuf » file left out"))
                    .ok()
            })
            .collect();
        list.sort_by(|a, b| {
            if is_newer_version(a.version, b.version) {
                std::cmp::Ordering::Less
            } else if is_newer_version(b.version, a.version) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        list
    });
    &RELEASES
}

/// Releases not seen yet, newest first, among `known` (newest first) up to
/// `current`.
fn unread<'a>(current: &str, seen: Option<&str>, known: &[&'a str]) -> Vec<&'a str> {
    if current.contains('-') {
        return Vec::new();
    }
    known
        .iter()
        .copied()
        .filter(|v| !is_newer_version(v, current))
        .filter(|v| match seen {
            Some(seen) => is_newer_version(v, seen),
            None => *v == current,
        })
        .collect()
}

/// Query of `GET /whats-new`.
#[derive(Deserialize)]
pub(crate) struct WhatsNewQuery {
    /// Language of the texts: French for `fr…`, English otherwise.
    lang: Option<String>,
    /// Without the database or an account: the release this browser saw.
    seen: Option<String>,
}

/// `GET /whats-new`.
#[derive(Debug, Serialize)]
pub(crate) struct WhatsNew {
    /// Running release.
    current: String,
    /// The server keeps what this account has seen (otherwise the browser).
    tracked: bool,
    /// Releases not seen yet, newest first.
    unread: Vec<String>,
    /// Every release up to the running one, newest first.
    releases: Vec<ReleaseDto>,
}

#[derive(Debug, Serialize)]
struct ReleaseDto {
    version: String,
    date: String,
    /// Its page with the full notes.
    url: String,
    entries: Vec<EntryDto>,
}

#[derive(Debug, Serialize)]
struct EntryDto {
    kind: Kind,
    text: String,
    link: Option<String>,
}

fn view(current: &str, tracked: bool, seen: Option<&str>, french: bool, admin: bool) -> WhatsNew {
    let shown: Vec<&Release> = releases()
        .iter()
        .filter(|r| !is_newer_version(r.version, current))
        .collect();
    let versions: Vec<&str> = shown.iter().map(|r| r.version).collect();
    WhatsNew {
        current: current.to_owned(),
        tracked,
        unread: unread(current, seen, &versions)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        releases: shown
            .into_iter()
            .map(|r| ReleaseDto {
                version: r.version.to_owned(),
                date: r.date.clone(),
                url: format!("{OFFICIAL_REPOSITORY}/releases/tag/v{}", r.version),
                entries: r
                    .entries
                    .iter()
                    .filter(|e| admin || e.audience == Audience::All)
                    .map(|e| EntryDto {
                        kind: e.kind,
                        text: if french { &e.fr } else { &e.en }.clone(),
                        link: e.link.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The account whose seen release the database keeps, if any.
fn tracked_account<'a>(
    state: &'a ApiState,
    principal: Option<&axum::Extension<Principal>>,
) -> Option<(&'a Database, String)> {
    Some((state.database.get()?, principal?.username.clone()?))
}

pub(crate) async fn get(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Query(query): Query<WhatsNewQuery>,
) -> Result<Json<WhatsNew>, ApiError> {
    let current = rustnvr_core::release_version();
    let french = query
        .lang
        .as_deref()
        .is_some_and(|l| l.to_ascii_lowercase().starts_with("fr"));
    let admin = !crate::auth::is_viewer(principal.as_ref());
    let stored = match tracked_account(&state, principal.as_ref()) {
        Some((db, user)) => db
            .user_seen_version(&user)
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?,
        None => None,
    };
    Ok(Json(match stored {
        // An account of the database: what it saw, or nothing yet.
        Some(seen) => view(current, true, seen.as_deref(), french, admin),
        // What the browser saw; nothing saved there yet means its first
        // visit, with nothing to tell.
        None => view(
            current,
            false,
            Some(query.seen.as_deref().unwrap_or(current)),
            french,
            admin,
        ),
    }))
}

/// `POST /whats-new/seen`: the account has seen the running release (the
/// interface keeps it itself when the answer of `GET` was not `tracked`).
pub(crate) async fn seen(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
) -> Result<StatusCode, ApiError> {
    if let Some((db, user)) = tracked_account(&state, principal.as_ref()) {
        mark_seen(db, &user)
            .await
            .map_err(|e| ApiError::unavailable(e.to_string()))?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Records the running release as seen by `user`, unless it saw a newer
/// one (a release installed again over a newer one).
pub async fn mark_seen(db: &Database, user: &str) -> Result<(), rustnvr_storage::DbError> {
    let current = rustnvr_core::release_version();
    let newer = match db.user_seen_version(user).await? {
        Some(Some(seen)) => is_newer_version(current, &seen),
        Some(None) => true,
        None => false,
    };
    if newer {
        db.set_user_seen_version(user, current).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_valid() {
        assert!(!FILES.is_empty(), "no whatsnew/*.toml embedded");
        for (version, text) in FILES {
            parse(version, text).unwrap_or_else(|e| panic!("{e}"));
        }
        assert_eq!(releases().len(), FILES.len());
    }

    #[test]
    fn files_are_checked() {
        let ok = "date = \"2026-12-20\"\n[[entry]]\nkind = \"new\"\nfr = \"a\"\nen = \"b\"\nlink = \"/settings\"\n";
        assert!(parse("2026.12.02", ok).is_ok());
        assert!(parse("2026.12.02-rc.1", ok).is_err(), "pre-release");
        assert!(parse("2026.12.2", ok).is_err(), "named like the tags");
        assert!(parse("2026.12.02", &ok.replace("en = \"b\"", "en = \" \"")).is_err());
        assert!(parse("2026.12.02", &ok.replace("/settings", "https://x.org")).is_err());
        assert!(parse("2026.12.02", &ok.replace("/settings", "//x.org")).is_err());
        assert!(parse("2026.12.02", &ok.replace("\"new\"", "\"news\"")).is_err());
        assert!(parse("2026.12.02", &ok.replace("2026-12-20", "20/12/2026")).is_err());
        assert!(parse("2026.12.02", &format!("{ok}typo = 1\n")).is_err());
    }

    #[test]
    fn unread_releases() {
        let known = ["2026.12.02", "2026.12.01", "2026.11.12"];
        // Nothing seen yet: the running release only.
        assert_eq!(unread("2026.12.02", None, &known), ["2026.12.02"]);
        assert!(
            unread("2026.12.03", None, &known).is_empty(),
            "no file for it"
        );
        // Skipped releases come together.
        assert_eq!(
            unread("2026.12.02", Some("2026.11.11"), &known),
            ["2026.12.02", "2026.12.01", "2026.11.12"]
        );
        assert!(unread("2026.12.02", Some("2026.12.02"), &known).is_empty());
        // A pre-release shows nothing; its final release is new to it.
        assert!(unread("2026.12.03-rc.1", Some("2026.11.11"), &known).is_empty());
        assert_eq!(
            unread("2026.12.02", Some("2026.12.02-rc.3"), &known),
            ["2026.12.02"]
        );
    }

    #[test]
    fn viewers_do_not_get_the_entries_for_administrators() {
        let Some(r) = releases()
            .iter()
            .find(|r| r.entries.iter().any(|e| e.audience == Audience::Admin))
        else {
            return;
        };
        let count = |admin| {
            view(r.version, true, None, true, admin)
                .releases
                .iter()
                .find(|d| d.version == r.version)
                .map(|d| d.entries.len())
        };
        assert!(count(false) < count(true));
    }
}
