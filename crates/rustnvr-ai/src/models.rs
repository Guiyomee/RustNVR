//! Models of the built-in recognition that RustNVR can download itself
//! (Paramètres → Intelligence artificielle), checked by their SHA-256.

use sha2::{Digest as _, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt as _;

/// A downloadable model.
#[derive(Clone, Copy, Debug)]
pub struct ModelInfo {
    /// Identifier in the API (`yolox_nano`).
    pub id: &'static str,
    /// Name shown.
    pub name: &'static str,
    /// File name in the models directory.
    pub file: &'static str,
    /// Where it is downloaded from (official publication).
    pub url: &'static str,
    /// SHA-256 of the file, lowercase hexadecimal.
    pub sha256: &'static str,
    /// Size of the file.
    pub bytes: u64,
    /// Licence of the model.
    pub license: &'static str,
    /// What to expect, shown in the interface (measured on 32 real pictures,
    /// one core of a desktop processor).
    pub hint: &'static str,
}

/// Models offered, the lightest first.
pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "yolox_nano",
        name: "YOLOX-nano",
        file: "yolox_nano.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_nano.onnx",
        sha256: "c789161ed43c8269fcd4e67c67eeeb4e80c622da2eb296a20bc6007bd18a0b7d",
        bytes: 3_659_407,
        license: "Apache-2.0",
        hint: "Le plus léger : ≈ 40 ms par image, ≈ 35 Mo de mémoire. Peu de fausses alertes, mais rate les sujets petits ou peu éclairés.",
    },
    ModelInfo {
        id: "yolox_tiny",
        name: "YOLOX-tiny",
        file: "yolox_tiny.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx",
        sha256: "427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7",
        bytes: 20_219_662,
        license: "Apache-2.0",
        hint: "≈ 100 ms par image, ≈ 70 Mo. Trouve plus de choses que nano, mais aussi plus de fausses personnes (un chien, un jardin vide).",
    },
    ModelInfo {
        id: "yolox_s",
        name: "YOLOX-s",
        file: "yolox_s.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_s.onnx",
        sha256: "c5c2d13e59ae883e6af3b45daea64af4833a4951c92d116ec270d9ddbe998063",
        bytes: 35_858_002,
        license: "Apache-2.0",
        hint: "Le meilleur compromis : personne de nuit trouvée, chien reconnu, aucune fausse personne. ≈ 400 ms par image, ≈ 110 Mo.",
    },
    // The bigger ones: measured on 5 pictures, an i5-11600K (an older
    // processor such as an i5-6500 takes about 1.5 times longer).
    ModelInfo {
        id: "yolox_m",
        name: "YOLOX-m",
        file: "yolox_m.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_m.onnx",
        sha256: "21ff6cfdeb53b013bac2249599e55f00bff3cfdfdab37ed7a4620818c1d15b3f",
        bytes: 101_259_744,
        license: "Apache-2.0",
        hint: "Plus juste que s (mAP 47,2 contre 40,5), plus sûr de lui sur les mêmes objets, mais 2,3 fois plus lent : ≈ 0,8 s par image (≈ 1,2 s sur un i5-6500), ≈ 240 Mo.",
    },
    ModelInfo {
        id: "yolox_l",
        name: "YOLOX-l",
        file: "yolox_l.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_l.onnx",
        sha256: "7860ae79de6c89a3c1eb72ae9a2756c0ccfbe04b7791bb5880afabd97855a411",
        bytes: 216_746_733,
        license: "Apache-2.0",
        hint: "À peine plus juste que m (mAP 50,1) pour deux fois plus de calcul : ≈ 1,6 s par image (≈ 2,3 s sur un i5-6500), ≈ 440 Mo. Plutôt pour une machine puissante.",
    },
    ModelInfo {
        id: "yolox_darknet",
        name: "YOLOX-Darknet53",
        file: "yolox_darknet.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_darknet.onnx",
        sha256: "10ccc527877c6ee5596929c4b3eee5ad6a78038647260bc9abdfce9a0df55d05",
        bytes: 254_814_364,
        license: "Apache-2.0",
        hint: "Plus lent que l et moins juste (mAP 48,0) : ≈ 2 s par image, ≈ 560 Mo. Gardé pour comparer ; l ou m font mieux.",
    },
    ModelInfo {
        id: "yolox_x",
        name: "YOLOX-x",
        file: "yolox_x.onnx",
        url: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_x.onnx",
        sha256: "c892d7aaf1c4746d8a4d675bec669a4db4f434b4ee1efb654bc9b353379c7c55",
        bytes: 396_142_663,
        license: "Apache-2.0",
        hint: "Le plus juste (mAP 51,5) mais très lent sans carte graphique : ≈ 3,2 s par image (≈ 4,6 s sur un i5-6500), ≈ 800 Mo. Les analyses risquent de prendre du retard quand plusieurs caméras bougent.",
    },
];

