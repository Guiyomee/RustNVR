//! Names shown in Home Assistant (entities, device model, options of the
//! recording mode selector), in the language of RustNVR (`web.language`).
//!
//! The texts come from the translation files of the interface, keys
//! `homeAssistant.*`: the application reads them and gives them here.

use rustnvr_core::config::RecordMode;
use std::collections::HashMap;

/// Keys of the options of the recording mode selector, with their mode.
pub const RECORD_MODE_KEYS: [(&str, Option<RecordMode>); 3] = [
    (
        "homeAssistant.recordContinuous",
        Some(RecordMode::Continuous),
    ),
    ("homeAssistant.recordMotion", Some(RecordMode::Motion)),
    ("homeAssistant.recordOff", None),
];

/// Names in the language of RustNVR, by key (`homeAssistant.motion`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    texts: HashMap<String, String>,
    /// Options of the recording mode selector in every language: a command
    /// written in another one (an automation made before a change of
    /// language) still works.
    accepted: Vec<(String, Option<RecordMode>)>,
}

impl Names {
    /// `texts`: key → text, already completed (English where the language
    /// has none); `accepted`: names of the recording modes in every
    /// language, accepted by `record_mode/set`.
    pub fn new(
        texts: HashMap<String, String>,
        accepted: Vec<(String, Option<RecordMode>)>,
    ) -> Self {
        Self { texts, accepted }
    }

    /// The text of `key`; the key itself when there is none.
    pub fn get(&self, key: &str) -> String {
        self.texts
            .get(key)
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }

    /// Name of a recognized object (`car` → « Voiture »): the text of the
    /// interface (`objects.car`, `objects.trafficLight`, `common.person`);
    /// the label itself when there is none.
    pub(crate) fn object(&self, label: &str) -> String {
        let key = if label == "person" {
            "common.person".to_owned()
        } else {
            let mut words = label.split(' ');
            let mut key = format!("objects.{}", words.next().unwrap_or_default());
            for word in words {
                let mut chars = word.chars();
                if let Some(first) = chars.next() {
                    key.extend(first.to_uppercase());
                    key.push_str(chars.as_str());
                }
            }
            key
        };
        self.texts
            .get(&key)
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| label.to_owned())
    }

    /// Name of the count of `label` objects, anywhere or in `zone`.
    pub(crate) fn count(&self, label: &str, zone: Option<&str>) -> String {
        let object = self.object(label);
        match zone {
            Some(zone) => self
                .get("homeAssistant.zoneObjectCount")
                .replace("{object}", &object)
                .replace("{zone}", zone),
            None => self
                .get("homeAssistant.objectCount")
                .replace("{object}", &object),
        }
    }

    /// The text of `key` with `{line}` replaced by the name of a line.
    pub(crate) fn with_line(&self, key: &str, line: &str) -> String {
        self.get(key).replace("{line}", line)
    }

    /// Published name of a recording mode (`None`: recording off).
    pub(crate) fn record_mode(&self, mode: Option<RecordMode>) -> String {
        RECORD_MODE_KEYS
            .iter()
            .find(|(_, m)| *m == mode)
            .map_or_else(
                || self.get("homeAssistant.recordOff"),
                |(key, _)| self.get(key),
            )
    }

    /// Options of the recording mode selector.
    pub(crate) fn record_options(&self) -> Vec<String> {
        RECORD_MODE_KEYS
            .iter()
            .map(|(key, _)| self.get(key))
            .collect()
    }

    /// The mode named by `text`: an option in the language of RustNVR, or in
    /// any other.
    pub(crate) fn parse_record_mode(&self, text: &str) -> Option<Option<RecordMode>> {
        RECORD_MODE_KEYS
            .iter()
            .find(|(key, _)| self.get(key) == text)
            .map(|(_, mode)| *mode)
            .or_else(|| {
                self.accepted
                    .iter()
                    .find(|(name, _)| name == text)
                    .map(|(_, mode)| *mode)
            })
    }

    /// The French names of the translation file of the interface, the
    /// English ones accepted too (tests).
    #[cfg(test)]
    pub(crate) fn french() -> Self {
        let read = |text: &str| -> HashMap<String, String> {
            let all: HashMap<String, String> = serde_json::from_str(text).unwrap_or_default();
            all.into_iter()
                .filter(|(k, _)| crate::server_text(k))
                .collect()
        };
        let fr = read(include_str!("../../../web/src/locales/fr.json"));
        let en = read(include_str!("../../../web/src/locales/en.json"));
        let accepted = RECORD_MODE_KEYS
            .iter()
            .filter_map(|(key, mode)| en.get(*key).map(|n| (n.clone(), *mode)))
            .collect();
        Self::new(fr, accepted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_text_gives_the_key() {
        let n = Names::default();
        assert_eq!(n.get("homeAssistant.motion"), "homeAssistant.motion");
    }

    #[test]
    fn record_modes_in_every_language() {
        let n = Names::french();
        assert_eq!(n.record_mode(Some(RecordMode::Motion)), "Sur mouvement");
        assert_eq!(n.record_options(), ["Continu", "Sur mouvement", "Arrêté"]);
        assert_eq!(n.parse_record_mode("Arrêté"), Some(None));
        // English, from before a change of language.
        assert_eq!(
            n.parse_record_mode("On motion"),
            Some(Some(RecordMode::Motion))
        );
        assert_eq!(n.parse_record_mode("jamais"), None);
    }

    #[test]
    fn objects_are_named_in_the_language_of_rustnvr() {
        let n = Names::french();
        assert_eq!(n.object("person"), "Personne");
        assert_eq!(n.object("traffic light"), "Feu tricolore");
        // A label of another provider: as it is.
        assert_eq!(n.object("forklift"), "forklift");
        assert_eq!(n.count("dog", None), "Chien (nombre)");
        assert_eq!(n.count("dog", Some("Cour")), "Chien · Cour (nombre)");
    }
}
