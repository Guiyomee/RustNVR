//! TensorFlow Lite and the Google Coral (Edge TPU) runtime for RustNVR,
//! loaded at start: nothing is linked at build time, as for ONNX Runtime
//! (`rustnvr-ai`'s `ort_engine`).
//!
//! - `libtensorflowlite_c.so`, the C API of TensorFlow Lite 2.17.1 (the
//!   version `libedgetpu` 16.0TF2.17.1 is built against), looked for in
//!   `RUSTNVR_TFLITE_LIB`, `../lib/rustnvr/` next to the program,
//!   `/usr/local/lib/rustnvr/`, `/usr/lib/rustnvr/`, then by the system.
//! - `libedgetpu.so.1` (package `libedgetpu1-std` or `-max`), in
//!   `RUSTNVR_EDGETPU_LIB`, the same folders, then by the system
//!   (`/usr/lib/x86_64-linux-gnu/` for the Debian package).
//!
//! The Edge TPU delegate is made through the plugin entry point of
//! libedgetpu (`tflite_plugin_create_delegate`, what `load_delegate` of the
//! Python runtime calls, as Frigate and pycoral do), so its `device` option
//! means the same: `usb`, `usb:0`, `pci`, `pci:1`, or nothing for the first
//! Edge TPU found.
//!
//! This is the only crate of RustNVR with `unsafe` code: the calls into
//! these C libraries, each with its reason. Its API is safe.

use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW, Symbol};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// File name of the TensorFlow Lite C library.
pub const TFLITE: &str = "libtensorflowlite_c.so";
/// File name of the Edge TPU library.
pub const EDGETPU: &str = "libedgetpu.so.1";

// TfLiteType values (tensorflow/lite/core/c/c_api_types.h).
const TFLITE_FLOAT32: i32 = 1;
const TFLITE_UINT8: i32 = 3;
const TFLITE_INT8: i32 = 9;

/// `kTfLiteOk`.
const TFLITE_OK: i32 = 0;

/// `TfLiteQuantizationParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Quantization {
    scale: f32,
    zero_point: i32,
}

/// `struct edgetpu_device` of `edgetpu_c.h`.
#[repr(C)]
struct EdgeTpuDevice {
    /// 0: PCIe, 1: USB.
    kind: i32,
    path: *const c_char,
}

type Opaque = c_void;

/// The functions of the TensorFlow Lite C API used here.
struct TfLite {
    path: PathBuf,
    version: unsafe extern "C" fn() -> *const c_char,
    model_create_from_file: unsafe extern "C" fn(*const c_char) -> *mut Opaque,
    model_delete: unsafe extern "C" fn(*mut Opaque),
    options_create: unsafe extern "C" fn() -> *mut Opaque,
    options_delete: unsafe extern "C" fn(*mut Opaque),
    options_set_num_threads: unsafe extern "C" fn(*mut Opaque, i32),
    options_add_delegate: unsafe extern "C" fn(*mut Opaque, *mut Opaque),
    interpreter_create: unsafe extern "C" fn(*const Opaque, *const Opaque) -> *mut Opaque,
    interpreter_delete: unsafe extern "C" fn(*mut Opaque),
    allocate_tensors: unsafe extern "C" fn(*mut Opaque) -> i32,
    invoke: unsafe extern "C" fn(*mut Opaque) -> i32,
    input_count: unsafe extern "C" fn(*const Opaque) -> i32,
    input_tensor: unsafe extern "C" fn(*const Opaque, i32) -> *mut Opaque,
    output_count: unsafe extern "C" fn(*const Opaque) -> i32,
    output_tensor: unsafe extern "C" fn(*const Opaque, i32) -> *const Opaque,
    tensor_type: unsafe extern "C" fn(*const Opaque) -> i32,
    tensor_num_dims: unsafe extern "C" fn(*const Opaque) -> i32,
    tensor_dim: unsafe extern "C" fn(*const Opaque, i32) -> i32,
    tensor_byte_size: unsafe extern "C" fn(*const Opaque) -> usize,
    tensor_quantization: unsafe extern "C" fn(*const Opaque) -> Quantization,
    copy_from_buffer: unsafe extern "C" fn(*mut Opaque, *const c_void, usize) -> i32,
    copy_to_buffer: unsafe extern "C" fn(*const Opaque, *mut c_void, usize) -> i32,
    /// Kept loaded for the life of the process (the pointers above).
    _library: Library,
}

