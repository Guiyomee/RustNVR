//! The CUDA build of ONNX Runtime, so that the built-in recognition runs on
//! an NVIDIA card (from cddu33's GitHub PR #22, made a download as
//! OpenVINO is).
//!
//! Not shipped with RustNVR (≈ 1.5 GB, and NVIDIA's licence lets few of these
//! files be redistributed): Paramètres → Intelligence artificielle downloads
//! Microsoft's GPU package of ONNX Runtime and the NVIDIA libraries it needs
//! (CUDA 13 runtime, cuBLAS, cuFFT, cuRAND, NVRTC, cuDNN 9) from PyPI, the
//! way `pip install` would, each checked against a fixed SHA-256, and keeps
//! only their libraries and licences in `<data>/cuda/`. The driver
//! (`libcuda.so.1`) is never downloaded: it comes with the card's driver,
//! 580 or later, on the machine (or from the NVIDIA container toolkit in
//! Docker). CUDA 13 needs a card of the Turing generation or later (GTX 16xx,
//! RTX 20xx…). Like OpenVINO, the library replaces the processor's one for
//! the whole process: a change takes effect at the next start.

use crate::models::ModelInfo;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Shown with the package in the interface.
pub const NAME: &str = "Carte NVIDIA : CUDA 13 (ONNX Runtime 1.32)";
/// Licences of the package.
pub const LICENSE: &str = "MIT (ONNX Runtime), licences NVIDIA (CUDA, cuDNN : téléchargés depuis les paquets de NVIDIA, non redistribués)";
/// What it does, for the interface.
pub const HINT: &str = "Fait calculer la reconnaissance par une carte NVIDIA (génération Turing ou plus récente : GTX 16xx, RTX 20xx…), avec son pilote 580 ou plus récent installé sur la machine. ONNX Runtime GPU et les bibliothèques CUDA et cuDNN de NVIDIA, téléchargés depuis PyPI : ≈ 1,5 Go à télécharger, ≈ 2,2 Go une fois installés. Pris en compte au prochain démarrage.";