/// A download taking longer is abandoned (YOLOX-x weighs 400 MB: 30 min
/// is about 2 Mbit/s).
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The two models of face recognition (`crate::faces`): the first finds the
/// faces (YuNet), the second turns a face into a fingerprint (SFace). Both are
/// needed. From the OpenCV Zoo (mirrored on Hugging Face, URL pinned to a
/// commit), all on the processor. The training set of SFace includes
/// MS-Celeb-1M; RustNVR only downloads the weights, it does not redistribute
/// any dataset (see docs/AI.md and CONCEPTION_VISAGES.md). Off by default.
pub const FACE_MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "face_detector",
        name: "Visages : détecteur YuNet",
        file: "yunet.onnx",
        url: "https://huggingface.co/opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310/face_detection_yunet_2023mar.onnx",
        sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
        bytes: 232_589,
        license: "BSD-3-Clause (YuNet / libfacedetection)",
        hint: "Trouve les visages dans l'image. Très léger (≈ 227 Ko), ≈ 22 ms par image sur un cœur de processeur. Entraîné sur WIDER Face.",
    },
    ModelInfo {
        id: "face_recognizer",
        name: "Visages : empreinte SFace",
        file: "sface.onnx",
        url: "https://huggingface.co/opencv/face_recognition_sface/resolve/3d7082438a6e4551e840c9b2bb60b71e8da4b524/face_recognition_sface_2021dec.onnx",
        sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
        bytes: 38_696_353,
        license: "Apache-2.0 (OpenCV Zoo)",
        hint: "Transforme un visage en empreinte à comparer. ≈ 6 ms par visage. Son jeu d'entraînement contient MS-Celeb-1M (voir docs/AI.md) ; seuls les poids sont téléchargés, aucune image de ce jeu n'est distribuée.",
    },
];

/// The two models of plate reading (`crate::plates`): the first finds the
/// plate on a vehicle, the second reads it. Both are needed.
pub const PLATE_MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "plate_detector",
        name: "Plaques : détecteur YOLOv9-t 384",
        file: "yolo-v9-t-384-license-plates-end2end.onnx",
        url: "https://github.com/ankandrew/open-image-models/releases/download/assets/yolo-v9-t-384-license-plates-end2end.onnx",
        sha256: "888397b96d761c89db40bc9c305838e8652660f5e282c2cadebbe8d2951a77a8",
        bytes: 7_771_218,
        license: "MIT (open-image-models)",
        hint: "Trouve la plaque sur le véhicule reconnu. Entraîné par l'auteur sur ≈ 11 000 photos de plaques collectées sur le web.",
    },
    ModelInfo {
        id: "plate_reader",
        name: "Plaques : lecteur CCT-S v2",
        file: "cct_s_v2_global.onnx",
        url: "https://github.com/ankandrew/fast-plate-ocr/releases/download/arg-plates/cct_s_v2_global.onnx",
        sha256: "384bbbd2cea3ef54761d3df70822ef3a349ee1a112aeafddbe0e3ba06bc6e47b",
        bytes: 5_262_230,
        license: "MIT (fast-plate-ocr)",
        hint: "Lit les lettres et chiffres de la plaque (plaques de plus de 60 pays, dont la France). Sûr de lui sur 75 plaques françaises sur 100 en photo, sans erreur à ce niveau.",
    },
];

/// Models of the recognition on a Google Coral (`edgetpu` provider):
/// compiled for the Edge TPU, from google-coral/test_data, the release that
/// Frigate takes its default model from.
pub const EDGETPU_MODELS: &[ModelInfo] = &[ModelInfo {
    id: "ssdlite_mobiledet_edgetpu",
    name: "SSDLite MobileDet (Coral)",
    file: "ssdlite_mobiledet_coco_qat_postprocess_edgetpu.tflite",
    url: "https://raw.githubusercontent.com/google-coral/test_data/release-frogfish/ssdlite_mobiledet_coco_qat_postprocess_edgetpu.tflite",
    sha256: "4a2be2bbb614e576d56dcb914fa52752bf0f13411512710d355d97faa1b35641",
    bytes: 5_371_304,
    license: "Apache-2.0",
    hint: "Le modèle de Frigate pour le Coral : ≈ 10 ms par image sur l’Edge TPU, le processeur reste libre. 80 types d’objets (COCO), image réduite à 320×320 : moins précis que YOLOX-s sur les petits sujets éloignés.",
}];