/// The plugin delegate entry point of libedgetpu.
type CreateDelegate = unsafe extern "C" fn(
    *mut *mut c_char,
    *mut *mut c_char,
    usize,
    Option<unsafe extern "C" fn(*const c_char)>,
) -> *mut Opaque;

/// The functions of libedgetpu used here.
struct EdgeTpu {
    path: PathBuf,
    create_delegate: CreateDelegate,
    destroy_delegate: unsafe extern "C" fn(*mut Opaque),
    list_devices: unsafe extern "C" fn(*mut usize) -> *mut EdgeTpuDevice,
    free_devices: unsafe extern "C" fn(*mut EdgeTpuDevice),
    version: Option<unsafe extern "C" fn() -> *const c_char>,
    _library: Library,
}

/// Copies symbol `name` of `library` out (the library stays loaded for the
/// life of the process, in a static).
///
/// # Safety
/// `T` must be the exact C signature of the symbol.
#[allow(unsafe_code)]
unsafe fn symbol<T: Copy>(library: &Library, path: &Path, name: &str) -> Result<T, String> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    // SAFETY: the caller gives the signature of the symbol.
    let found: Result<Symbol<T>, _> = unsafe { library.get(bytes.as_slice()) };
    found
        .map(|s| *s)
        .map_err(|e| format!("{}: no {name} ({})", path.display(), detail(&e)))
}

/// A loading error with its cause (`dlopen failed: libx.so: cannot open
/// shared object file…`).
fn detail(e: &libloading::Error) -> String {
    match std::error::Error::source(e) {
        Some(cause) => format!("{e}: {cause}"),
        None => e.to_string(),
    }
}

/// Opens the shared library at `path`.
#[allow(unsafe_code)]
fn open_library(path: &Path) -> Result<Library, String> {
    // SAFETY: loading a library runs its initializers; these are the
    // libraries of TensorFlow Lite and the Edge TPU, chosen by the
    // administrator (environment variables, RustNVR's own folders, the
    // system's).
    unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }
        .map_err(|e| format!("cannot load {}: {}", path.display(), detail(&e)))
}

/// Where a library is looked for: the variable `var` (a path), the folders
/// of RustNVR, then the name alone (found by the system loader).
fn candidates(var: &str, file: &str) -> Vec<PathBuf> {
    if let Some(chosen) = std::env::var_os(var).filter(|v| !v.is_empty()) {
        return vec![PathBuf::from(chosen)];
    }
    let next_to_program = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|bin| bin.join("../lib/rustnvr").join(file))
    });
    let mut out: Vec<PathBuf> = next_to_program
        .into_iter()
        .chain([
            Path::new("/usr/local/lib/rustnvr").join(file),
            Path::new("/usr/lib/rustnvr").join(file),
        ])
        .filter(|p| p.is_file())
        .collect();
    out.push(PathBuf::from(file));
    out
}

/// The first of `paths` that loads; the errors of all when none does.
fn first_library(paths: Vec<PathBuf>, what: &str) -> Result<(Library, PathBuf), String> {
    let mut errors = Vec::new();
    for path in paths {
        match open_library(&path) {
            Ok(library) => return Ok((library, path)),
            Err(e) => errors.push(e),
        }
    }
    Err(format!("{what} not found: {}", errors.join("; ")))
}

