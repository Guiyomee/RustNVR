//! Intel's OpenCL driver (compute-runtime), which OpenVINO computes with on
//! the graphics chip. Debian 13 no longer has it and a container cannot
//! install it: when the machine has none, Paramètres → Intelligence
//! artificielle downloads Intel's own packages from GitHub (fixed versions
//! and SHA-256, like the models) and keeps their libraries in
//! `<data>/intel-gpu-driver/`; nothing is installed in the system.
//!
//! Intel ships two branches that cover separate chips: `legacy1` (24.35)
//! for generations 8 to 11 (HD 5xx/6xx, UHD 6xx, Iris Plus of Ice Lake…)
//! and the current one (26.44) for generation 12 and later (Tiger Lake,
//! Alder Lake, N100, Arc, Core Ultra…). The chip's PCI id picks the branch,
//! so only one is downloaded. The current branch needs glibc 2.38 (Debian
//! 13, Ubuntu 24.04, the Docker image); on Debian 12, `apt install
//! intel-opencl-icd` is the way.
//!
//! A program finds its libraries only through the environment it was
//! started with: when the chip is chosen and this driver is the one to use,
//! RustNVR restarts itself once at launch with [`environment`] (see
//! `rustnvr-app`).

use crate::models::ModelInfo;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Set (to the driver folder) in the environment of a RustNVR restarted
/// with this driver, so that it does not restart again.
pub const RESTARTED_ENV: &str = "RUSTNVR_INTEL_DRIVER";

/// Branch of Intel's driver a chip needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    /// `legacy1`: generations 8 to 11.
    Legacy,
    /// Generation 12 and later.
    Current,
}

impl Branch {
    /// Name in the API and in the driver folder: `legacy` or `current`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Current => "current",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "legacy" => Some(Self::Legacy),
            "current" => Some(Self::Current),
            _ => None,
        }
    }

    /// The packages of this branch.
    pub fn packages(self) -> &'static [ModelInfo] {
        match self {
            Self::Legacy => LEGACY,
            Self::Current => CURRENT,
        }
    }

    /// Version of Intel's driver RustNVR downloads for this branch.
    pub fn version(self) -> &'static str {
        match self {
            Self::Legacy => "24.35.30872.36",
            Self::Current => "26.44.40734.8",
        }
    }

    /// What is downloaded for this branch.
    pub fn bytes(self) -> u64 {
        self.packages().iter().map(|p| p.bytes).sum()
    }

    /// File name of the OpenCL driver itself, in `lib/`.
    fn icd(self) -> &'static str {
        match self {
            Self::Legacy => "libigdrcl_legacy1.so",
            Self::Current => "libigdrcl.so",
        }
    }
}

/// The branch for the PCI device id of an Intel chip; `None`: a chip
/// neither branch knows (older than generation 8, or newer than 26.44).
pub fn branch_for(device_id: u16) -> Option<Branch> {
    if LEGACY_IDS.binary_search(&device_id).is_ok() {
        Some(Branch::Legacy)
    } else if CURRENT_IDS.binary_search(&device_id).is_ok() {
        Some(Branch::Current)
    } else {
        None
    }
}

/// An Intel graphics chip seen in `/sys/class/drm`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    /// PCI device id (`0x1912`: HD Graphics 530).
    pub device_id: u16,
    /// Its render node (`/dev/dri/renderD128`).
    pub render_node: PathBuf,
    /// Whether RustNVR may open the render node (group `render`).
    pub usable: bool,
}

impl Chip {
    /// The branch of the driver it needs, if known.
    pub fn branch(&self) -> Option<Branch> {
        branch_for(self.device_id)
    }
}

/// The first Intel graphics chip with a render node, preferring one RustNVR
/// can open. Blocking (a few small reads).
pub fn chip() -> Option<Chip> {
    let mut chips: Vec<Chip> = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("renderD") {
                return None;
            }
            let read = |f: &str| std::fs::read_to_string(entry.path().join("device").join(f));
            if read("vendor").ok()?.trim() != "0x8086" {
                return None;
            }
            let device = read("device").ok()?;
            let device_id = u16::from_str_radix(device.trim().trim_start_matches("0x"), 16).ok()?;
            let render_node = Path::new("/dev/dri").join(&name);
            let usable = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&render_node)
                .is_ok();
            Some(Chip {
                device_id,
                render_node,
                usable,
            })
        })
        .collect();
    chips.sort_by_key(|c| (!c.usable, c.render_node.clone()));
    chips.into_iter().next()
}

