//! Text to speech through the camera loudspeakers: Piper (rhasspy/piper
//! 2023.11.14-2, MIT; espeak-ng inside, GPL-3), run as a separate process,
//! and one voice per language. Nothing is shipped: the engine and the voice
//! of the language of RustNVR are downloaded on demand into
//! `<data folder>/speech`, from pinned addresses, checked by their size and
//! SHA-256 ([`rustnvr_ai::models::download`]).

use rustnvr_ai::models::{self, ModelInfo};
use rustnvr_api::SpeechStatus;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::AsyncWriteExt as _;
use tokio::process::Command;

/// Release of Piper downloaded (the last one of the standalone program).
const ENGINE_VERSION: &str = "2023.11.14-2";
/// File written next to the engine once unpacked: its release.
const VERSION_FILE: &str = ".rustnvr-version";
/// Longest synthesis (the voice is loaded each time, about a second).
const SYNTHESIS_TIMEOUT: Duration = Duration::from_secs(60);
/// Licence of the engine, shown with that of the voice.
const ENGINE_LICENSE: &str = "Piper : MIT, espeak-ng : GPL-3";

/// The engine for this processor (none: text to speech unavailable).
#[cfg(target_arch = "x86_64")]
const ENGINE: Option<ModelInfo> = Some(ModelInfo {
    id: "piper",
    name: "Piper",
    file: "piper_linux_x86_64.tar.gz",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_linux_x86_64.tar.gz",
    sha256: "a50cb45f355b7af1f6d758c1b360717877ba0a398cc8cbe6d2a7a3a26e225992",
    bytes: 26_460_462,
    license: "MIT",
    hint: "",
});
/// The engine for this processor (none: text to speech unavailable).
#[cfg(target_arch = "aarch64")]
const ENGINE: Option<ModelInfo> = Some(ModelInfo {
    id: "piper",
    name: "Piper",
    file: "piper_linux_aarch64.tar.gz",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_linux_aarch64.tar.gz",
    sha256: "fea0fd2d87c54dbc7078d0f878289f404bd4d6eea6e7444a77835d1537ab88eb",
    bytes: 26_004_717,
    license: "MIT",
    hint: "",
});
/// The engine for this processor (none: text to speech unavailable).
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const ENGINE: Option<ModelInfo> = None;

/// A voice: its model and the settings Piper reads next to it
/// (`<model>.json`).
struct Voice {
    /// Language of RustNVR it is used for.
    language: &'static str,
    /// Name shown.
    name: &'static str,
    /// Licence of the voice (some others on the same site forbid uses:
    /// only free ones are offered).
    license: &'static str,
    /// Sample rate of what it says (`audio.sample_rate` of its settings).
    rate: u32,
    model: ModelInfo,
    config: ModelInfo,
}

/// Commit of `rhasspy/piper-voices` the voices are taken from: its tag
/// `v1.0.0`, made for this Piper. Later commits retrain some voices for the
/// new Piper (1.5), whose settings this one refuses (« Phonemes must be one
/// codepoint »: the French voice, 16/12/2026).
macro_rules! voice_url {
    ($path:literal) => {
        concat!(
            "https://huggingface.co/rhasspy/piper-voices/resolve/375a0fe641dea077c2a47b4e9a056d6da521eed3/",
            $path
        )
    };
}

