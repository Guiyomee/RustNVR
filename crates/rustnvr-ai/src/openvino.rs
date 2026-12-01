//! The OpenVINO build of ONNX Runtime, so that the built-in recognition runs
//! on the graphics chip of an Intel processor (YOLOX-m on the HD 530 of an
//! i5-6500: 180 ms instead of 446 ms on its cores; docs/MESURES.md).
//!
//! It is not shipped with RustNVR (≈ 160 MB): Paramètres → Intelligence
//! artificielle downloads the official package of Intel and Microsoft from
//! PyPI (a fixed version and SHA-256, like the models), then keeps only the
//! libraries it needs in `<data>/openvino/`. That build of ONNX Runtime is
//! older than the one of the archives (1.24 against 1.32), which `ort`
//! accepts (from 1.17 on); it replaces it for the whole process, so a change
//! takes effect at the next start. The graphics chip also needs Intel's
//! OpenCL driver: the machine's, or the one `crate::intel_driver`
//! downloads.

use crate::models::ModelInfo;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// The package: ONNX Runtime 1.24.1 with OpenVINO 2025.4.1, for Linux x86-64
/// (glibc 2.28 and later), from PyPI.
pub const RUNTIME: ModelInfo = ModelInfo {
    id: "openvino",
    name: "Puce Intel : OpenVINO 2025.4 (ONNX Runtime 1.24)",
    file: "onnxruntime_openvino-1.24.1-cp312-cp312-manylinux_2_28_x86_64.whl",
    url: "https://files.pythonhosted.org/packages/50/cf/17ba72de2df0fcba349937d2788f154397bbc2d1a2d67772a97e26f6bc5f/onnxruntime_openvino-1.24.1-cp312-cp312-manylinux_2_28_x86_64.whl",
    sha256: "d617fac2f59a6ab5ea59a788c3e1592240a129642519aaeaa774761dfe35150e",
    bytes: 84_433_207,
    license: "MIT (ONNX Runtime), Apache-2.0 (OpenVINO)",
    hint: "Fait calculer la reconnaissance par la puce graphique d'un processeur Intel (mini-PC, NUC…) : YOLOX-m en ≈ 180 ms au lieu de ≈ 450 ms sur une puce HD 530. Paquet de 84 Mo, ≈ 150 Mo une fois installé. Pris en compte au prochain démarrage.",
};

/// Folder of the package inside the wheel.
const PREFIX: &str = "onnxruntime/capi/";

/// Files kept, with the name they get; then the other names they are
/// looked for under (symbolic links).
const FILES: &[(&str, &str, &[&str])] = &[
    // Loaded by path: one plain name is enough.
    ("libonnxruntime.so.1.24.1", "libonnxruntime.so", &[]),
    (
        "libonnxruntime_providers_openvino.so",
        "libonnxruntime_providers_openvino.so",
        &[],
    ),
    (
        "libonnxruntime_providers_shared.so",
        "libonnxruntime_providers_shared.so",
        &[],
    ),
    (
        "libopenvino.so.2541",
        "libopenvino.so.2541",
        &["libopenvino.so"],
    ),
    (
        "libopenvino_onnx_frontend.so.2541",
        "libopenvino_onnx_frontend.so.2541",
        &["libopenvino_onnx_frontend.so"],
    ),
    (
        "libopenvino_intel_gpu_plugin.so",
        "libopenvino_intel_gpu_plugin.so",
        &[],
    ),
    (
        "libopenvino_intel_cpu_plugin.so",
        "libopenvino_intel_cpu_plugin.so",
        &[],
    ),
    (
        "libopenvino_intel_npu_plugin.so",
        "libopenvino_intel_npu_plugin.so",
        &[],
    ),
    (
        "libopenvino_auto_plugin.so",
        "libopenvino_auto_plugin.so",
        &[],
    ),
    (
        "libopenvino_hetero_plugin.so",
        "libopenvino_hetero_plugin.so",
        &[],
    ),
    ("libtbb.so.12", "libtbb.so.12", &["libtbb.so"]),
    ("libtbbmalloc.so", "libtbbmalloc.so", &["libtbbmalloc.so.2"]),
];

/// Licence texts kept next to the libraries (path in the wheel, name).
const NOTICES: &[(&str, &str)] = &[
    ("onnxruntime/LICENSE", "LICENSE-onnxruntime"),
    (
        "onnxruntime/ThirdPartyNotices.txt",
        "ThirdPartyNotices-onnxruntime.txt",
    ),
];

/// Where the package is installed: `<data>/openvino`.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("openvino")
}

/// Whether the installed package is the one this RustNVR downloads
/// ([`RUNTIME`]); `false` also when none is installed. An older one still
/// works: an update is offered.
pub fn current(data_dir: &Path) -> bool {
    std::fs::read_to_string(dir(data_dir).join("version")).is_ok_and(|v| v.trim() == RUNTIME.file)
}

/// The ONNX Runtime library of the installed package, when every file is
/// there. Blocking (a few `stat`).
pub fn installed(data_dir: &Path) -> Option<PathBuf> {
    let dir = dir(data_dir);
    FILES
        .iter()
        .all(|(_, name, _)| dir.join(name).is_file())
        .then(|| dir.join("libonnxruntime.so"))
}