/// Whether the machine has its own Intel OpenCL driver (an `intel*.icd` in
/// `/etc/OpenCL/vendors`, as `apt install intel-opencl-icd` leaves): then
/// it is used and nothing is downloaded.
pub fn system_driver() -> bool {
    std::fs::read_dir("/etc/OpenCL/vendors").is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name.starts_with("intel") && name.ends_with(".icd")
        })
    })
}

/// Whether the OpenCL loader (`libOpenCL.so.1`, package
/// `ocl-icd-libopencl1`, which FFmpeg already brings) is installed: OpenVINO
/// reaches every OpenCL driver through it.
pub fn opencl_loader() -> bool {
    [
        "/usr/lib/x86_64-linux-gnu",
        "/lib/x86_64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/usr/local/lib",
    ]
    .iter()
    .any(|d| Path::new(d).join("libOpenCL.so.1").exists())
}

/// Where the downloaded driver lives: `<data>/intel-gpu-driver`.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("intel-gpu-driver")
}

/// A downloaded driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Installed {
    /// Its branch.
    pub branch: Branch,
    /// It is the version this RustNVR downloads ([`Branch::version`]);
    /// `false`: an older RustNVR downloaded it (it still works, an update
    /// is offered).
    pub current: bool,
}

/// The downloaded driver, when it is complete. The `branch` file holds the
/// branch and its version (`legacy 24.35.30872.36`).
pub fn installed(data_dir: &Path) -> Option<Installed> {
    let dir = dir(data_dir);
    let text = std::fs::read_to_string(dir.join("branch")).ok()?;
    let mut words = text.split_whitespace();
    let branch = Branch::parse(words.next()?)?;
    let current = words.next() == Some(branch.version());
    dir.join("lib")
        .join(branch.icd())
        .is_file()
        .then_some(Installed { branch, current })
}

/// Downloads the packages of `branch` (each checked by its SHA-256) and
/// keeps their libraries in `<data>/intel-gpu-driver/lib`; the downloaded
/// files are removed after.
pub async fn install(data_dir: &Path, branch: Branch) -> Result<(), String> {
    let download_dir = data_dir.join("intel-gpu-driver.download");
    let mut debs = Vec::new();
    for package in branch.packages() {
        let deb = crate::models::download(package, &download_dir)
            .await
            .map_err(|e| format!("pilote d'Intel ({}) : {e}", package.file))?;
        debs.push(deb);
    }
    let target = dir(data_dir);
    let staging = data_dir.join("intel-gpu-driver.new");
    let result = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_dir_all(&staging);
        let lib = staging.join("lib");
        std::fs::create_dir_all(&lib)
            .map_err(|e| format!("impossible de créer {} : {e}", lib.display()))?;
        for deb in &debs {
            extract_deb(deb, &lib)?;
        }
        if !lib.join(branch.icd()).is_file() {
            return Err(format!("{} absent des paquets d'Intel", branch.icd()));
        }
        std::fs::write(
            staging.join("branch"),
            format!("{} {}", branch.as_str(), branch.version()),
        )
        .map_err(|e| format!("impossible d'écrire {} : {e}", staging.display()))?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target)
            .map_err(|e| format!("impossible d'installer {} : {e}", target.display()))
    })
    .await
    .map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_dir_all(&download_dir).await;
    result
}