/// ONNX Runtime first, then NVIDIA's libraries. `id` names the licence file.
pub const PACKAGES: [ModelInfo; 7] = [
    ModelInfo {
        id: "cuda",
        name: NAME,
        file: "onnxruntime_gpu-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/ce/8b/c48e90baf9b9389c4c709dae202938e03a01c7ffc792888bafcf60e9a6b6/onnxruntime_gpu-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl",
        sha256: "09637f3e38a1addc308dec5ef825a36eeb786e9615f45ec76aa29909df5cdd36",
        bytes: 251_396_935,
        license: "MIT",
        hint: "",
    },
    ModelInfo {
        id: "cuda-runtime",
        name: "CUDA runtime 13.5",
        file: "nvidia_cuda_runtime-13.5.37-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/0b/7c/14b8f5518f8951e9dca57ea80f44f8ea8bcc8671812e6cc38009f3205e57/nvidia_cuda_runtime-13.5.37-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
        sha256: "df2b79a8852f10d1fef8c848489c49eebb5754051bf870202a862831412b179d",
        bytes: 2_504_024,
        license: "NVIDIA",
        hint: "",
    },
    ModelInfo {
        id: "cublas",
        name: "cuBLAS 13.10",
        file: "nvidia_cublas-13.10.1.6-py3-none-manylinux1_x86_64.manylinux_2_5_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/27/11/db2c1a4321c2145928f87e0f647104d3a908f78d4d582908759ce81a0c17/nvidia_cublas-13.10.1.6-py3-none-manylinux1_x86_64.manylinux_2_5_x86_64.whl",
        sha256: "0f26cf49a81377fd96f519e28fd56c5f638a2581f303d531f60e633fb222e1ea",
        bytes: 444_290_004,
        license: "NVIDIA",
        hint: "",
    },
    ModelInfo {
        id: "nvrtc",
        name: "NVRTC 13.5",
        file: "nvidia_cuda_nvrtc-13.5.37-py3-none-manylinux2010_x86_64.manylinux_2_12_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/a9/54/db4e7f650746265f61c05cf1f8f556dd8c6739b58c823fbc9a7d6fda3247/nvidia_cuda_nvrtc-13.5.37-py3-none-manylinux2010_x86_64.manylinux_2_12_x86_64.whl",
        sha256: "86b4d68058807988b7d9af5b44917a0601e9c337f35ccd657bfb3c759ff8d8bc",
        bytes: 58_185_930,
        license: "NVIDIA",
        hint: "",
    },
    ModelInfo {
        id: "cufft",
        name: "cuFFT 12.5",
        file: "nvidia_cufft-12.5.0.14-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/c6/8f/f909edaadf9a7acf1b92f805a384b6984193bd595b45005f8e320d4170cf/nvidia_cufft-12.5.0.14-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
        sha256: "b8be26837a5abad2b5b74f3e92dd29f622a42934b355be0961a48712cbba23ad",
        bytes: 165_072_555,
        license: "NVIDIA",
        hint: "",
    },
    ModelInfo {
        id: "curand",
        name: "cuRAND 10.4",
        file: "nvidia_curand-10.4.5.25-py3-none-manylinux_2_27_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/12/63/636e5dc9afb2959bfc0042a357d5567358df829b66c96d9fc36d77dc0596/nvidia_curand-10.4.5.25-py3-none-manylinux_2_27_x86_64.whl",
        sha256: "22bb226a857e5888fe6b54ae465fc4371296bcff13a35f79e19691bcf454f529",
        bytes: 77_113_015,
        license: "NVIDIA",
        hint: "",
    },
    ModelInfo {
        id: "cudnn",
        name: "cuDNN 9.28",
        file: "nvidia_cudnn_cu13-9.28.1.4-py3-none-manylinux_2_27_x86_64.whl",
        url: "https://files.pythonhosted.org/packages/ef/6f/94535c450d44a68ef0b43d7a5e54c0e5ecda2ca3db7daec5d54c8d94e0d8/nvidia_cudnn_cu13-9.28.1.4-py3-none-manylinux_2_27_x86_64.whl",
        sha256: "a54f205b1db1f2895d99f398754db1369816f0569dd459731f925635cf7b65ec",
        bytes: 516_817_937,
        license: "NVIDIA",
        hint: "",
    },
];

/// Bytes downloaded for the whole package.
pub const BYTES: u64 = {
    let mut sum = 0;
    let mut i = 0;
    while i < PACKAGES.len() {
        sum += PACKAGES[i].bytes;
        i += 1;
    }
    sum
};

/// Written in `version` once everything is installed: a new list of
/// packages makes an update offered.
const VERSION: &str = "onnxruntime-gpu 1.32.0, cuda 13.5, cudnn 9.28";

/// Libraries kept from the ONNX Runtime package (in `onnxruntime/capi/`),
/// with the name they get.
const RUNTIME_FILES: &[(&str, &str)] = &[
    ("libonnxruntime.so.1.32.0", "libonnxruntime.so"),
    (
        "libonnxruntime_providers_shared.so",
        "libonnxruntime_providers_shared.so",
    ),
    (
        "libonnxruntime_providers_cuda.so",
        "libonnxruntime_providers_cuda.so",
    ),
];

/// Where the package is installed: `<data>/cuda`.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cuda")
}

/// Whether the installed package is the one this RustNVR downloads.
pub fn current(data_dir: &Path) -> bool {
    std::fs::read_to_string(dir(data_dir).join("version")).is_ok_and(|v| v.trim() == VERSION)
}

/// The ONNX Runtime library of the installed package, once complete (its
/// `version` is written last). Blocking (a few `stat`).
pub fn installed(data_dir: &Path) -> Option<PathBuf> {
    let dir = dir(data_dir);
    (dir.join("version").is_file()
        && RUNTIME_FILES
            .iter()
            .all(|(_, name)| dir.join(name).is_file()))
    .then(|| dir.join("libonnxruntime.so"))
}

/// An NVIDIA card as RustNVR sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    /// `/dev/nvidiactl` and a `/dev/nvidiaN` are there (passed to a
    /// container).
    pub usable: bool,
    /// The driver's `libcuda.so.1` is found (from the machine, or mounted by
    /// the NVIDIA container toolkit).
    pub driver: bool,
}

