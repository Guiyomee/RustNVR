//! ONNX Runtime as the engine of the built-in recognition, when its library
//! is installed next to RustNVR: 2 to 4 times faster than tract on the same
//! processor (YOLOX-m on an i5-6500: 350 ms instead of 1250 ms;
//! docs/MESURES.md). Nothing to link at build time: `libonnxruntime.so`
//! (the official build of Microsoft, from its PyPI package) is loaded when
//! the first model is, and tract stays the engine without it.
//!
//! Where the library is looked for, in order: `RUSTNVR_ORT_LIB` (a path, or
//! `off` to keep tract), `../lib/rustnvr/libonnxruntime.so` next to the
//! program (the archive's layout: `/usr/local/bin` → `/usr/local/lib`),
//! `/usr/local/lib/rustnvr/` and `/usr/lib/rustnvr/`.
//!
//! One picture is spread over the processor cores that RustNVR may use
//! (those of a LXC, a Docker `cpus` limit or a CPU affinity count, not the
//! machine's), or over `RUSTNVR_AI_THREADS` of them (to leave one free, on
//! a Raspberry Pi for instance). Idle threads do not spin between pictures
//! (ONNX Runtime's default, which burns processor time on a shared machine).
//!
//! With an [`Accelerator`] set before the first model (the Intel graphics
//! chip, `crate::openvino`, or an NVIDIA card, `crate::cuda`), its build of
//! the library is loaded instead, and each model is first offered to the
//! chip; a model the chip cannot take runs on the processor with the same
//! library.

use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::SessionBuilder;
use ort::value::{Tensor, ValueType};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// File name of the library.
const LIBRARY: &str = "libonnxruntime.so";

/// The environment, made once per process (the library cannot be loaded
/// twice); `Err`: why ONNX Runtime is not used.
static ENVIRONMENT: OnceLock<Result<(Environment, PathBuf), String>> = OnceLock::new();

/// A graphics chip to compute on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accelerator {
    /// The build of `libonnxruntime.so` that has its execution provider.
    pub library: PathBuf,
    /// The execution provider.
    pub provider: Provider,
}

/// How a model reaches the chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Provider {
    /// OpenVINO (an Intel graphics chip).
    OpenVino {
        /// OpenVINO device: `GPU` (the Intel graphics chip).
        device: String,
        /// Where OpenVINO keeps the compiled models (seconds saved at start).
        cache_dir: PathBuf,
    },
    /// CUDA (an NVIDIA card); NVIDIA's libraries are next to `library`.
    Cuda,
}

/// The accelerator asked for: it decides the library until one is loaded,
/// then only whether new models go to the chip.
static ACCELERATOR: std::sync::Mutex<Option<Accelerator>> = std::sync::Mutex::new(None);

/// Asks for `accelerator`, or for the processor (`None`), for the models
/// loaded from now on. Going to the chip needs its library: once another
/// one is loaded (the library is chosen once per process), it waits for
/// the next start. Returns whether the models now go where asked.
pub fn set_accelerator(accelerator: Option<Accelerator>) -> bool {
    let effective = match (&accelerator, loaded_library()) {
        (Some(acc), Some(loaded)) => acc.library == loaded,
        _ => true,
    };
    *ACCELERATOR.lock().unwrap_or_else(|e| e.into_inner()) = accelerator;
    effective
}

/// The library loaded, once a model was (`None` before, or with tract).
pub fn loaded_library() -> Option<PathBuf> {
    match ENVIRONMENT.get() {
        Some(Ok((_, path))) => Some(path.clone()),
        _ => None,
    }
}

/// The accelerator asked for, if any.
fn accelerator() -> Option<Accelerator> {
    ACCELERATOR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// The library to load, or `None` when there is none (or `off`).
fn library() -> Option<PathBuf> {
    if let Some(chosen) = std::env::var_os("RUSTNVR_ORT_LIB") {
        if chosen == "off" || chosen.is_empty() {
            return None;
        }
        return Some(PathBuf::from(chosen));
    }
    if let Some(acc) = accelerator().filter(|a| a.library.is_file()) {
        return Some(acc.library.clone());
    }
    let next_to_program = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|bin| bin.join("../lib/rustnvr").join(LIBRARY))
    });
    next_to_program
        .into_iter()
        .chain([
            Path::new("/usr/local/lib/rustnvr").join(LIBRARY),
            Path::new("/usr/lib/rustnvr").join(LIBRARY),
        ])
        .find(|p| p.is_file())
}