/// Downloads the package (checked by its SHA-256) and installs its
/// libraries in `<data>/openvino`; the downloaded file is removed after.
/// Returns the ONNX Runtime library.
pub async fn install(data_dir: &Path) -> Result<PathBuf, String> {
    let download_dir = data_dir.join("openvino.download");
    let wheel = crate::models::download(&RUNTIME, &download_dir).await?;
    let target = dir(data_dir);
    let staging = data_dir.join("openvino.new");
    let result = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_dir_all(&staging);
        extract(&wheel, &staging)?;
        std::fs::write(staging.join("version"), RUNTIME.file)
            .map_err(|e| format!("impossible d'écrire {} : {e}", staging.display()))?;
        // The previous install goes only once the new one is complete.
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target)
            .map_err(|e| format!("impossible d'installer {} : {e}", target.display()))?;
        Ok::<_, String>(target.join("libonnxruntime.so"))
    })
    .await
    .map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_dir_all(&download_dir).await;
    result
}

/// Writes the kept files of `wheel` (a zip archive) into `dir`.
fn extract(wheel: &Path, dir: &Path) -> Result<(), String> {
    let file = std::fs::File::open(wheel)
        .map_err(|e| format!("impossible de lire {} : {e}", wheel.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("paquet illisible : {e}"))?;
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("impossible de créer {} : {e}", dir.display()))?;
    let wanted = FILES
        .iter()
        .map(|(from, name, _)| (format!("{PREFIX}{from}"), *name))
        .chain(
            NOTICES
                .iter()
                .map(|(from, name)| ((*from).to_owned(), *name)),
        );
    for (from, name) in wanted {
        let mut entry = zip
            .by_name(&from)
            .map_err(|e| format!("{from} absent du paquet : {e}"))?;
        let mut data = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
        entry
            .read_to_end(&mut data)
            .map_err(|e| format!("{from} illisible : {e}"))?;
        write_file(&dir.join(name), &data)?;
    }
    for (_, name, aliases) in FILES {
        for alias in *aliases {
            link(name, &dir.join(alias))?;
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(path, data)
        .map_err(|e| format!("impossible d'écrire {} : {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("{} : {e}", path.display()))
}

#[cfg(not(unix))]
pub(crate) fn write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("impossible d'écrire {} : {e}", path.display()))
}

/// `alias` → `target` (a name in the same folder).
#[cfg(unix)]
fn link(target: &str, alias: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, alias)
        .map_err(|e| format!("impossible de créer {} : {e}", alias.display()))
}

#[cfg(not(unix))]
fn link(target: &str, alias: &Path) -> Result<(), String> {
    let source = alias.with_file_name(target);
    std::fs::copy(&source, alias)
        .map(|_| ())
        .map_err(|e| format!("impossible de créer {} : {e}", alias.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    /// A wheel with every expected file, each holding its own name.
    fn fake_wheel(path: &Path, skip: Option<&str>) {
        let file = std::fs::File::create(path).expect("wheel");
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        let names = FILES
            .iter()
            .map(|(from, _, _)| format!("{PREFIX}{from}"))
            .chain(NOTICES.iter().map(|(from, _)| (*from).to_owned()))
            .chain([format!("{PREFIX}onnxruntime_pybind11_state.so")]);
        for name in names {
            if skip.is_some_and(|s| name.ends_with(s)) {
                continue;
            }
            zip.start_file(&name, options).expect("entry");
            zip.write_all(name.as_bytes()).expect("data");
        }
        zip.finish().expect("finish");
    }

    #[test]
    fn keeps_only_the_libraries_and_their_licences() {
        let tmp = std::env::temp_dir().join(format!("rustnvr-openvino-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("tmp");
        let wheel = tmp.join("ov.whl");
        fake_wheel(&wheel, None);
        let data = tmp.join("data");
        assert_eq!(installed(&data), None);
        extract(&wheel, &dir(&data)).expect("extract");
        let lib = installed(&data).expect("installed");
        assert!(!current(&data), "no version written by extract alone");
        std::fs::write(dir(&data).join("version"), RUNTIME.file).expect("version");
        assert!(current(&data));
        assert_eq!(lib, dir(&data).join("libonnxruntime.so"));
        assert_eq!(
            std::fs::read(&lib).expect("lib"),
            format!("{PREFIX}libonnxruntime.so.1.24.1").into_bytes()
        );
        // The Python module is left out; the aliases point to the files.
        assert!(!dir(&data).join("onnxruntime_pybind11_state.so").exists());
        assert!(dir(&data).join("LICENSE-onnxruntime").is_file());
        assert_eq!(
            std::fs::read(dir(&data).join("libopenvino.so")).expect("alias"),
            format!("{PREFIX}libopenvino.so.2541").into_bytes()
        );
        // A package that lacks a library is refused.
        let broken = tmp.join("broken.whl");
        fake_wheel(&broken, Some("libopenvino_intel_gpu_plugin.so"));
        let err = extract(&broken, &tmp.join("other")).expect_err("incomplete");
        assert!(err.contains("libopenvino_intel_gpu_plugin.so"), "{err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
