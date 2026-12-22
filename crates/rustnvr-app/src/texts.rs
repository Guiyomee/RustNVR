//! Texts RustNVR sends in its own language (`web.language`): the names of
//! the Home Assistant entities, keys `homeAssistant.*` of the translation
//! files of the interface, and those of the recognized objects
//! (`objects.*`, `common.person`) they use. Those of `web/src/locales` are built in (see
//! `build.rs`); a file added next to the configuration
//! (`<config folder>/lang/<code>.json`) wins over them, like in the
//! interface. A text a language does not have is taken in English.

use rustnvr_mqtt::{BUILTIN_SOUNDS, Names, RECORD_MODE_KEYS, server_text};
use std::collections::HashMap;
use std::path::Path;
use tracing::warn;

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// Language of the names when none is chosen: those Home Assistant always
/// had.
pub const DEFAULT_LANGUAGE: &str = "fr";

/// Largest translation file read (the full interface is about 200 KB).
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// The texts of the server in a JSON translation file.
fn server_texts(json: &str) -> HashMap<String, String> {
    serde_json::from_str::<HashMap<String, serde_json::Value>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| match v {
            serde_json::Value::String(t) if server_text(&k) && !t.trim().is_empty() => Some((k, t)),
            _ => None,
        })
        .collect()
}

fn built_in(code: &str) -> HashMap<String, String> {
    LOCALES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, json)| server_texts(json))
        .unwrap_or_default()
}

fn added(lang_dir: Option<&Path>, code: &str) -> HashMap<String, String> {
    let Some(path) = lang_dir.map(|d| d.join(format!("{code}.json"))) else {
        return HashMap::new();
    };
    if !path.is_file() {
        return HashMap::new();
    }
    let read = std::fs::metadata(&path)
        .map_err(|e| e.to_string())
        .and_then(|m| {
            if m.len() > MAX_FILE_BYTES {
                Err(format!("larger than {MAX_FILE_BYTES} bytes"))
            } else {
                std::fs::read_to_string(&path).map_err(|e| e.to_string())
            }
        });
    match read {
        Ok(json) => server_texts(&json),
        Err(problem) => {
            warn!(file = %path.display(), problem, "translation file ignored");
            HashMap::new()
        }
    }
}

/// The texts of `code`, built in then added.
fn texts(lang_dir: Option<&Path>, code: &str) -> HashMap<String, String> {
    let mut t = built_in(code);
    t.extend(added(lang_dir, code));
    t
}

/// The languages RustNVR has texts in: built in, or a file added.
fn codes(lang_dir: Option<&Path>) -> Vec<String> {
    let mut codes: Vec<String> = LOCALES.iter().map(|(c, _)| (*c).to_owned()).collect();
    if let Some(entries) = lang_dir.and_then(|d| std::fs::read_dir(d).ok()) {
        for e in entries.flatten() {
            let name = e.file_name();
            let code = name
                .to_str()
                .and_then(|n| n.strip_suffix(".json"))
                .filter(|c| rustnvr_core::config::valid_language_code(c))
                .filter(|c| !codes.iter().any(|k| k.as_str() == *c));
            if let Some(code) = code {
                codes.push(code.to_owned());
            }
        }
    }
    codes
}

/// Whether RustNVR has a translation file for `code` (built in or added).
/// Reads the disk: off the async runtime.
pub fn known(code: &str, lang_dir: Option<&Path>) -> bool {
    codes(lang_dir).iter().any(|c| c == code)
}

/// The Home Assistant names in `language` (`None`: [`DEFAULT_LANGUAGE`]),
/// English where it has none; the options of the recording mode in every
/// language are accepted in commands. Reads the disk: off the async
/// runtime.
pub fn home_assistant_names(language: Option<&str>, lang_dir: Option<&Path>) -> Names {
    let code = language.unwrap_or(DEFAULT_LANGUAGE);
    let mut names = texts(lang_dir, "en");
    if code != "en" {
        names.extend(texts(lang_dir, code));
    }
    let mut accepted = Vec::new();
    for other in codes(lang_dir) {
        let t = texts(lang_dir, &other);
        for (key, mode) in RECORD_MODE_KEYS {
            if let Some(name) = t.get(key) {
                accepted.push((name.clone(), mode));
            }
        }
    }
    Names::new(names, accepted)
}

/// The names of the sounds of RustNVR in every language it has (built in
/// or added), for the sound library to refuse them. Reads the disk: off the
/// async runtime.
pub fn builtin_sound_names(lang_dir: Option<&Path>) -> Vec<String> {
    let mut names = Vec::new();
    for code in codes(lang_dir) {
        let t = texts(lang_dir, &code);
        for (_, key) in BUILTIN_SOUNDS {
            if let Some(name) = t.get(key).filter(|n| !names.contains(*n)) {
                names.push(name.clone());
            }
        }
    }
    names
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn french_names_stay_those_home_assistant_had() {
        let n = home_assistant_names(None, None);
        assert_eq!(n.get("homeAssistant.motion"), "Mouvement");
        assert_eq!(n.get("homeAssistant.camerasOnline"), "Caméras en ligne");
    }

    #[test]
    fn english_and_a_file_added() {
        let n = home_assistant_names(Some("en"), None);
        assert_eq!(n.get("homeAssistant.motion"), "Motion");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("de.json"),
            r#"{"language.name": "Deutsch", "homeAssistant.motion": "Bewegung", "homeAssistant.recordOff": "Aus"}"#,
        )
        .unwrap();
        assert!(known("de", Some(dir.path())));
        assert!(!known("de", None));
        let n = home_assistant_names(Some("de"), Some(dir.path()));
        assert_eq!(n.get("homeAssistant.motion"), "Bewegung");
        // Not translated: English.
        assert_eq!(n.get("homeAssistant.night"), "Night vision");
        // French stays French, a German file next to it.
        let fr = home_assistant_names(None, Some(dir.path()));
        assert_eq!(fr.get("homeAssistant.recordOff"), "Arrêté");
    }

    #[test]
    fn names_of_the_sounds_of_rustnvr_in_every_language() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("de.json"),
            r#"{"homeAssistant.soundChime": "Glocke"}"#,
        )
        .unwrap();
        let names = builtin_sound_names(Some(dir.path()));
        for name in ["Chime", "Carillon", "Bip", "Alarme", "Glocke"] {
            assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
        }
    }
}