impl TfLite {
    #[allow(unsafe_code)]
    fn load() -> Result<Self, String> {
        let (library, path) = first_library(
            candidates("RUSTNVR_TFLITE_LIB", TFLITE),
            "TensorFlow Lite (libtensorflowlite_c.so)",
        )?;
        let l = &library;
        let p = path.as_path();
        // SAFETY: the signatures are those of tensorflow/lite/core/c/c_api.h
        // (TensorFlow Lite 2.x, stable C API).
        unsafe {
            Ok(Self {
                version: symbol(l, p, "TfLiteVersion")?,
                model_create_from_file: symbol(l, p, "TfLiteModelCreateFromFile")?,
                model_delete: symbol(l, p, "TfLiteModelDelete")?,
                options_create: symbol(l, p, "TfLiteInterpreterOptionsCreate")?,
                options_delete: symbol(l, p, "TfLiteInterpreterOptionsDelete")?,
                options_set_num_threads: symbol(l, p, "TfLiteInterpreterOptionsSetNumThreads")?,
                options_add_delegate: symbol(l, p, "TfLiteInterpreterOptionsAddDelegate")?,
                interpreter_create: symbol(l, p, "TfLiteInterpreterCreate")?,
                interpreter_delete: symbol(l, p, "TfLiteInterpreterDelete")?,
                allocate_tensors: symbol(l, p, "TfLiteInterpreterAllocateTensors")?,
                invoke: symbol(l, p, "TfLiteInterpreterInvoke")?,
                input_count: symbol(l, p, "TfLiteInterpreterGetInputTensorCount")?,
                input_tensor: symbol(l, p, "TfLiteInterpreterGetInputTensor")?,
                output_count: symbol(l, p, "TfLiteInterpreterGetOutputTensorCount")?,
                output_tensor: symbol(l, p, "TfLiteInterpreterGetOutputTensor")?,
                tensor_type: symbol(l, p, "TfLiteTensorType")?,
                tensor_num_dims: symbol(l, p, "TfLiteTensorNumDims")?,
                tensor_dim: symbol(l, p, "TfLiteTensorDim")?,
                tensor_byte_size: symbol(l, p, "TfLiteTensorByteSize")?,
                tensor_quantization: symbol(l, p, "TfLiteTensorQuantizationParams")?,
                copy_from_buffer: symbol(l, p, "TfLiteTensorCopyFromBuffer")?,
                copy_to_buffer: symbol(l, p, "TfLiteTensorCopyToBuffer")?,
                path,
                _library: library,
            })
        }
    }

    /// Version of TensorFlow Lite, e.g. `2.17.1`.
    #[allow(unsafe_code)]
    fn version(&self) -> String {
        // SAFETY: a static NUL-terminated string.
        unsafe { text((self.version)()) }.unwrap_or_default()
    }
}

impl EdgeTpu {
    #[allow(unsafe_code)]
    fn load() -> Result<Self, String> {
        let (library, path) = first_library(
            candidates("RUSTNVR_EDGETPU_LIB", EDGETPU),
            "Edge TPU runtime (libedgetpu.so.1, package libedgetpu1-max or -std)",
        )?;
        let l = &library;
        let p = path.as_path();
        // SAFETY: the signatures are those of libedgetpu (edgetpu_c.h and
        // its TensorFlow Lite plugin entry points).
        unsafe {
            Ok(Self {
                create_delegate: symbol(l, p, "tflite_plugin_create_delegate")?,
                destroy_delegate: symbol(l, p, "tflite_plugin_destroy_delegate")?,
                list_devices: symbol(l, p, "edgetpu_list_devices")?,
                free_devices: symbol(l, p, "edgetpu_free_devices")?,
                version: symbol(l, p, "edgetpu_version").ok(),
                path,
                _library: library,
            })
        }
    }

    #[allow(unsafe_code)]
    fn devices(&self) -> Vec<(Bus, String)> {
        let mut count = 0usize;
        // SAFETY: libedgetpu returns an array of `count` devices (or null),
        // read then freed by the matching function.
        unsafe {
            let list = (self.list_devices)(&raw mut count);
            if list.is_null() {
                return Vec::new();
            }
            let found = std::slice::from_raw_parts(list, count)
                .iter()
                .map(|d| {
                    let bus = if d.kind == 0 { Bus::Pci } else { Bus::Usb };
                    (bus, text(d.path).unwrap_or_default())
                })
                .collect();
            (self.free_devices)(list);
            found
        }
    }

    #[allow(unsafe_code)]
    fn version(&self) -> Option<String> {
        // SAFETY: a static NUL-terminated string.
        self.version.and_then(|v| unsafe { text(v()) })
    }
}

/// A C string, copied.
///
/// # Safety
/// `p` is null or a NUL-terminated string.
#[allow(unsafe_code)]
unsafe fn text(p: *const c_char) -> Option<String> {
    // SAFETY: as documented.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// The libraries, loaded once per process; `Err`: why they are not usable.
static TFLITE_LIB: OnceLock<Result<TfLite, String>> = OnceLock::new();
static EDGETPU_LIB: OnceLock<Result<EdgeTpu, String>> = OnceLock::new();

fn tflite() -> Result<&'static TfLite, String> {
    TFLITE_LIB
        .get_or_init(TfLite::load)
        .as_ref()
        .map_err(Clone::clone)
}