/// The model `id`, if offered.
pub fn find(id: &str) -> Option<&'static ModelInfo> {
    MODELS
        .iter()
        .chain(PLATE_MODELS)
        .chain(EDGETPU_MODELS)
        .chain(FACE_MODELS)
        .find(|m| m.id == id)
}

/// SHA-256 of `data`, lowercase hexadecimal.
fn hex_sha256(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `path` is the expected file of `model` (size and SHA-256).
/// Blocking.
pub fn is_downloaded(model: &ModelInfo, path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == model.bytes)
        && std::fs::read(path).is_ok_and(|data| hex_sha256(&Sha256::digest(&data)) == model.sha256)
}

/// Start of the error when the server could not be reached.
const UNREACHABLE: &str = "téléchargement impossible";

/// Downloads `model` into `dir` (created if needed), unless the right file
/// is already there, and returns its path. The file is written next to its
/// final name and only renamed once its size and SHA-256 are checked.
pub async fn download(model: &ModelInfo, dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join(model.file);
    let present = path.clone();
    let info = *model;
    if tokio::task::spawn_blocking(move || is_downloaded(&info, &present))
        .await
        .unwrap_or(false)
    {
        return Ok(path);
    }
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("impossible de créer {} : {e}", dir.display()))?;
    let part = dir.join(format!("{}.part", model.file));
    let attempt = || async {
        tokio::time::timeout(DOWNLOAD_TIMEOUT, fetch(model, &part))
            .await
            .unwrap_or_else(|_| Err("téléchargement trop long, abandonné".to_owned()))
    };
    let mut result = attempt().await;
    // The server could not be reached (a name the local DNS failed to
    // resolve, an IPv6 address without IPv6): one more try a moment later.
    if result.as_ref().is_err_and(|e| e.starts_with(UNREACHABLE)) {
        tokio::time::sleep(Duration::from_secs(3)).await;
        result = attempt().await;
    }
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    tokio::fs::rename(&part, &path)
        .await
        .map_err(|e| format!("impossible d'écrire {} : {e}", path.display()))?;
    Ok(path)
}

/// `e` followed by its causes: reqwest only says « error sending request »,
/// the reason (DNS, TLS, connection refused…) is in the sources.
fn with_causes(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(" : ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

/// Writes `model` to `part`, checking its size and SHA-256.
async fn fetch(model: &ModelInfo, part: &Path) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client
        .get(model.url)
        .send()
        .await
        .map_err(|e| format!("{UNREACHABLE} (accès à Internet ?) : {}", with_causes(&e)))?;
    if !response.status().is_success() {
        return Err(format!(
            "téléchargement refusé par le serveur : {}",
            response.status()
        ));
    }
    let mut file = tokio::fs::File::create(part)
        .await
        .map_err(|e| format!("impossible d'écrire {} : {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("téléchargement interrompu : {}", with_causes(&e)))?
    {
        received += chunk.len() as u64;
        if received > model.bytes {
            return Err("fichier plus gros que prévu : refusé".to_owned());
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("impossible d'écrire {} : {e}", part.display()))?;
    }
    file.flush().await.map_err(|e| e.to_string())?;
    if received != model.bytes {
        return Err(format!(
            "fichier incomplet ({received} octets sur {})",
            model.bytes
        ));
    }
    if hex_sha256(&hasher.finalize()) != model.sha256 {
        return Err("empreinte SHA-256 inattendue : fichier refusé".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_size_and_the_fingerprint() {
        let data = b"not a model";
        let model = ModelInfo {
            id: "t",
            name: "t",
            file: "t.onnx",
            url: "http://127.0.0.1:9/t.onnx",
            sha256: "3a5a8b6dc6a0ff21b4ea4a0a0b7d4a0e2f0dbd4ef0d9e67a3e4bd2c6a5b1f6b1",
            bytes: data.len() as u64,
            license: "-",
            hint: "-",
        };
        let dir = std::env::temp_dir().join(format!("rustnvr-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("t.onnx");
        std::fs::write(&path, data).expect("write");
        // Right size, wrong fingerprint.
        assert!(!is_downloaded(&model, &path));
        let right = ModelInfo {
            sha256: Box::leak(hex_sha256(&Sha256::digest(data)).into_boxed_str()),
            ..model
        };
        assert!(is_downloaded(&right, &path));
        assert!(!is_downloaded(&right, &dir.join("absent.onnx")));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(find("yolox_nano").map(|m| m.file), Some("yolox_nano.onnx"));
        assert!(find("autre").is_none());
        assert!(
            find("ssdlite_mobiledet_edgetpu").is_some_and(|m| m.file.ends_with("_edgetpu.tflite"))
        );
    }
}