/// The environment that makes the downloaded driver the one OpenCL finds:
/// `OCL_ICD_VENDORS` (a folder with its `.icd`, written here with the
/// absolute path of today's data folder), `LD_LIBRARY_PATH` (its libraries
/// first) and [`RESTARTED_ENV`]. `None` when it is not downloaded.
pub fn environment(data_dir: &Path) -> Result<Option<Vec<(OsString, OsString)>>, String> {
    let Some(Installed { branch, .. }) = installed(data_dir) else {
        return Ok(None);
    };
    let dir = std::path::absolute(dir(data_dir)).map_err(|e| e.to_string())?;
    let lib = dir.join("lib");
    let vendors = dir.join("vendors");
    std::fs::create_dir_all(&vendors)
        .map_err(|e| format!("impossible de créer {} : {e}", vendors.display()))?;
    std::fs::write(
        vendors.join("intel.icd"),
        format!("{}\n", lib.join(branch.icd()).display()),
    )
    .map_err(|e| format!("impossible d'écrire {} : {e}", vendors.display()))?;
    let before = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
    let mut paths = vec![lib.clone()];
    if let Some(old) = std::env::var_os("LD_LIBRARY_PATH") {
        paths.extend(std::env::split_paths(&old).filter(|p| *p != lib));
    }
    let library_path = std::env::join_paths(paths).map_err(|e| e.to_string())?;
    Ok(Some(vec![
        ("OCL_ICD_VENDORS".into(), vendors.into_os_string()),
        ("LD_LIBRARY_PATH".into(), library_path),
        (RESTARTED_ENV.into(), dir.into_os_string()),
        // For the programs RustNVR starts (rustnvr_core::child).
        (rustnvr_core::child::LIBRARY_PATH_BEFORE.into(), before),
    ]))
}

/// Keeps the shared libraries of a Debian package (an `ar` archive holding
/// `data.tar.gz` or `data.tar.zst`) flat in `lib`: the files, and the
/// versioned names that point to them (`libigc.so.1` → …). Development
/// names (`libigc.so`) and the offline compiler (`libocloc`) are left out.
fn extract_deb(deb: &Path, lib: &Path) -> Result<(), String> {
    let mut file = std::fs::File::open(deb)
        .map_err(|e| format!("impossible de lire {} : {e}", deb.display()))?;
    let name = deb
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let bad = |what: &str| format!("{name} : paquet illisible ({what})");
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).map_err(|_| bad("en-tête"))?;
    if &magic != b"!<arch>\n" {
        return Err(bad("en-tête"));
    }
    loop {
        let mut header = [0u8; 60];
        if file.read_exact(&mut header).is_err() {
            return Err(bad("data.tar absent"));
        }
        let member = String::from_utf8_lossy(&header[..16])
            .trim_end()
            .trim_end_matches('/')
            .to_owned();
        let size: u64 = String::from_utf8_lossy(&header[48..58])
            .trim()
            .parse()
            .map_err(|_| bad("taille"))?;
        if member.starts_with("data.tar") {
            let data = (&mut file).take(size);
            let reader: Box<dyn Read> = match member.as_str() {
                "data.tar.gz" => Box::new(flate2::read::GzDecoder::new(data)),
                "data.tar.zst" => Box::new(
                    ruzstd::decoding::StreamingDecoder::new(data)
                        .map_err(|e| bad(&e.to_string()))?,
                ),
                "data.tar" => Box::new(data),
                other => return Err(bad(other)),
            };
            return keep_libraries(reader, lib).map_err(|e| format!("{name} : {e}"));
        }
        // Members are padded to an even size.
        std::io::copy(&mut (&mut file).take(size + size % 2), &mut std::io::sink())
            .map_err(|_| bad("contenu"))?;
    }
}

/// Whether `name` is kept: a shared library, not a development name.
fn wanted(name: &str, symlink: bool) -> bool {
    if name.starts_with("libocloc") || !name.starts_with("lib") {
        return false;
    }
    match name.split_once(".so") {
        // `libigc.so.1`, `libigc.so.1.0.17537.24`.
        Some((_, rest)) if rest.starts_with('.') => true,
        // `libigc.so`: only the OpenCL drivers themselves, which have no
        // version and are files.
        Some((_, "")) => !symlink && name.starts_with("libigdrcl"),
        _ => false,
    }
}