fn edgetpu() -> Result<&'static EdgeTpu, String> {
    EDGETPU_LIB
        .get_or_init(EdgeTpu::load)
        .as_ref()
        .map_err(Clone::clone)
}

/// TensorFlow Lite: the library loaded and its version; `Err`: why it
/// cannot be used.
pub fn tflite_library() -> Result<(PathBuf, String), String> {
    tflite().map(|t| (t.path.clone(), t.version()))
}

/// libedgetpu: the library loaded and its version, when it tells.
pub fn edgetpu_library() -> Result<(PathBuf, Option<String>), String> {
    edgetpu().map(|e| (e.path.clone(), e.version()))
}

/// Kind of Edge TPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    /// Coral USB Accelerator.
    Usb,
    /// Coral M.2 / Mini PCIe (`/dev/apex_N`, gasket driver).
    Pci,
}

/// The Edge TPUs libedgetpu sees: kind and path.
pub fn edgetpu_devices() -> Result<Vec<(Bus, String)>, String> {
    edgetpu().map(EdgeTpu::devices)
}

/// Errors reported by libedgetpu while making a delegate.
static DELEGATE_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[allow(unsafe_code)]
unsafe extern "C" fn report_error(message: *const c_char) {
    // SAFETY: libedgetpu passes a NUL-terminated message.
    if let Some(m) = unsafe { text(message) } {
        DELEGATE_ERRORS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(m);
    }
}

/// Makes the Edge TPU delegate for `device` (`None`: the first found).
#[allow(unsafe_code)]
fn make_delegate(edgetpu: &'static EdgeTpu, device: Option<&str>) -> Result<*mut Opaque, String> {
    let device = device
        .map(|d| CString::new(d).map_err(|e| e.to_string()))
        .transpose()?;
    let key = c"device".to_owned();
    let mut keys: Vec<*mut c_char> = Vec::new();
    let mut values: Vec<*mut c_char> = Vec::new();
    if let Some(device) = &device {
        keys.push(key.as_ptr().cast_mut());
        values.push(device.as_ptr().cast_mut());
    }
    let mut errors = DELEGATE_ERRORS.lock().unwrap_or_else(|e| e.into_inner());
    errors.clear();
    drop(errors);
    // SAFETY: `keys` and `values` hold `len` valid strings that outlive the
    // call; libedgetpu only reads them.
    let delegate = unsafe {
        (edgetpu.create_delegate)(
            keys.as_mut_ptr(),
            values.as_mut_ptr(),
            keys.len(),
            Some(report_error),
        )
    };
    if delegate.is_null() {
        let reported = DELEGATE_ERRORS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("; ");
        Err(reported)
    } else {
        Ok(delegate)
    }
}

/// What runs the model besides TensorFlow Lite's own processor kernels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delegate<'a> {
    /// The processor only.
    None,
    /// An Edge TPU: `usb`, `usb:0`, `pci`, `pci:0`; `None`: the first found.
    EdgeTpu(Option<&'a str>),
}

/// Why a model could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// A library is missing or unusable.
    Library(String),
    /// The Edge TPU delegate could not be made: the devices present, and
    /// what libedgetpu reported.
    Device {
        /// Edge TPUs present.
        present: Vec<(Bus, String)>,
        /// Messages of libedgetpu.
        reported: String,
    },
    /// The model file cannot be read.
    Model(String),
    /// TensorFlow Lite cannot prepare the model (an operation it does not
    /// have, such as the Edge TPU operation without the delegate).
    Prepare,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Library(e) => write!(f, "{e}"),
            Self::Device { present, reported } => {
                if present.is_empty() {
                    write!(f, "no Edge TPU found")?;
                } else {
                    let list: Vec<String> = present
                        .iter()
                        .map(|(bus, path)| {
                            format!("{} {path}", if *bus == Bus::Usb { "usb" } else { "pci" })
                        })
                        .collect();
                    write!(f, "cannot open the Edge TPU among {}", list.join(", "))?;
                }
                if !reported.is_empty() {
                    write!(f, " ({reported})")?;
                }
                Ok(())
            }
            Self::Model(e) => write!(f, "{e}"),
            Self::Prepare => write!(f, "TensorFlow Lite cannot prepare the model"),
        }
    }
}