/// The environment and the library loaded, `Ok(None)` without a library.
fn environment() -> Result<Option<&'static (Environment, PathBuf)>, String> {
    if ENVIRONMENT.get().is_none() {
        let Some(path) = library() else {
            return Ok(None);
        };
        let made = ort::init_from(&path)
            .map_err(|e| format!("cannot load {}: {e}", path.display()))
            .and_then(|b| {
                b.with_name("rustnvr")
                    .build()
                    .map_err(|e| format!("{}: {e}", path.display()))
            })
            .map(|env| (env, path));
        let _ = ENVIRONMENT.set(made);
    }
    match ENVIRONMENT.get() {
        Some(Ok(env)) => Ok(Some(env)),
        Some(Err(e)) => Err(e.clone()),
        None => Ok(None),
    }
}

/// Most threads accepted from `RUSTNVR_AI_THREADS`.
const MAX_THREADS: usize = 64;

/// Threads for one picture: `RUSTNVR_AI_THREADS` (1 to 64), else the cores
/// RustNVR may use (cgroup quota and affinity included).
pub(crate) fn threads() -> usize {
    std::env::var("RUSTNVR_AI_THREADS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| (1..=MAX_THREADS).contains(n))
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// A model opened with ONNX Runtime.
pub(crate) struct Opened {
    pub session: Session,
    /// The library it runs on.
    pub library: PathBuf,
    /// Processor threads of one picture (on the processor).
    pub threads: usize,
    /// Where it computes: `CPU`, `GPU NVIDIA` through CUDA, or `GPU Intel`
    /// through OpenVINO (`CPU (OpenVINO)` when OpenVINO is asked for the
    /// processor, in trials).
    pub device: &'static str,
}

/// A model opened with ONNX Runtime: offered to the accelerator first when
/// `chip` and one is set (it falls back to the processor when the chip does
/// not take it), else on the processor. `Ok(None)`: no library installed,
/// tract is used.
pub(crate) fn open_on(model: &Path, chip: bool) -> Result<Option<Opened>, String> {
    let Some((env, library)) = environment()? else {
        return Ok(None);
    };
    let threads = threads();
    let fail =
        |e: &dyn std::fmt::Display| format!("ONNX Runtime cannot open {}: {e}", model.display());
    let builder = || -> Result<SessionBuilder, String> {
        Session::builder(env)
            .map_err(|e| fail(&e))?
            .with_intra_threads(threads)
            .map_err(|e| fail(&e))?
            .with_intra_op_spinning(false)
            .map_err(|e| fail(&e))
    };
    if let Some(acc) = accelerator().filter(|a| chip && &a.library == library) {
        let (provider, device) = match &acc.provider {
            Provider::OpenVino { device, cache_dir } => (
                ort::ep::OpenVINO::default()
                    .with_device_type(device)
                    .with_cache_dir(cache_dir.display())
                    .build()
                    .error_on_failure(),
                match device.get(..3) {
                    Some("GPU") => "GPU Intel",
                    Some("NPU") => "NPU Intel",
                    _ => "CPU (OpenVINO)",
                },
            ),
            Provider::Cuda => {
                preload_cuda(library);
                (
                    ort::ep::CUDA::default().build().error_on_failure(),
                    "GPU NVIDIA",
                )
            }
        };
        // No weights repacked for ONNX Runtime's own processor kernels: the
        // chip runs the model, and that second copy of the weights only
        // took memory (YOLOX-m with OpenVINO: 417 → 313 MB, same speed;
        // docs/MESURES.md).
        let on_chip = builder()?
            .with_prepacking(false)
            .map_err(|e| fail(&e))
            .and_then(|b| b.with_execution_providers([provider]).map_err(|e| fail(&e)))
            .and_then(|mut b| b.commit_from_file(model).map_err(|e| fail(&e)));
        match on_chip {
            Ok(session) => {
                return Ok(Some(Opened {
                    session,
                    library: library.clone(),
                    threads,
                    device,
                }));
            }
            Err(e) => tracing::warn!(
                device,
                error = %e,
                "the graphics chip does not take this model: it runs on the processor"
            ),
        }
    }
    let session = builder()?.commit_from_file(model).map_err(|e| fail(&e))?;
    Ok(Some(Opened {
        session,
        library: library.clone(),
        threads,
        device: "CPU",
    }))
}

/// Loads NVIDIA's libraries downloaded next to the CUDA build of the
/// library (`crate::cuda`), once, so that its CUDA provider finds them
/// (they are not in the linker's path). A missing one is only logged: the
/// provider then says what it lacks, and the model runs on the processor.
fn preload_cuda(library: &Path) {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let Some(dir) = library.parent() else {
            return;
        };
        let wanted = ort::ep::cuda::CUDA_DYLIBS
            .iter()
            .chain(ort::ep::cuda::CUDNN_DYLIBS);
        for name in wanted {
            if let Err(e) = ort::util::preload_dylib(dir.join(name)) {
                tracing::warn!(library = name, error = %e, "cannot load an NVIDIA library");
            }
        }
    });
}