/// Voices offered, one per language; English for the others.
static VOICES: [Voice; 3] = [
    Voice {
        language: "en",
        name: "LJSpeech (English)",
        license: "domaine public",
        rate: 22_050,
        model: ModelInfo {
            id: "en_US-ljspeech-medium",
            name: "LJSpeech",
            file: "en_US-ljspeech-medium.onnx",
            url: voice_url!("en/en_US/ljspeech/medium/en_US-ljspeech-medium.onnx"),
            sha256: "6f52a751e2349abe7a76735eb09dc1875298c77ea2342ffd2fef79ff81b87f22",
            bytes: 63_531_379,
            license: "public domain",
            hint: "",
        },
        config: ModelInfo {
            id: "en_US-ljspeech-medium.json",
            name: "LJSpeech",
            file: "en_US-ljspeech-medium.onnx.json",
            url: voice_url!("en/en_US/ljspeech/medium/en_US-ljspeech-medium.onnx.json"),
            sha256: "141d612cc0a95ed7efc1ca936b845c2364967f2e9217c5dbfcf69fc4d6c65860",
            bytes: 4_972,
            license: "public domain",
            hint: "",
        },
    },
    Voice {
        language: "fr",
        name: "SIWIS (français)",
        license: "CC BY 4.0, SIWIS (Idiap)",
        rate: 22_050,
        model: ModelInfo {
            id: "fr_FR-siwis-medium",
            name: "SIWIS",
            file: "fr_FR-siwis-medium.onnx",
            url: voice_url!("fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx"),
            sha256: "641d1ab097da2b81128c076810edb052b385decc8be3381814802a64a73baf99",
            bytes: 63_201_294,
            license: "CC BY 4.0",
            hint: "",
        },
        config: ModelInfo {
            id: "fr_FR-siwis-medium.json",
            name: "SIWIS",
            file: "fr_FR-siwis-medium.onnx.json",
            url: voice_url!("fr/fr_FR/siwis/medium/fr_FR-siwis-medium.onnx.json"),
            sha256: "39479916c2db192b5ac9764daddd0c744d83e023ad890c6976c0633ae4df8959",
            bytes: 4_875,
            license: "CC BY 4.0",
            hint: "",
        },
    },
    Voice {
        language: "da",
        name: "Talesyntese (dansk)",
        license: "CC0",
        rate: 22_050,
        model: ModelInfo {
            id: "da_DK-talesyntese-medium",
            name: "Talesyntese",
            file: "da_DK-talesyntese-medium.onnx",
            url: voice_url!("da/da_DK/talesyntese/medium/da_DK-talesyntese-medium.onnx"),
            sha256: "b9271efd25f7b8494bbd28d48dd675c8c119daa284f3ee488008935f515f1241",
            bytes: 63_201_294,
            license: "CC0",
            hint: "",
        },
        config: ModelInfo {
            id: "da_DK-talesyntese-medium.json",
            name: "Talesyntese",
            file: "da_DK-talesyntese-medium.onnx.json",
            url: voice_url!("da/da_DK/talesyntese/medium/da_DK-talesyntese-medium.onnx.json"),
            sha256: "89fe13bd251406cc0088570d103ea7ac35823211d8466faf913268ab8506f41b",
            bytes: 4_878,
            license: "CC0",
            hint: "",
        },
    },
];

/// The voice for `language` (`fr`, `fr-CA`, `en`…): English when there is
/// none for it.
fn voice_for(language: &str) -> &'static Voice {
    let base = language
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    VOICES
        .iter()
        .find(|v| v.language == base)
        .unwrap_or(&VOICES[0])
}

/// The text to speech of RustNVR.
pub(super) struct Speech {
    /// `<data folder>/speech`.
    dir: PathBuf,
    /// An installation is running.
    installing: AtomicBool,
    /// Why the last installation failed.
    error: Mutex<Option<String>>,
    /// One synthesis at a time (each takes a processor core for a moment).
    one: tokio::sync::Mutex<()>,
}

impl Speech {
    /// The text to speech kept in `data_dir`.
    pub(super) fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("speech"),
            installing: AtomicBool::new(false),
            error: Mutex::new(None),
            one: tokio::sync::Mutex::new(()),
        }
    }

    fn engine_dir(&self) -> PathBuf {
        self.dir.join("piper")
    }

    fn voices_dir(&self) -> PathBuf {
        self.dir.join("voices")
    }

    /// Bytes still to download for the voice of `language`, off the async
    /// runtime.
    async fn missing(&self, language: &str) -> u64 {
        let voice = voice_for(language);
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || missing_bytes(&dir, voice))
            .await
            .unwrap_or(u64::MAX)
    }

    /// Whether text can be said in `language` now.
    pub(super) async fn ready(&self, language: &str) -> bool {
        ENGINE.is_some() && self.missing(language).await == 0
    }

    /// State of the text to speech for `language`.
    pub(super) async fn status(&self, language: &str) -> SpeechStatus {
        let voice = voice_for(language);
        let missing = if ENGINE.is_some() {
            self.missing(language).await
        } else {
            0
        };
        SpeechStatus {
            supported: ENGINE.is_some(),
            installed: ENGINE.is_some() && missing == 0,
            installing: self.installing.load(Ordering::Relaxed),
            voice: voice.name.to_owned(),
            voice_language: voice.language.to_owned(),
            license: format!("{ENGINE_LICENSE} ; voix : {}", voice.license),
            download_bytes: missing,
            error: self.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// Marks an installation as started; `false` if one already runs.
    pub(super) fn begin_install(&self) -> bool {
        !self.installing.swap(true, Ordering::AcqRel)
    }

    /// Downloads what is missing for `language` (after
    /// [`Self::begin_install`]): the engine, unpacked, then the voice.
    pub(super) async fn install(&self, language: &str) -> Result<(), String> {
        let result = self.install_inner(language).await;
        *self.error.lock().unwrap_or_else(|e| e.into_inner()) = result.clone().err();
        self.installing.store(false, Ordering::Release);
        result
    }

    async fn install_inner(&self, language: &str) -> Result<(), String> {
        let engine = ENGINE.ok_or("synthèse vocale indisponible sur ce processeur")?;
        let voice = voice_for(language);
        let engine_dir = self.engine_dir();
        let version = engine_dir.join(VERSION_FILE);
        let engine_ok = tokio::fs::read_to_string(&version)
            .await
            .is_ok_and(|v| v.trim() == ENGINE_VERSION);
        if !engine_ok {
            let archive = models::download(&engine, &self.dir).await?;
            let dir = self.dir.clone();
            let unpacked = archive.clone();
            tokio::task::spawn_blocking(move || unpack(&unpacked, &dir))
                .await
                .map_err(|e| e.to_string())??;
            let _ = tokio::fs::remove_file(&archive).await;
        }
        let voices = self.voices_dir();
        models::download(&voice.config, &voices).await?;
        models::download(&voice.model, &voices).await?;
        Ok(())
    }

    /// Says `text` (one line) in `language`: the sample rate and the sound
    /// (mono, 16 bits).
    pub(super) async fn synthesize(
        &self,
        language: &str,
        text: &str,
    ) -> Result<(u32, Vec<i16>), String> {
        let voice = voice_for(language);
        if !self.ready(language).await {
            return Err("synthèse vocale pas installée (Paramètres → Sons)".to_owned());
        }
        let _one = self.one.lock().await;
        let engine = self.engine_dir();
        let mut child = Command::new(engine.join("piper"))
            .arg("--model")
            .arg(self.voices_dir().join(voice.model.file))
            .arg("--output_raw")
            .arg("--quiet")
            // Its libraries (ONNX Runtime, espeak-ng) are next to it.
            .env("LD_LIBRARY_PATH", &engine)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("impossible de lancer Piper : {e}"))?;
        let mut line = text.replace(['\r', '\n'], " ");
        line.push('\n');
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(line.as_bytes())
                .await
                .map_err(|e| format!("Piper : {e}"))?;
        }
        let output = tokio::time::timeout(SYNTHESIS_TIMEOUT, child.wait_with_output())
            .await
            .map_err(|_| "Piper : trop long, abandonné".to_owned())?
            .map_err(|e| format!("Piper : {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let last = stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            return Err(format!(
                "Piper a échoué ({}) : {}",
                output.status,
                last.chars().take(200).collect::<String>()
            ));
        }
        let samples: Vec<i16> = output
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        if samples.is_empty() {
            return Err("Piper n'a rien dit".to_owned());
        }
        Ok((voice.rate, samples))
    }
}