/// The NVIDIA card, when the kernel driver or a device shows one.
pub fn card() -> Option<Card> {
    let dev = Path::new("/dev");
    let usable =
        dev.join("nvidiactl").exists() && (0..16).any(|n| dev.join(format!("nvidia{n}")).exists());
    let seen = usable || Path::new("/proc/driver/nvidia/version").exists();
    seen.then(|| Card {
        usable,
        driver: driver_library(),
    })
}

/// Whether `libcuda.so.1` can be loaded: in the linker cache or a usual
/// folder.
fn driver_library() -> bool {
    const NAME: &str = "libcuda.so.1";
    let cached = std::fs::read("/etc/ld.so.cache")
        .is_ok_and(|c| c.windows(NAME.len()).any(|w| w == NAME.as_bytes()));
    cached
        || [
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib64",
            "/usr/lib",
            "/usr/local/nvidia/lib64",
            "/usr/local/nvidia/lib",
        ]
        .iter()
        .any(|d| Path::new(d).join(NAME).exists())
}

/// Downloads the packages one after the other (each checked by its SHA-256,
/// then removed once its libraries are taken) into `<data>/cuda`. Returns
/// the ONNX Runtime library.
pub async fn install(data_dir: &Path) -> Result<PathBuf, String> {
    let download_dir = data_dir.join("cuda.download");
    let staging = data_dir.join("cuda.new");
    let _ = tokio::fs::remove_dir_all(&staging).await;
    tokio::fs::create_dir_all(&staging)
        .await
        .map_err(|e| format!("impossible de créer {} : {e}", staging.display()))?;
    for (n, package) in PACKAGES.iter().enumerate() {
        let wheel = crate::models::download(package, &download_dir).await?;
        let to = staging.clone();
        let id = package.id;
        tokio::task::spawn_blocking(move || {
            let done = if n == 0 {
                extract_runtime(&wheel, &to)
            } else {
                extract_nvidia(&wheel, &to, id)
            };
            let _ = std::fs::remove_file(&wheel);
            done
        })
        .await
        .map_err(|e| e.to_string())??;
    }
    let _ = tokio::fs::remove_dir_all(&download_dir).await;
    let target = dir(data_dir);
    tokio::task::spawn_blocking(move || {
        std::fs::write(staging.join("version"), VERSION)
            .map_err(|e| format!("impossible d'écrire {} : {e}", staging.display()))?;
        // The previous install goes only once the new one is complete.
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target)
            .map_err(|e| format!("impossible d'installer {} : {e}", target.display()))?;
        Ok(target.join("libonnxruntime.so"))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn open_zip(wheel: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let file = std::fs::File::open(wheel)
        .map_err(|e| format!("impossible de lire {} : {e}", wheel.display()))?;
    zip::ZipArchive::new(file).map_err(|e| format!("paquet illisible : {e}"))
}

fn read_entry(
    entry: &mut zip::read::ZipFile<'_, std::fs::File>,
    name: &str,
) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry
        .read_to_end(&mut data)
        .map_err(|e| format!("{name} illisible : {e}"))?;
    Ok(data)
}

/// The ONNX Runtime libraries and licences of `wheel`, into `dir`.
fn extract_runtime(wheel: &Path, dir: &Path) -> Result<(), String> {
    let mut zip = open_zip(wheel)?;
    let wanted = RUNTIME_FILES
        .iter()
        .map(|(from, name)| (format!("onnxruntime/capi/{from}"), *name))
        .chain([
            ("onnxruntime/LICENSE".to_owned(), "LICENSE-onnxruntime"),
            (
                "onnxruntime/ThirdPartyNotices.txt".to_owned(),
                "ThirdPartyNotices-onnxruntime.txt",
            ),
        ]);
    for (from, name) in wanted {
        let mut entry = zip
            .by_name(&from)
            .map_err(|e| format!("{from} absent du paquet : {e}"))?;
        let data = read_entry(&mut entry, &from)?;
        crate::openvino::write_file(&dir.join(name), &data)?;
    }
    Ok(())
}

/// The libraries of an NVIDIA `wheel` (`nvidia/<part>/lib/lib*.so*`) and its
/// licence (`LICENSE-<id>.txt`), into `dir`.
fn extract_nvidia(wheel: &Path, dir: &Path, id: &str) -> Result<(), String> {
    let mut zip = open_zip(wheel)?;
    let mut libraries = 0;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| format!("paquet illisible : {e}"))?;
        let path = entry
            .name()
            .map_err(|e| format!("paquet illisible : {e}"))?
            .into_owned();
        let parts: Vec<&str> = path.split('/').collect();
        let library = matches!(parts[..], ["nvidia", .., "lib", file]
            if file.starts_with("lib") && file.contains(".so"));
        let licence = matches!(parts.last(), Some(f) if f.eq_ignore_ascii_case("license.txt"))
            && parts.first().is_some_and(|p| p.ends_with(".dist-info"));
        if !(library || licence) {
            continue;
        }
        let data = read_entry(&mut entry, &path)?;
        let name = if library {
            libraries += 1;
            parts[parts.len() - 1].to_owned()
        } else {
            format!("LICENSE-{id}.txt")
        };
        crate::openvino::write_file(&dir.join(name), &data)?;
    }
    if libraries == 0 {
        return Err(format!("aucune bibliothèque dans le paquet {id}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    const PYPI: &str = "https://files.pythonhosted.org/packages/";

    fn wheel(path: &Path, names: &[&str]) {
        let file = std::fs::File::create(path).expect("wheel");
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for name in names {
            zip.start_file(*name, options).expect("entry");
            zip.write_all(name.as_bytes()).expect("data");
        }
        zip.finish().expect("finish");
    }

    #[test]
    fn keeps_the_libraries_and_their_licences() {
        let tmp = std::env::temp_dir().join(format!("rustnvr-cuda-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("tmp");
        let data = tmp.join("data");
        let out = dir(&data);
        std::fs::create_dir_all(&out).expect("out");
        let ort = tmp.join("ort.whl");
        wheel(
            &ort,
            &[
                "onnxruntime/capi/libonnxruntime.so.1.32.0",
                "onnxruntime/capi/libonnxruntime_providers_shared.so",
                "onnxruntime/capi/libonnxruntime_providers_cuda.so",
                "onnxruntime/capi/libonnxruntime_providers_tensorrt.so",
                "onnxruntime/capi/onnxruntime_pybind11_state.so",
                "onnxruntime/LICENSE",
                "onnxruntime/ThirdPartyNotices.txt",
            ],
        );
        extract_runtime(&ort, &out).expect("runtime");
        let cudnn = tmp.join("cudnn.whl");
        wheel(
            &cudnn,
            &[
                "nvidia/cudnn/lib/libcudnn.so.9",
                "nvidia/cudnn/lib/libcudnn_ops.so.9",
                "nvidia/cudnn/include/cudnn.h",
                "nvidia_cudnn_cu13-9.28.1.4.dist-info/licenses/License.txt",
            ],
        );
        extract_nvidia(&cudnn, &out, "cudnn").expect("cudnn");
        // Not complete before `version` is written.
        assert_eq!(installed(&data), None);
        std::fs::write(out.join("version"), VERSION).expect("version");
        assert_eq!(installed(&data), Some(out.join("libonnxruntime.so")));
        assert!(current(&data));
        for kept in [
            "libcudnn.so.9",
            "libcudnn_ops.so.9",
            "LICENSE-cudnn.txt",
            "LICENSE-onnxruntime",
        ] {
            assert!(out.join(kept).is_file(), "{kept}");
        }
        for left in [
            "cudnn.h",
            "onnxruntime_pybind11_state.so",
            "libonnxruntime_providers_tensorrt.so",
        ] {
            assert!(!out.join(left).exists(), "{left}");
        }
        // A package without libraries is refused.
        let empty = tmp.join("empty.whl");
        wheel(&empty, &["nvidia/cudnn/include/cudnn.h"]);
        assert!(extract_nvidia(&empty, &out, "cudnn").is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn the_size_shown_is_every_package() {
        assert_eq!(BYTES, PACKAGES.iter().map(|p| p.bytes).sum::<u64>());
        assert!(PACKAGES.iter().all(|p| p.url.starts_with(PYPI)));
    }
}