/// Side of the square `1×3×side×side` input of `session`, if it fixes one.
pub(crate) fn square_input(session: &Session) -> Option<usize> {
    session
        .inputs()
        .first()
        .and_then(|input| match input.dtype() {
            ValueType::Tensor { shape, .. } => match shape.as_ref() {
                [1, 3, h, w] if h == w && *h > 0 => usize::try_from(*h).ok(),
                _ => None,
            },
            _ => None,
        })
}

/// A YOLOX model opened with ONNX Runtime and the side of its square input
/// (416 when the model does not fix it, as with tract). `Ok(None)`: no
/// library installed, tract is used.
pub(crate) fn load(model: &Path, chip: bool) -> Result<Option<(Opened, usize)>, String> {
    let Some(opened) = open_on(model, chip)? else {
        return Ok(None);
    };
    let size = square_input(&opened.session).unwrap_or(416);
    Ok(Some((opened, size)))
}

/// Runs the model on `input` (1×3×size×size): the rows of its first output.
pub(crate) fn run(session: &mut Session, input: Vec<f32>, size: usize) -> Result<Vec<f32>, String> {
    run_input(session, [1, 3, size, size], input, None)
}

/// Runs `session` on one input of `shape`: the values of the output named
/// `output` (the first one when `None`).
pub(crate) fn run_input<T>(
    session: &mut Session,
    shape: [usize; 4],
    input: Vec<T>,
    output: Option<&str>,
) -> Result<Vec<f32>, String>
where
    T: ort::value::PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static,
{
    let index = match output {
        Some(name) => session
            .outputs()
            .iter()
            .position(|o| o.name() == name)
            .ok_or_else(|| format!("the model has no output {name:?}"))?,
        None => 0,
    };
    let tensor =
        Tensor::from_array((shape, input.into_boxed_slice())).map_err(|e| e.to_string())?;
    let outputs = session
        .run(ort::inputs![tensor])
        .map_err(|e| format!("inference: {e}"))?;
    let (_, values) = outputs[index]
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    Ok(values.to_vec())
}

/// Runs `session` once on one input of `shape` and returns the values of each
/// output named in `names`, in that order (a model with several outputs, such
/// as the face detector's per-stride heads). Blocking.
#[cfg(feature = "onnx")]
pub(crate) fn run_named(
    session: &mut Session,
    shape: [usize; 4],
    input: Vec<f32>,
    names: &[&str],
) -> Result<Vec<Vec<f32>>, String> {
    let indices = names
        .iter()
        .map(|name| {
            session
                .outputs()
                .iter()
                .position(|o| o.name() == *name)
                .ok_or_else(|| format!("the model has no output {name:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let tensor =
        Tensor::from_array((shape, input.into_boxed_slice())).map_err(|e| e.to_string())?;
    let outputs = session
        .run(ort::inputs![tensor])
        .map_err(|e| format!("inference: {e}"))?;
    indices
        .into_iter()
        .map(|i| {
            outputs[i]
                .try_extract_tensor::<f32>()
                .map(|(_, v)| v.to_vec())
                .map_err(|e| e.to_string())
        })
        .collect()
}