/// What installing downloads for `voice` into `dir` now, in bytes (0:
/// ready). Blocking (reads the folder).
fn missing_bytes(dir: &Path, voice: &Voice) -> u64 {
    let Some(engine) = ENGINE else {
        return 0;
    };
    let engine_dir = dir.join("piper");
    let engine_ok = engine_dir.join("piper").is_file()
        && std::fs::read_to_string(engine_dir.join(VERSION_FILE))
            .is_ok_and(|v| v.trim() == ENGINE_VERSION);
    let voices = dir.join("voices");
    let present =
        |m: &ModelInfo| std::fs::metadata(voices.join(m.file)).is_ok_and(|f| f.len() == m.bytes);
    [
        (!engine_ok).then_some(engine.bytes),
        (!present(&voice.model)).then_some(voice.model.bytes),
        (!present(&voice.config)).then_some(voice.config.bytes),
    ]
    .into_iter()
    .flatten()
    .sum()
}

/// Unpacks the engine archive (its `piper/` folder) into `dir/piper`,
/// replacing the one there, and marks its release. Blocking.
fn unpack(archive: &Path, dir: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("décompression de Piper impossible : {e}");
    let tmp = dir.join("piper.unpack");
    let _ = std::fs::remove_dir_all(&tmp);
    let file = std::fs::File::open(archive).map_err(fail)?;
    // `unpack` refuses names leaving the folder; the archive is the one
    // pinned by its SHA-256 anyway.
    tar::Archive::new(flate2::read::GzDecoder::new(file))
        .unpack(&tmp)
        .map_err(fail)?;
    let target = dir.join("piper");
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(tmp.join("piper"), &target).map_err(fail)?;
    std::fs::write(target.join(VERSION_FILE), ENGINE_VERSION).map_err(fail)?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_language_has_its_voice_and_the_others_english() {
        assert_eq!(voice_for("fr").language, "fr");
        assert_eq!(voice_for("fr-CA").language, "fr");
        assert_eq!(voice_for("da").language, "da");
        assert_eq!(voice_for("en").language, "en");
        assert_eq!(voice_for("de").language, "en");
        assert_eq!(voice_for("").language, "en");
        for v in &VOICES {
            assert!(v.model.url.ends_with(v.model.file));
            assert!(v.config.url.ends_with(v.config.file));
            assert_eq!(v.config.file, format!("{}.json", v.model.file));
            assert_eq!(v.model.sha256.len(), 64);
        }
    }

    #[test]
    fn nothing_installed_means_everything_to_download() {
        let dir = std::env::temp_dir().join(format!("rustnvr-speech-{}", std::process::id()));
        let voice = voice_for("fr");
        let expected = ENGINE.map_or(0, |e| e.bytes + voice.model.bytes + voice.config.bytes);
        assert_eq!(missing_bytes(&dir.join("speech"), voice), expected);
    }
}
