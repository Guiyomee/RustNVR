//! Object recognition settings entered in the web interface
//! ([`MANAGED_AI_FILE`], next to the configuration file; it replaces `[ai]`
//! of the configuration). Written atomically, readable by its owner only.

use rustnvr_core::config::{AiConfig, MANAGED_AI_FILE};
use serde::Serialize;
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::Path;

const HEADER: &str = "# Réglages de reconnaissance d'objets saisis dans l'interface web de RustNVR\n\
# (fichier géré automatiquement). Ils remplacent la section [ai] de config.toml.\n\n";

#[derive(Serialize)]
struct StoredFile<'a> {
    ai: &'a AiConfig,
}

/// Writes `settings` to `path`.
pub fn save(path: &Path, settings: &AiConfig) -> io::Result<()> {
    let mut file = toml::Value::try_from(StoredFile { ai: settings }).map_err(io::Error::other)?;
    // The API key of the vision model is never serialized with the
    // settings (the API shows them): written here only.
    if let Some(key) = settings
        .vision
        .as_ref()
        .and_then(|v| v.api_key.as_ref())
        .filter(|k| !k.is_empty())
        && let Some(vision) = file
            .get_mut("ai")
            .and_then(|a| a.get_mut("vision"))
            .and_then(toml::Value::as_table_mut)
    {
        vision.insert(
            "api_key".to_owned(),
            toml::Value::String(key.expose().to_owned()),
        );
    }
    let body = toml::to_string(&file).map_err(io::Error::other)?;
    let body = rustnvr_core::sealed::seal_current(body).map_err(io::Error::other)?;
    let tmp = path.with_file_name(format!("{MANAGED_AI_FILE}.tmp"));
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    f.write_all(HEADER.as_bytes())?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::config::{AiProviderConfig, Config};

    #[test]
    fn saved_settings_load_back() {
        let dir = tempfile::tempdir().expect("tmp");
        let model = dir.path().join("yolox_nano.onnx");
        std::fs::write(&model, b"onnx").expect("model");
        let config_path = dir.path().join("config.toml");
        std::fs::write(&config_path, "").expect("config");
        let settings = AiConfig {
            provider: Some(AiProviderConfig::Onnx {
                model: model.clone(),
                device: rustnvr_core::config::OnnxDevice::Cpu,
            }),
            min_score: 0.45,
            labels: vec!["person".into(), "car".into()],
            night: Some(rustnvr_core::config::AiNight {
                min_score: 0.8,
                when: rustnvr_core::config::AiNightWhen::NightVision,
                from: "21:30".into(),
                to: "06:15".into(),
            }),
            ..AiConfig::default()
        };
        save(&dir.path().join(MANAGED_AI_FILE), &settings).expect("save");
        let loaded = Config::load_with_env(&config_path, |_| None).expect("load");
        assert_eq!(loaded.ai, settings);
        // Without a provider: recognition off, the rest kept.
        let off = AiConfig {
            provider: None,
            ..settings
        };
        save(&dir.path().join(MANAGED_AI_FILE), &off).expect("save");
        let loaded = Config::load_with_env(&config_path, |_| None).expect("load");
        assert_eq!(loaded.ai, off);
    }

    #[test]
    fn the_vision_key_is_stored_but_not_serialized() {
        use rustnvr_core::config::{VisionConfig, VisionProvider};
        let dir = tempfile::tempdir().expect("tmp");
        let config_path = dir.path().join("config.toml");
        std::fs::write(&config_path, "").expect("config");
        let settings = AiConfig {
            vision: Some(VisionConfig {
                provider: VisionProvider::Anthropic,
                url: None,
                model: "claude-opus-5-5".into(),
                api_key: Some(rustnvr_core::Secret::new("sk-test-123")),
                api_key_env: None,
                timeout_seconds: 30,
                prompt: Some("Say the colour of the clothes.".into()),
                max_per_hour: 20,
                keep_alive_minutes: 30,
            }),
            ..AiConfig::default()
        };
        // The API view of the settings never holds the key.
        let shown = serde_json::to_string(&settings).expect("json");
        assert!(!shown.contains("sk-test-123"), "{shown}");
        let file = dir.path().join(MANAGED_AI_FILE);
        save(&file, &settings).expect("save");
        let written = std::fs::read_to_string(&file).expect("read");
        assert!(written.contains("api_key"), "{written}");
        let loaded = Config::load_with_env(&config_path, |_| None).expect("load");
        assert_eq!(loaded.ai, settings);
    }
}