/// Writes the wanted files and links of a tar archive into `lib`.
fn keep_libraries(reader: impl Read, lib: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let kind = entry.header().entry_type();
        let target = lib.join(&name);
        if kind.is_file() && wanted(&name, false) {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
            write_library(&target, &data)?;
        } else if kind.is_symlink() && wanted(&name, true) {
            let Some(to) = entry
                .link_name()
                .map_err(|e| e.to_string())?
                .and_then(|l| l.file_name().map(|n| n.to_os_string()))
            else {
                continue;
            };
            let _ = std::fs::remove_file(&target);
            link(Path::new(&to), &target)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn write_library(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(path, data)
        .map_err(|e| format!("impossible d'écrire {} : {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("{} : {e}", path.display()))
}

#[cfg(not(unix))]
fn write_library(path: &Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("impossible d'écrire {} : {e}", path.display()))
}

#[cfg(unix)]
fn link(to: &Path, alias: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(to, alias)
        .map_err(|e| format!("impossible de créer {} : {e}", alias.display()))
}

#[cfg(not(unix))]
fn link(to: &Path, alias: &Path) -> Result<(), String> {
    std::fs::copy(alias.with_file_name(to), alias)
        .map(|_| ())
        .map_err(|e| format!("impossible de créer {} : {e}", alias.display()))
}

/// Licence of Intel's driver and compiler.
pub const LICENSE: &str = "MIT (Intel compute-runtime, IGC)";

/// `legacy1` packages: compute-runtime 24.35.30872.36 and its compiler
/// IGC 1.0.17537.24 (the last builds for generations 8 to 11).
const LEGACY: &[ModelInfo] = &[
    ModelInfo {
        id: "intel-igc-core-1",
        name: "Intel Graphics Compiler 1.0.17537.24",
        file: "intel-igc-core_1.0.17537.24_amd64.deb",
        url: "https://github.com/intel/intel-graphics-compiler/releases/download/igc-1.0.17537.24/intel-igc-core_1.0.17537.24_amd64.deb",
        sha256: "c1e1ecdfe2064c047c552651cfdcdafc504f2033afafba65654338b880048b67",
        bytes: 32_359_652,
        license: LICENSE,
        hint: "",
    },
    ModelInfo {
        id: "intel-igc-opencl-1",
        name: "Intel Graphics Compiler 1.0.17537.24 (OpenCL)",
        file: "intel-igc-opencl_1.0.17537.24_amd64.deb",
        url: "https://github.com/intel/intel-graphics-compiler/releases/download/igc-1.0.17537.24/intel-igc-opencl_1.0.17537.24_amd64.deb",
        sha256: "dd016400f87fa2b6a9fa9fbcca7eb4a2629174a29de679709f9bec5cede88b0e",
        bytes: 117_546_612,
        license: LICENSE,
        hint: "",
    },
    ModelInfo {
        id: "intel-opencl-icd-legacy1",
        name: "Intel compute-runtime 24.35 (legacy1)",
        file: "intel-opencl-icd-legacy1_24.35.30872.36_amd64.deb",
        url: "https://github.com/intel/compute-runtime/releases/download/24.35.30872.36/intel-opencl-icd-legacy1_24.35.30872.36_amd64.deb",
        sha256: "bbe71e4f414259e06a10cde72c29a2bd78d41b2bb2f6f8463b1806797fe66e85",
        bytes: 2_042_756,
        license: LICENSE,
        hint: "",
    },
    ModelInfo {
        id: "libigdgmm12-22.5",
        name: "Intel gmmlib 22.5.0",
        file: "libigdgmm12_22.5.0_amd64.deb",
        url: "https://github.com/intel/compute-runtime/releases/download/24.35.30872.36/libigdgmm12_22.5.0_amd64.deb",
        sha256: "cc29d14df83cff1b3c6a66baa39257f0211b168ab43a99c2dc62a3734431bc23",
        bytes: 179_676,
        license: LICENSE,
        hint: "",
    },
];

/// Current packages: compute-runtime 26.44.40734.8 and IGC 2.43.9.
const CURRENT: &[ModelInfo] = &[
    ModelInfo {
        id: "intel-igc-core-2",
        name: "Intel Graphics Compiler 2.43.9",
        file: "intel-igc-core-2_2.43.9+23453_amd64.deb",
        url: "https://github.com/intel/intel-graphics-compiler/releases/download/v2.43.9/intel-igc-core-2_2.43.9+23453_amd64.deb",
        sha256: "552916f771d8ec69a04e88f7c5a760f29c9cb2302dbf721ebde2144eae94817f",
        bytes: 29_240_396,
        license: LICENSE,
        hint: "",
    },
    ModelInfo {
        id: "intel-igc-opencl-2",
        name: "Intel Graphics Compiler 2.43.9 (OpenCL)",
        file: "intel-igc-opencl-2_2.43.9+23453_amd64.deb",
        url: "https://github.com/intel/intel-graphics-compiler/releases/download/v2.43.9/intel-igc-opencl-2_2.43.9+23453_amd64.deb",
        sha256: "aec09bf2e1f30f6bfb79597a42b3f7d9935c5835c5cfbf863f28ceff48fc88d6",
        bytes: 79_562_268,
        license: LICENSE,
        hint: "",
    },
    ModelInfo {
        id: "intel-opencl-icd",
        name: "Intel compute-runtime 26.44",
        file: "intel-opencl-icd_26.44.40734.8-0_amd64.deb",
        url: "https://github.com/intel/compute-runtime/releases/download/26.44.40734.8/intel-opencl-icd_26.44.40734.8-0_amd64.deb",
        sha256: "9d54a23957cb695a9602d389e70d124b3734331a732e7e20074bb6894e221d22",
        bytes: 2_745_970,
        license: LICENSE,
        hint: "",
    },
    ModelInfo {
        id: "libigdgmm12-22.10",
        name: "Intel gmmlib 22.10.2",
        file: "libigdgmm12_22.10.2_amd64.deb",
        url: "https://github.com/intel/compute-runtime/releases/download/26.44.40734.8/libigdgmm12_22.10.2_amd64.deb",
        sha256: "053fceadb84a1d2f9a30a0d1bc9b16424b3f1a90cc49900fcd80aadcf25c8a4d",
        bytes: 184_502,
        license: LICENSE,
        hint: "",
    },
];

/// PCI device ids of the `legacy1` branch (generations 8 to 11), from
/// `shared/source/dll/devices/devices_base.inl` of compute-runtime 24.35.
const LEGACY_IDS: [u16; 137] = [
    0x0A84, 0x1602, 0x1606, 0x160A, 0x160D, 0x160E, 0x1612, 0x1616, 0x161A, 0x161D, 0x161E, 0x1622,
    0x1626, 0x162A, 0x162B, 0x162D, 0x162E, 0x1902, 0x1906, 0x190A, 0x190B, 0x190E, 0x1912, 0x1913,
    0x1916, 0x1917, 0x191A, 0x191B, 0x191D, 0x191E, 0x1921, 0x1923, 0x1926, 0x1927, 0x192A, 0x192B,
    0x192D, 0x1932, 0x193A, 0x193B, 0x193D, 0x1A84, 0x1A85, 0x3184, 0x3185, 0x3E90, 0x3E91, 0x3E92,
    0x3E93, 0x3E94, 0x3E95, 0x3E96, 0x3E98, 0x3E99, 0x3E9A, 0x3E9B, 0x3EA0, 0x3EA1, 0x3EA2, 0x3EA3,
    0x3EA4, 0x3EA5, 0x3EA6, 0x3EA7, 0x3EA8, 0x3EA9, 0x4500, 0x4541, 0x4551, 0x4555, 0x4571, 0x4E51,
    0x4E55, 0x4E61, 0x4E71, 0x5902, 0x5906, 0x5908, 0x590A, 0x590B, 0x590E, 0x5912, 0x5913, 0x5915,
    0x5916, 0x5917, 0x591A, 0x591B, 0x591C, 0x591D, 0x591E, 0x5921, 0x5923, 0x5926, 0x5927, 0x592A,
    0x592B, 0x5932, 0x593A, 0x593B, 0x593D, 0x5A84, 0x5A85, 0x8A50, 0x8A51, 0x8A52, 0x8A56, 0x8A58,
    0x8A5A, 0x8A5C, 0x9840, 0x9905, 0x9906, 0x9907, 0x9908, 0x9B21, 0x9B41, 0x9BA0, 0x9BA2, 0x9BA4,
    0x9BA5, 0x9BA8, 0x9BAA, 0x9BAB, 0x9BAC, 0x9BC0, 0x9BC2, 0x9BC4, 0x9BC5, 0x9BC6, 0x9BC8, 0x9BCA,
    0x9BCB, 0x9BCC, 0x9BE6, 0x9BF6, 0xFF05,
];

/// PCI device ids of the current branch (generation 12 and later), from the
/// same file of compute-runtime 26.44.
const CURRENT_IDS: [u16; 176] = [
    0x0B69, 0x0B6E, 0x0BD0, 0x0BD4, 0x0BD5, 0x0BD6, 0x0BD7, 0x0BD8, 0x0BD9, 0x0BDA, 0x0BDB, 0x4626,
    0x4628, 0x462A, 0x4680, 0x4682, 0x4688, 0x468A, 0x468B, 0x4690, 0x4692, 0x4693, 0x46A0, 0x46A1,
    0x46A3, 0x46A6, 0x46A8, 0x46AA, 0x46B0, 0x46B1, 0x46B3, 0x46C0, 0x46C1, 0x46C3, 0x46D0, 0x46D1,
    0x46D2, 0x46D3, 0x46D4, 0x4905, 0x4906, 0x4907, 0x4908, 0x4909, 0x4C80, 0x4C8A, 0x4C8B, 0x4C8C,
    0x4C90, 0x4C9A, 0x4F80, 0x4F81, 0x4F82, 0x4F83, 0x4F84, 0x4F85, 0x4F86, 0x4F87, 0x4F88, 0x5690,
    0x5691, 0x5692, 0x5693, 0x5694, 0x5695, 0x5696, 0x5697, 0x56A0, 0x56A1, 0x56A2, 0x56A3, 0x56A4,
    0x56A5, 0x56A6, 0x56AF, 0x56B0, 0x56B1, 0x56B2, 0x56B3, 0x56BA, 0x56BB, 0x56BC, 0x56BD, 0x56BE,
    0x56BF, 0x56C0, 0x56C1, 0x56C2, 0x6420, 0x64A0, 0x64B0, 0x674C, 0x674D, 0x674E, 0x674F, 0x6750,
    0x6751, 0x7D40, 0x7D41, 0x7D45, 0x7D51, 0x7D55, 0x7D67, 0x7DD1, 0x7DD5, 0x9A40, 0x9A49, 0x9A59,
    0x9A60, 0x9A68, 0x9A70, 0x9A78, 0xA720, 0xA721, 0xA780, 0xA781, 0xA782, 0xA783, 0xA788, 0xA789,
    0xA78A, 0xA78B, 0xA7A0, 0xA7A1, 0xA7A8, 0xA7A9, 0xA7AA, 0xA7AB, 0xA7AC, 0xA7AD, 0xB080, 0xB081,
    0xB082, 0xB083, 0xB084, 0xB085, 0xB086, 0xB087, 0xB08F, 0xB090, 0xB0A0, 0xB0A1, 0xB0B0, 0xD740,
    0xD741, 0xD742, 0xD743, 0xD744, 0xD745, 0xD74A, 0xD74B, 0xD750, 0xD751, 0xD752, 0xD753, 0xD754,
    0xD755, 0xD756, 0xD757, 0xD75F, 0xE202, 0xE209, 0xE20B, 0xE20C, 0xE20D, 0xE210, 0xE211, 0xE212,
    0xE215, 0xE216, 0xE220, 0xE221, 0xE222, 0xE223, 0xFD80, 0xFD81,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn the_chip_picks_the_branch() {
        assert!(LEGACY_IDS.is_sorted() && CURRENT_IDS.is_sorted());
        // HD Graphics 530 (i5-6500), UHD 630, N100, Arc A770, Haswell.
        assert_eq!(branch_for(0x1912), Some(Branch::Legacy));
        assert_eq!(branch_for(0x3E92), Some(Branch::Legacy));
        assert_eq!(branch_for(0x46D1), Some(Branch::Current));
        assert_eq!(branch_for(0x56A0), Some(Branch::Current));
        assert_eq!(branch_for(0x0412), None);
        assert!(
            LEGACY_IDS
                .iter()
                .all(|id| CURRENT_IDS.binary_search(id).is_err())
        );
    }

    #[test]
    fn libraries_kept() {
        assert!(wanted("libigc.so.1", true));
        assert!(wanted("libigc.so.1.0.17537.24", false));
        assert!(wanted("libiga64.so.2.43.9+1794319455", false));
        assert!(wanted("libigdrcl.so", false));
        assert!(wanted("libigdrcl_legacy1.so", false));
        assert!(!wanted("libigc.so", true));
        assert!(!wanted("libopencl-clang.so", false));
        assert!(!wanted("libocloc_legacy1.so", false));
        assert!(!wanted("intel.icd", false));
        assert!(!wanted("copyright", false));
    }

    /// A Debian package holding `files` (path, data) and `links` (path,
    /// target), its data compressed with gzip.
    fn fake_deb(path: &Path, files: &[(&str, &[u8])], links: &[(&str, &str)]) {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut h, name, *data).expect("file");
        }
        for (name, to) in links {
            let mut h = tar::Header::new_gnu();
            h.set_size(0);
            h.set_mode(0o777);
            h.set_entry_type(tar::EntryType::Symlink);
            tar.append_link(&mut h, name, to).expect("link");
        }
        let tar = tar.into_inner().expect("tar");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).expect("gz");
        let data = gz.finish().expect("gz");
        let mut deb = b"!<arch>\n".to_vec();
        for (name, body) in [("debian-binary", b"2.0\n".to_vec()), ("data.tar.gz", data)] {
            let header = format!(
                "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                name,
                0,
                0,
                0,
                100_644,
                body.len()
            );
            deb.extend(header.bytes());
            deb.extend(&body);
            if body.len() % 2 == 1 {
                deb.push(b'\n');
            }
        }
        std::fs::write(path, deb).expect("deb");
    }

    #[test]
    fn a_package_leaves_only_its_libraries() {
        let tmp = std::env::temp_dir().join(format!("rustnvr-intel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let lib = tmp.join("lib");
        std::fs::create_dir_all(&lib).expect("tmp");
        let deb = tmp.join("p.deb");
        fake_deb(
            &deb,
            &[
                ("./usr/local/lib/libigc.so.1.0.1", b"igc"),
                (
                    "./usr/lib/x86_64-linux-gnu/intel-opencl/libigdrcl_legacy1.so",
                    b"icd",
                ),
                ("./usr/lib/x86_64-linux-gnu/libocloc_legacy1.so", b"ocloc"),
                ("./etc/OpenCL/vendors/intel_legacy1.icd", b"/usr/lib/..."),
                ("./usr/share/doc/copyright", b"MIT"),
            ],
            &[
                ("./usr/local/lib/libigc.so.1", "libigc.so.1.0.1"),
                ("./usr/local/lib/libigc.so", "libigc.so.1"),
            ],
        );
        extract_deb(&deb, &lib).expect("extract");
        let mut names: Vec<String> = std::fs::read_dir(&lib)
            .expect("lib")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["libigc.so.1", "libigc.so.1.0.1", "libigdrcl_legacy1.so"]
        );
        assert_eq!(
            std::fs::read(lib.join("libigc.so.1")).expect("link"),
            b"igc"
        );
        // The environment points OpenCL to the driver of the branch.
        let data = tmp.join("data");
        assert_eq!(environment(&data).expect("env"), None);
        std::fs::create_dir_all(dir(&data).join("lib")).expect("dir");
        std::fs::copy(
            lib.join("libigdrcl_legacy1.so"),
            dir(&data).join("lib/libigdrcl_legacy1.so"),
        )
        .expect("copy");
        // Written by an older RustNVR: usable, but an update is offered.
        std::fs::write(dir(&data).join("branch"), "legacy").expect("branch");
        let old = Installed {
            branch: Branch::Legacy,
            current: false,
        };
        assert_eq!(installed(&data), Some(old));
        std::fs::write(
            dir(&data).join("branch"),
            format!("legacy {}", Branch::Legacy.version()),
        )
        .expect("branch");
        assert_eq!(installed(&data).map(|i| i.current), Some(true));
        let env = environment(&data).expect("env").expect("installed");
        let vendors = &env
            .iter()
            .find(|(k, _)| k == "OCL_ICD_VENDORS")
            .expect("vendors")
            .1;
        let icd = std::fs::read_to_string(Path::new(vendors).join("intel.icd")).expect("icd");
        assert!(
            icd.trim()
                .ends_with("intel-gpu-driver/lib/libigdrcl_legacy1.so"),
            "{icd}"
        );
        assert!(Path::new(icd.trim()).is_absolute());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