/// Element type of a tensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    /// `float32`.
    F32,
    /// `uint8`.
    U8,
    /// `int8`.
    I8,
    /// Another type (its `TfLiteType` value).
    Other(i32),
}

impl Element {
    fn from_tflite(t: i32) -> Self {
        match t {
            TFLITE_FLOAT32 => Self::F32,
            TFLITE_UINT8 => Self::U8,
            TFLITE_INT8 => Self::I8,
            other => Self::Other(other),
        }
    }
}

/// A model ready to run: interpreter, delegate and model, freed together.
pub struct Interpreter {
    lib: &'static TfLite,
    model: *mut Opaque,
    options: *mut Opaque,
    interpreter: *mut Opaque,
    /// The Edge TPU delegate, with the library that made it.
    delegate: Option<(&'static EdgeTpu, *mut Opaque)>,
}

// SAFETY: an interpreter is used through `&mut self` only, by one thread at
// a time; TensorFlow Lite interpreters and the Edge TPU delegate may move
// between threads (pycoral and Frigate use them from worker threads).
#[allow(unsafe_code)]
unsafe impl Send for Interpreter {}

impl Drop for Interpreter {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: each pointer was made by these libraries and is freed
        // once, the interpreter before the delegate it uses and the model.
        unsafe {
            if !self.interpreter.is_null() {
                (self.lib.interpreter_delete)(self.interpreter);
            }
            if let Some((edgetpu, delegate)) = self.delegate {
                (edgetpu.destroy_delegate)(delegate);
            }
            if !self.options.is_null() {
                (self.lib.options_delete)(self.options);
            }
            if !self.model.is_null() {
                (self.lib.model_delete)(self.model);
            }
        }
    }
}

impl Interpreter {
    /// Opens `model` with `threads` processor threads and `delegate`.
    #[allow(unsafe_code)]
    pub fn open(model: &Path, delegate: Delegate<'_>, threads: usize) -> Result<Self, OpenError> {
        let lib = tflite().map_err(OpenError::Library)?;
        let path = CString::new(model.as_os_str().as_encoded_bytes())
            .map_err(|_| OpenError::Model(format!("bad model path {}", model.display())))?;
        let mut out = Interpreter {
            lib,
            model: std::ptr::null_mut(),
            options: std::ptr::null_mut(),
            interpreter: std::ptr::null_mut(),
            delegate: None,
        };
        // SAFETY: C API calls on objects made here and freed by `Drop`;
        // the delegate is made before the interpreter that uses it and
        // freed after it.
        unsafe {
            out.model = (lib.model_create_from_file)(path.as_ptr());
            if out.model.is_null() {
                return Err(OpenError::Model(format!(
                    "cannot read the model {} (not a TensorFlow Lite file?)",
                    model.display()
                )));
            }
            out.options = (lib.options_create)();
            (lib.options_set_num_threads)(
                out.options,
                i32::try_from(threads.clamp(1, 64)).unwrap_or(1),
            );
            if let Delegate::EdgeTpu(device) = delegate {
                let edgetpu = edgetpu().map_err(OpenError::Library)?;
                let made =
                    make_delegate(edgetpu, device).map_err(|reported| OpenError::Device {
                        present: edgetpu.devices(),
                        reported,
                    })?;
                out.delegate = Some((edgetpu, made));
                (lib.options_add_delegate)(out.options, made);
            }
            out.interpreter = (lib.interpreter_create)(out.model, out.options);
            if out.interpreter.is_null() || (lib.allocate_tensors)(out.interpreter) != TFLITE_OK {
                return Err(OpenError::Prepare);
            }
        }
        Ok(out)
    }

    /// Whether the model runs on an Edge TPU.
    pub fn on_edgetpu(&self) -> bool {
        self.delegate.is_some()
    }

    /// Number of inputs and outputs.
    #[allow(unsafe_code)]
    pub fn counts(&self) -> (usize, usize) {
        // SAFETY: the interpreter is live.
        unsafe {
            (
                usize::try_from((self.lib.input_count)(self.interpreter)).unwrap_or(0),
                usize::try_from((self.lib.output_count)(self.interpreter)).unwrap_or(0),
            )
        }
    }

