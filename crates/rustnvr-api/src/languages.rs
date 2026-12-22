//! Translation files added by the user, next to the configuration
//! (`<config folder>/lang/<code>.json`): texts of the interface by key, like
//! the files served with it (`lang/<code>.json`, from `web/src/locales/`),
//! over which they win. Each file names its language in itself under
//! `language.name`. They
//! let a translator see their work without waiting for a release, or anyone
//! change a few words (`fr.json`, `en.json` too).
//!
//! Public routes (the login page is translated too): a file holds no secret,
//! its name is checked and its content must be a JSON object of strings.

use crate::dto::{LanguageDto, LanguagesDto};
use crate::routes::ApiError;
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, State};
use std::collections::BTreeMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use tracing::warn;

/// Key of the name of the language, in itself (« Dansk »).
const NAME_KEY: &str = "language.name";

/// Largest translation file read (the full interface is about 200 KB).
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Whether `code` names a language: `da`, `pt-br`, `zh-hant`… (lowercase
/// letters, an optional region or script).
fn valid_code(code: &str) -> bool {
    rustnvr_core::config::valid_language_code(code)
}

/// Reads one translation file: its texts, or why it was refused.
fn read_file(path: &FsPath) -> Result<BTreeMap<String, String>, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err(format!("larger than {MAX_FILE_BYTES} bytes"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("not a JSON object of texts ({e})"))
}

/// The translation files of `dir`, with the number of texts translated.
fn scan(dir: &FsPath) -> Vec<LanguageDto> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<LanguageDto> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let code = name.strip_suffix(".json")?.to_owned();
            if !valid_code(&code) {
                return None;
            }
            match read_file(&e.path()) {
                Ok(texts) => Some(LanguageDto {
                    code,
                    name: texts
                        .get(NAME_KEY)
                        .map(|n| n.trim().to_owned())
                        .filter(|n| !n.is_empty()),
                    translated: texts.values().filter(|v| !v.trim().is_empty()).count(),
                }),
                Err(problem) => {
                    warn!(file = %e.path().display(), problem, "translation file ignored");
                    None
                }
            }
        })
        .collect();
    found.sort_by(|a, b| a.code.cmp(&b.code));
    found
}

fn lang_dir(state: &ApiState) -> Option<PathBuf> {
    state.lang_dir.get().cloned()
}

/// `GET /languages`: the translation files added next to the configuration.
pub(crate) async fn list(State(state): State<Arc<ApiState>>) -> Json<LanguagesDto> {
    let languages = match lang_dir(&state) {
        Some(dir) => tokio::task::spawn_blocking(move || scan(&dir))
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let server = state
        .server_language
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    Json(LanguagesDto { languages, server })
}

/// Body of `PUT /settings/language`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LanguageInput {
    /// A language code, or `null`: not chosen.
    language: Option<String>,
}

/// `PUT /settings/language` (administrators): the language of RustNVR
/// itself, stored in `settings.ui.toml`; Home Assistant gets its entity
/// names again in it.
pub(crate) async fn set_server(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<LanguageInput>,
) -> Result<Json<LanguagesDto>, ApiError> {
    let language = input
        .language
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty());
    if let Some(bad) = language.as_ref().filter(|l| !valid_code(l)) {
        return Err(ApiError::bad_request(format!(
            "{bad:?} n'est pas un code de langue (fr, en, pt-br…)"
        )));
    }
    crate::routes::control(&state)?
        .set_language(language)
        .await?;
    Ok(list(State(state)).await)
}

/// `GET /languages/{code}`: the texts of one of them (key → text).
pub(crate) async fn file(
    State(state): State<Arc<ApiState>>,
    Path(code): Path<String>,
) -> Result<Json<BTreeMap<String, String>>, ApiError> {
    let missing = || ApiError::not_found(format!("aucun fichier de traduction {code:?}"));
    if !valid_code(&code) {
        return Err(missing());
    }
    let dir = lang_dir(&state).ok_or_else(missing)?;
    let path = dir.join(format!("{code}.json"));
    if !path.is_file() {
        return Err(missing());
    }
    let read = path.clone();
    match tokio::task::spawn_blocking(move || read_file(&read)).await {
        Ok(Ok(texts)) => Ok(Json(texts)),
        Ok(Err(problem)) => {
            warn!(file = %path.display(), problem, "translation file ignored");
            Err(ApiError::bad_request(format!(
                "fichier de traduction {code}.json illisible : {problem}"
            )))
        }
        Err(e) => Err(ApiError::internal(e.to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn language_codes() {
        for ok in ["da", "de", "fr", "en", "pt-br", "zh-hant", "nds"] {
            assert!(valid_code(ok), "{ok}");
        }
        for bad in [
            "DA", "en-US", "d", "dans", "da-", "da-x", "../da", "da/x", "da.json", "",
        ] {
            assert!(!valid_code(bad), "{bad}");
        }
    }

    #[test]
    fn scans_valid_files_only() {
        let dir = std::env::temp_dir().join(format!("rustnvr-lang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("da.json"),
            r#"{"common.cancel":"Annuller","common.close":"","language.name":" Dansk "}"#,
        )
        .unwrap();
        std::fs::write(dir.join("de.json"), r#"["not", "an object"]"#).unwrap();
        std::fs::write(dir.join("en.json"), r#"{"common.cancel":"Stop"}"#).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        std::fs::write(dir.join("Da.json"), "{}").unwrap();
        let found = scan(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let codes: Vec<_> = found
            .iter()
            .map(|l| (l.code.as_str(), l.name.as_deref(), l.translated))
            .collect();
        assert_eq!(codes, [("da", Some("Dansk"), 2), ("en", None, 1)]);
    }
}