    /// Shape and element type of input `index`.
    #[allow(unsafe_code)]
    pub fn input(&self, index: usize) -> Option<(Vec<usize>, Element)> {
        if index >= self.counts().0 {
            return None;
        }
        // SAFETY: the interpreter is live and `index` in range.
        unsafe {
            let tensor = (self.lib.input_tensor)(self.interpreter, index as i32);
            Some((
                self.dims(tensor),
                Element::from_tflite((self.lib.tensor_type)(tensor)),
            ))
        }
    }

    #[allow(unsafe_code)]
    fn dims(&self, tensor: *const Opaque) -> Vec<usize> {
        // SAFETY: `tensor` belongs to the live interpreter.
        unsafe {
            (0..(self.lib.tensor_num_dims)(tensor))
                .map(|i| usize::try_from((self.lib.tensor_dim)(tensor, i)).unwrap_or(0))
                .collect()
        }
    }

    /// Runs the model on `input` (the raw bytes of input 0, of its exact
    /// size): every output, as numbers (quantized outputs dequantized).
    #[allow(unsafe_code)]
    pub fn run(&mut self, input: &[u8]) -> Result<Vec<Vec<f32>>, String> {
        let lib = self.lib;
        let (inputs, outputs) = self.counts();
        if inputs == 0 {
            return Err("the model has no input".to_owned());
        }
        // SAFETY: the tensors belong to the live interpreter; every copy is
        // of the tensor's own byte size.
        unsafe {
            let tensor = (lib.input_tensor)(self.interpreter, 0);
            if (lib.tensor_byte_size)(tensor) != input.len() {
                return Err(format!(
                    "input of {} bytes for a tensor of {}",
                    input.len(),
                    (lib.tensor_byte_size)(tensor)
                ));
            }
            if (lib.copy_from_buffer)(tensor, input.as_ptr().cast(), input.len()) != TFLITE_OK {
                return Err("cannot fill the input of the model".to_owned());
            }
            if (lib.invoke)(self.interpreter) != TFLITE_OK {
                return Err("the inference failed".to_owned());
            }
            let mut out = Vec::with_capacity(outputs);
            for i in 0..outputs {
                let tensor = (lib.output_tensor)(self.interpreter, i as i32);
                let bytes = (lib.tensor_byte_size)(tensor);
                let values = match Element::from_tflite((lib.tensor_type)(tensor)) {
                    Element::F32 => {
                        let mut v = vec![0f32; bytes / 4];
                        if (lib.copy_to_buffer)(tensor, v.as_mut_ptr().cast(), v.len() * 4)
                            != TFLITE_OK
                        {
                            return Err("cannot read an output of the model".to_owned());
                        }
                        v
                    }
                    kind @ (Element::U8 | Element::I8) => {
                        let mut raw = vec![0u8; bytes];
                        if (lib.copy_to_buffer)(tensor, raw.as_mut_ptr().cast(), bytes) != TFLITE_OK
                        {
                            return Err("cannot read an output of the model".to_owned());
                        }
                        let q = (lib.tensor_quantization)(tensor);
                        raw.into_iter()
                            .map(|v| {
                                let v = if kind == Element::I8 {
                                    f32::from(v as i8)
                                } else {
                                    f32::from(v)
                                };
                                (v - q.zero_point as f32) * q.scale
                            })
                            .collect()
                    }
                    Element::Other(t) => return Err(format!("unsupported output type {t}")),
                };
                out.push(values);
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_library_is_explained() {
        let Err(err) = first_library(vec![PathBuf::from("/nonexistent/libx.so")], "X (libx.so)")
        else {
            panic!("loaded a library that does not exist");
        };
        assert!(err.starts_with("X (libx.so) not found"), "{err}");
    }

    #[test]
    fn device_errors_list_what_is_there() {
        let none = OpenError::Device {
            present: Vec::new(),
            reported: String::new(),
        };
        assert_eq!(none.to_string(), "no Edge TPU found");
        let busy = OpenError::Device {
            present: vec![(Bus::Usb, "/sys/bus/usb/devices/2-1".to_owned())],
            reported: "Failed to open device".to_owned(),
        };
        assert_eq!(
            busy.to_string(),
            "cannot open the Edge TPU among usb /sys/bus/usb/devices/2-1 (Failed to open device)"
        );
    }
}
