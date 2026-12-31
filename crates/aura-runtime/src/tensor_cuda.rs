//! The CUDA device of the `tensor` module.
//!
//! A tensor on this device is CUDA device memory Aura allocates and owns.
//! A plan becomes CUDA C (`tensor_codegen.rs`), which NVRTC compiles once
//! for each distinct plan, and `matmul` is a cuBLAS call on the same
//! memory. The three libraries, the driver, NVRTC and cuBLAS, are opened
//! with `dlopen` the first time a program asks for the device, so Aura
//! needs no CUDA toolkit to build and a program that never asks pays
//! nothing.

use super::tensor_codegen::{self, Action, Program, BLOCK_THREADS};
use super::Narrow;
use super::{Plan, Slot, Storage};
use crate::runtime_value::*;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::{Arc, Mutex, OnceLock};

type Status = c_int;
type DevicePointer = u64;

/// The functions Aura calls, by their exported names.
#[allow(non_snake_case)]
struct Api {
    cuInit: unsafe extern "C" fn(c_uint) -> Status,
    cuDeviceGetCount: unsafe extern "C" fn(*mut c_int) -> Status,
    cuDeviceGet: unsafe extern "C" fn(*mut c_int, c_int) -> Status,
    cuDevicePrimaryCtxRetain: unsafe extern "C" fn(*mut *mut c_void, c_int) -> Status,
    cuCtxSetCurrent: unsafe extern "C" fn(*mut c_void) -> Status,
    cuCtxSynchronize: unsafe extern "C" fn() -> Status,
    cuMemAlloc_v2: unsafe extern "C" fn(*mut DevicePointer, usize) -> Status,
    cuMemGetInfo_v2: unsafe extern "C" fn(*mut usize, *mut usize) -> Status,
    cuMemFree_v2: unsafe extern "C" fn(DevicePointer) -> Status,
    cuMemcpyHtoD_v2: unsafe extern "C" fn(DevicePointer, *const c_void, usize) -> Status,
    cuMemcpyDtoD_v2: unsafe extern "C" fn(DevicePointer, DevicePointer, usize) -> Status,
    cuMemsetD8_v2: unsafe extern "C" fn(DevicePointer, u8, usize) -> Status,
    cuMemcpyDtoH_v2: unsafe extern "C" fn(*mut c_void, DevicePointer, usize) -> Status,
    cuMemHostAlloc: unsafe extern "C" fn(*mut *mut c_void, usize, c_uint) -> Status,
    cuMemcpyHtoDAsync_v2:
        unsafe extern "C" fn(DevicePointer, *const c_void, usize, *mut c_void) -> Status,
    cuMemcpyDtoHAsync_v2:
        unsafe extern "C" fn(*mut c_void, DevicePointer, usize, *mut c_void) -> Status,
    cuEventCreate: unsafe extern "C" fn(*mut *mut c_void, c_uint) -> Status,
    cuEventRecord: unsafe extern "C" fn(*mut c_void, *mut c_void) -> Status,
    cuEventQuery: unsafe extern "C" fn(*mut c_void) -> Status,
    cuEventSynchronize: unsafe extern "C" fn(*mut c_void) -> Status,
    cuModuleLoadData: unsafe extern "C" fn(*mut *mut c_void, *const c_void) -> Status,
    cuModuleUnload: unsafe extern "C" fn(*mut c_void) -> Status,
    cuModuleGetFunction:
        unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const c_char) -> Status,
    #[allow(clippy::type_complexity)]
    cuLaunchKernel: unsafe extern "C" fn(
        *mut c_void,
        c_uint,
        c_uint,
        c_uint,
        c_uint,
        c_uint,
        c_uint,
        c_uint,
        *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> Status,
    nvrtcCreateProgram: unsafe extern "C" fn(
        *mut *mut c_void,
        *const c_char,
        *const c_char,
        c_int,
        *const *const c_char,
        *const *const c_char,
    ) -> Status,
    nvrtcCompileProgram: unsafe extern "C" fn(*mut c_void, c_int, *const *const c_char) -> Status,
    nvrtcGetPTXSize: unsafe extern "C" fn(*mut c_void, *mut usize) -> Status,
    nvrtcGetPTX: unsafe extern "C" fn(*mut c_void, *mut c_char) -> Status,
    nvrtcGetProgramLogSize: unsafe extern "C" fn(*mut c_void, *mut usize) -> Status,
    nvrtcGetProgramLog: unsafe extern "C" fn(*mut c_void, *mut c_char) -> Status,
    nvrtcDestroyProgram: unsafe extern "C" fn(*mut *mut c_void) -> Status,
    nvrtcVersion: unsafe extern "C" fn(*mut c_int, *mut c_int) -> Status,
    cublasCreate_v2: unsafe extern "C" fn(*mut *mut c_void) -> Status,
    #[allow(clippy::type_complexity)]
    cublasSgemm_v2: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        DevicePointer,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
    ) -> Status,
    #[allow(clippy::type_complexity)]
    cublasDgemm_v2: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f64,
        DevicePointer,
        c_int,
        DevicePointer,
        c_int,
        *const f64,
        DevicePointer,
        c_int,
    ) -> Status,
    #[allow(clippy::type_complexity)]
    cublasSgemmBatched: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        DevicePointer,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
    ) -> Status,
    #[allow(clippy::type_complexity)]
    cublasDgemmBatched: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f64,
        DevicePointer,
        c_int,
        DevicePointer,
        c_int,
        *const f64,
        DevicePointer,
        c_int,
        c_int,
    ) -> Status,
    #[allow(clippy::type_complexity)]
    cublasSgemmStridedBatched: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        i64,
        DevicePointer,
        c_int,
        i64,
        *const f32,
        DevicePointer,
        c_int,
        i64,
        c_int,
    ) -> Status,
    /// The 16-bit float products, which an old cuBLAS may lack. The one and
    /// the zero they take are half-precision bits.
    half: Option<HalfApi>,
    #[allow(clippy::type_complexity)]
    cublasDgemmStridedBatched: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f64,
        DevicePointer,
        c_int,
        i64,
        DevicePointer,
        c_int,
        i64,
        *const f64,
        DevicePointer,
        c_int,
        i64,
        c_int,
    ) -> Status,
    _libraries: [Library; 3],
}

/// An opened shared library closed automatically if loading fails partway.
#[path = "tensor_cuda_host.rs"]
mod tensor_cuda_host;
pub(crate) use tensor_cuda_host::start_reading;

struct Library(*mut c_void);

impl Drop for Library {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned handle returned by `dlopen`.
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }
}

/// cuBLAS's matrix products of `float16` elements. These are the calls
/// that take the type the terms are added in: `cublasHgemm` adds in half
/// precision, and its results drift from the CPU device's and from
/// other libraries' by several half-precision steps.
#[allow(non_snake_case)]
struct HalfApi {
    #[allow(clippy::type_complexity)]
    cublasGemmEx: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
        DevicePointer,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
        c_int,
        c_int,
    ) -> Status,
    #[allow(clippy::type_complexity)]
    cublasGemmBatchedEx: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
        DevicePointer,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
    ) -> Status,
    #[allow(clippy::type_complexity)]
    cublasGemmStridedBatchedEx: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
        i64,
        DevicePointer,
        c_int,
        c_int,
        i64,
        *const f32,
        DevicePointer,
        c_int,
        c_int,
        i64,
        c_int,
        c_int,
        c_int,
    ) -> Status,
}

/// `CUDA_R_16F`: the elements of a product are halves.
const HALF_TYPE: c_int = 2;
/// `CUDA_R_16BF`: the elements of a product are `bfloat16`.
const BRAIN_TYPE: c_int = 14;
/// `CUBLAS_COMPUTE_32F`: the terms of a product are added in `float32`,
/// so the scale factors are `float32` too.
const ADD_IN_SINGLE: c_int = 68;
/// `CUBLAS_GEMM_DEFAULT`.
const DEFAULT_ALGORITHM: c_int = -1;

/// Opens the first of `names` the loader finds using `RTLD_LOCAL`.
fn open(names: &[&str]) -> Option<Library> {
    names.iter().find_map(|name| {
        let name = CString::new(*name).ok()?;
        // SAFETY: `name` is a NUL-terminated path or library name.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!handle.is_null()).then_some(Library(handle))
    })
}

/// The address of `name` in `library`.
fn symbol(library: &Library, name: &str) -> Option<*mut c_void> {
    let name = CString::new(name).ok()?;
    // SAFETY: `library` is an open library and `name` is NUL-terminated.
    let address = unsafe { libc::dlsym(library.0, name.as_ptr()) };
    (!address.is_null()).then_some(address)
}

macro_rules! load {
    ($library:expr, $name:ident) => {{
        let address = symbol(&$library, stringify!($name))?;
        // SAFETY: the symbol is the CUDA function of this name, whose C
        // signature is the field's type.
        #[allow(clippy::missing_transmute_annotations)]
        unsafe {
            std::mem::transmute(address)
        }
    }};
}

const CUDA_LIBRARY_VERSIONS: &[&str] = &["", ".13", ".12", ".11.2", ".11"];

fn is_at_secure() -> bool {
    // SAFETY: `getauxval` with `AT_SECURE` has no preconditions on Linux.
    unsafe { libc::getauxval(libc::AT_SECURE) != 0 }
}

fn is_trusted_owned_dir(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    // SAFETY: `geteuid` has no preconditions.
    let euid = unsafe { libc::geteuid() };
    let Ok(link_meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if link_meta.file_type().is_symlink() {
        let uid = link_meta.uid();
        if uid != 0 && uid != euid {
            return false;
        }
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let uid = meta.uid();
    meta.is_dir() && (uid == 0 || uid == euid) && (meta.mode() & 0o022) == 0
}

/// Validates a CUDA toolkit root and returns its canonical `lib64` directory
/// when it is an absolute, traversal-free, non-group/world-writable directory
/// owned by root or the current user.
fn validated_cuda_lib_dir(root: &str) -> Option<std::path::PathBuf> {
    use std::path::{Component, Path};

    if root.is_empty() || root.contains('\0') {
        return None;
    }
    let path = Path::new(root);
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    if !is_trusted_owned_dir(path) {
        return None;
    }
    let lib64 = path.join("lib64");
    if !is_trusted_owned_dir(&lib64) {
        return None;
    }
    let canonical = std::fs::canonicalize(&lib64).ok()?;
    if !is_trusted_owned_dir(&canonical) {
        return None;
    }
    Some(canonical)
}

fn cuda_library_candidates(
    stem: &str,
    env_roots: &[Option<String>],
    at_secure: bool,
) -> Vec<String> {
    let mut names = Vec::new();
    for version in CUDA_LIBRARY_VERSIONS {
        names.push(format!("{stem}.so{version}"));
    }
    let env_iter = if at_secure {
        [].iter()
    } else {
        env_roots.iter()
    };
    for root in env_iter
        .flatten()
        .map(String::as_str)
        .chain(std::iter::once("/usr/local/cuda"))
    {
        if let Some(lib_dir) = validated_cuda_lib_dir(root) {
            for version in CUDA_LIBRARY_VERSIONS {
                names.push(format!("{}/{stem}.so{version}", lib_dir.display()));
            }
        }
    }
    names
}

impl HalfApi {
    fn load(cublas: &Library) -> Option<Self> {
        Some(Self {
            cublasGemmEx: load!(cublas, cublasGemmEx),
            cublasGemmBatchedEx: load!(cublas, cublasGemmBatchedEx),
            cublasGemmStridedBatchedEx: load!(cublas, cublasGemmStridedBatchedEx),
        })
    }
}

impl Api {
    fn load() -> Option<Self> {
        // The driver library that matches the kernel driver is the system
        // one. A toolkit can carry a newer copy that the driver refuses.
        let driver = open(&[
            "/usr/lib/x86_64-linux-gnu/libcuda.so.1",
            "/usr/lib/aarch64-linux-gnu/libcuda.so.1",
            "/usr/lib64/libcuda.so.1",
            "libcuda.so.1",
            "libcuda.so",
        ])?;
        let at_secure = is_at_secure();
        let env_roots = if at_secure {
            [None, None]
        } else {
            [
                std::env::var("CUDA_HOME").ok(),
                std::env::var("CUDA_PATH").ok(),
            ]
        };
        let open_library = |stem: &str| {
            let names = cuda_library_candidates(stem, &env_roots, at_secure);
            open(&names.iter().map(String::as_str).collect::<Vec<_>>())
        };
        let nvrtc = open_library("libnvrtc")?;
        let cublas = open_library("libcublas")?;
        Some(Self {
            cuInit: load!(driver, cuInit),
            cuDeviceGetCount: load!(driver, cuDeviceGetCount),
            cuDeviceGet: load!(driver, cuDeviceGet),
            cuDevicePrimaryCtxRetain: load!(driver, cuDevicePrimaryCtxRetain),
            cuCtxSetCurrent: load!(driver, cuCtxSetCurrent),
            cuCtxSynchronize: load!(driver, cuCtxSynchronize),
            cuMemAlloc_v2: load!(driver, cuMemAlloc_v2),
            cuMemGetInfo_v2: load!(driver, cuMemGetInfo_v2),
            cuMemFree_v2: load!(driver, cuMemFree_v2),
            cuMemcpyHtoD_v2: load!(driver, cuMemcpyHtoD_v2),
            cuMemcpyDtoD_v2: load!(driver, cuMemcpyDtoD_v2),
            cuMemsetD8_v2: load!(driver, cuMemsetD8_v2),
            cuMemcpyDtoH_v2: load!(driver, cuMemcpyDtoH_v2),
            cuMemHostAlloc: load!(driver, cuMemHostAlloc),
            cuMemcpyHtoDAsync_v2: load!(driver, cuMemcpyHtoDAsync_v2),
            cuMemcpyDtoHAsync_v2: load!(driver, cuMemcpyDtoHAsync_v2),
            cuEventCreate: load!(driver, cuEventCreate),
            cuEventRecord: load!(driver, cuEventRecord),
            cuEventQuery: load!(driver, cuEventQuery),
            cuEventSynchronize: load!(driver, cuEventSynchronize),
            cuModuleLoadData: load!(driver, cuModuleLoadData),
            cuModuleUnload: load!(driver, cuModuleUnload),
            cuModuleGetFunction: load!(driver, cuModuleGetFunction),
            cuLaunchKernel: load!(driver, cuLaunchKernel),
            nvrtcCreateProgram: load!(nvrtc, nvrtcCreateProgram),
            nvrtcCompileProgram: load!(nvrtc, nvrtcCompileProgram),
            nvrtcGetPTXSize: load!(nvrtc, nvrtcGetPTXSize),
            nvrtcGetPTX: load!(nvrtc, nvrtcGetPTX),
            nvrtcGetProgramLogSize: load!(nvrtc, nvrtcGetProgramLogSize),
            nvrtcGetProgramLog: load!(nvrtc, nvrtcGetProgramLog),
            nvrtcDestroyProgram: load!(nvrtc, nvrtcDestroyProgram),
            nvrtcVersion: load!(nvrtc, nvrtcVersion),
            cublasCreate_v2: load!(cublas, cublasCreate_v2),
            cublasSgemm_v2: load!(cublas, cublasSgemm_v2),
            cublasDgemm_v2: load!(cublas, cublasDgemm_v2),
            cublasSgemmBatched: load!(cublas, cublasSgemmBatched),
            cublasDgemmBatched: load!(cublas, cublasDgemmBatched),
            cublasSgemmStridedBatched: load!(cublas, cublasSgemmStridedBatched),
            cublasDgemmStridedBatched: load!(cublas, cublasDgemmStridedBatched),
            half: HalfApi::load(&cublas),
            _libraries: [driver, nvrtc, cublas],
        })
    }
}

/// Buffers no tensor holds any more, by size, for the next tensor of that
/// size.
#[derive(Default)]
struct Pool {
    free: HashMap<usize, Vec<DevicePointer>>,
    bytes: usize,
    /// Runs under way. While there is one, a dropped buffer is always
    /// kept: freeing device memory would wait for the kernels launched
    /// so far.
    running: usize,
}

impl Pool {
    /// Takes buffers out until at most `keep` bytes are left, and gives
    /// them to be freed.
    fn trim(&mut self, keep: usize) -> Vec<DevicePointer> {
        let mut freed = Vec::new();
        // The largest sizes go first: they are the least likely to be
        // asked for again.
        let mut sizes: Vec<usize> = self.free.keys().copied().collect();
        sizes.sort_unstable();
        while self.bytes > keep {
            let Some(&size) = sizes.last() else {
                break;
            };
            match self.free.get_mut(&size).and_then(Vec::pop) {
                Some(pointer) => {
                    self.bytes -= size;
                    freed.push(pointer);
                }
                None => {
                    self.free.remove(&size);
                    sizes.pop();
                }
            }
        }
        freed
    }
}

/// The least memory the pool may keep between runs.
const MIN_POOLED_BYTES: usize = 2 << 30;

/// The most memory the pool keeps between runs on a device with `total`
/// bytes: a quarter of it. A pass of a model then finds the buffers of
/// the pass before it, and the rest of the device stays free for other
/// programs.
fn pooled_bytes(total: usize) -> usize {
    (total / 4).max(MIN_POOLED_BYTES)
}

/// An owned CUDA driver module unloaded automatically on drop or eviction.
struct Module {
    handle: *mut c_void,
    unload: unsafe extern "C" fn(*mut c_void) -> Status,
}

// SAFETY: `CUmodule` handles are managed under the `compiled` mutex and
// unloaded only after synchronizing the CUDA context.
unsafe impl Send for Module {}

impl Drop for Module {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` is an owned module handle.
            unsafe {
                (self.unload)(self.handle);
            }
        }
    }
}

/// RAII guard for `Pool::running` so panics do not permanently disable trimming.
struct RunGuard<'a> {
    pool: &'a Mutex<Pool>,
    active: bool,
}

impl<'a> RunGuard<'a> {
    fn enter(pool: &'a Mutex<Pool>) -> Self {
        pool.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .running += 1;
        Self { pool, active: true }
    }

    fn finish(mut self, waits: bool, pooled: usize) -> Vec<DevicePointer> {
        self.active = false;
        let mut pool = self
            .pool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pool.running = pool.running.saturating_sub(1);
        if pool.running == 0 && waits {
            pool.trim(pooled)
        } else {
            Vec::new()
        }
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut pool = self
                .pool
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pool.running = pool.running.saturating_sub(1);
        }
    }
}

/// A compiled plan: the kernels by name and the actions that run them.
struct Compiled {
    _module: Module,
    program: Program,
    /// The kernel each action launches, or zero.
    launches: Vec<usize>,
    /// For each action, the buffers no later action reads and the run
    /// does not give back: the run lets go of them once the action is
    /// launched, so a later action can use their memory.
    finished: Vec<Vec<usize>>,
}

struct Runtime {
    api: Api,
    context: *mut c_void,
    cublas: *mut c_void,
    /// The NVRTC version, part of the name of a cached kernel.
    compiler: (c_int, c_int),
    pool: Mutex<Pool>,
    /// Held for a whole run: the cuBLAS handle serves one thread at a
    /// time.
    compiled: Mutex<HashMap<Plan, Compiled>>,
    /// The small host leaves of earlier runs on the device, by their
    /// staged bytes.
    constants: Mutex<HashMap<Vec<u8>, Arc<Buffer>>>,
    /// The most bytes the pool keeps between runs.
    pooled: usize,
    /// Host memory for copies the program does not wait for.
    blocks: tensor_cuda_host::Blocks,
}

// SAFETY: the driver API and the context may be used from any thread, and
// the cuBLAS handle is used only under the `compiled` lock.
unsafe impl Send for Runtime {}
// SAFETY: as above.
unsafe impl Sync for Runtime {}

fn cuda_error(message: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::coded("AU4007", format!("the cuda device {message}"))
}

fn check(status: Status, what: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(cuda_error(format!("could not {what} (status {status})")))
    }
}

impl Runtime {
    fn start() -> Option<Self> {
        let api = Api::load()?;
        let mut count = 0;
        let mut device = 0;
        let mut context = std::ptr::null_mut();
        let mut cublas = std::ptr::null_mut();
        // SAFETY: each call follows the driver API: initialize, pick the
        // first device, and take its primary context, which cuBLAS shares.
        unsafe {
            if (api.cuInit)(0) != 0
                || (api.cuDeviceGetCount)(&mut count) != 0
                || count < 1
                || (api.cuDeviceGet)(&mut device, 0) != 0
                || (api.cuDevicePrimaryCtxRetain)(&mut context, device) != 0
                || (api.cuCtxSetCurrent)(context) != 0
                || (api.cublasCreate_v2)(&mut cublas) != 0
            {
                return None;
            }
        }
        let mut compiler = (0, 0);
        // SAFETY: both pointers are to live integers.
        if unsafe { (api.nvrtcVersion)(&mut compiler.0, &mut compiler.1) } != 0 {
            return None;
        }
        let (mut free, mut total) = (0_usize, 0_usize);
        // SAFETY: both pointers are to live integers, and the context is
        // current. A failed call leaves the total at zero.
        unsafe { (api.cuMemGetInfo_v2)(&mut free, &mut total) };
        Some(Self {
            pooled: pooled_bytes(total),
            api,
            context,
            cublas,
            compiler,
            pool: Mutex::default(),
            compiled: Mutex::default(),
            constants: Mutex::default(),
            blocks: tensor_cuda_host::Blocks::default(),
        })
    }

    /// Makes the context current on the calling thread. Every entry does
    /// this first, because a context is current for one thread.
    fn enter(&self) -> Result<()> {
        // SAFETY: `context` is the retained primary context.
        check(
            unsafe { (self.api.cuCtxSetCurrent)(self.context) },
            "use its context",
        )
    }

    fn pool(&self) -> std::sync::MutexGuard<'_, Pool> {
        self.pool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The element type of a matrix product.
#[derive(Clone, Copy)]
enum Element {
    Narrow(Narrow),
    Single,
    Double,
}

/// The cuBLAS code of a 16-bit float element.
const fn narrow_type(narrow: Narrow) -> c_int {
    match narrow {
        Narrow::Half => HALF_TYPE,
        Narrow::Brain => BRAIN_TYPE,
    }
}

impl Element {
    const fn bytes(self) -> usize {
        match self {
            Self::Narrow(_) => 2,
            Self::Single => 4,
            Self::Double => 8,
        }
    }
}

/// One cuBLAS product: the elements, the operations on the first and the
/// second matrix, and the rows of the result, its columns and the inner
/// dimension, all as cuBLAS counts them.
#[derive(Clone, Copy)]
struct Product {
    kind: Element,
    ops: (c_int, c_int),
    sizes: (c_int, c_int, c_int),
}

impl Runtime {
    fn half(&self) -> Result<&HalfApi> {
        self.api
            .half
            .as_ref()
            .ok_or_else(|| cuda_error("has a cuBLAS with no 16-bit float matrix products"))
    }

    /// One product of the matrices at `a` and `b` into `c`. Each is an
    /// address and how far apart its columns are.
    ///
    /// # Safety
    ///
    /// Each address must hold a whole matrix of the product's sizes.
    unsafe fn gemm(
        &self,
        product: Product,
        a: (DevicePointer, c_int),
        b: (DevicePointer, c_int),
        c: (DevicePointer, c_int),
    ) -> Result<Status> {
        let (api, handle) = (&self.api, self.cublas);
        let ((ta, tb), (m, n, k)) = (product.ops, product.sizes);
        // SAFETY: the caller upholds the sizes of the three matrices.
        Ok(unsafe {
            match product.kind {
                Element::Narrow(narrow) => (self.half()?.cublasGemmEx)(
                    handle,
                    ta,
                    tb,
                    m,
                    n,
                    k,
                    &1.0,
                    a.0,
                    narrow_type(narrow),
                    a.1,
                    b.0,
                    narrow_type(narrow),
                    b.1,
                    &0.0,
                    c.0,
                    narrow_type(narrow),
                    c.1,
                    ADD_IN_SINGLE,
                    DEFAULT_ALGORITHM,
                ),
                Element::Single => (api.cublasSgemm_v2)(
                    handle, ta, tb, m, n, k, &1.0, a.0, a.1, b.0, b.1, &0.0, c.0, c.1,
                ),
                Element::Double => (api.cublasDgemm_v2)(
                    handle, ta, tb, m, n, k, &1.0, a.0, a.1, b.0, b.1, &0.0, c.0, c.1,
                ),
            }
        })
    }

    /// `count` products of the matrices whose addresses the tables at
    /// `a`, `b` and `c` hold.
    ///
    /// # Safety
    ///
    /// Each table must hold `count` addresses of whole matrices.
    unsafe fn gemm_batched(
        &self,
        product: Product,
        a: (DevicePointer, c_int),
        b: (DevicePointer, c_int),
        c: (DevicePointer, c_int),
        count: c_int,
    ) -> Result<Status> {
        let (api, handle) = (&self.api, self.cublas);
        let ((ta, tb), (m, n, k)) = (product.ops, product.sizes);
        // SAFETY: the caller upholds the tables and the matrices.
        Ok(unsafe {
            match product.kind {
                Element::Narrow(narrow) => (self.half()?.cublasGemmBatchedEx)(
                    handle,
                    ta,
                    tb,
                    m,
                    n,
                    k,
                    &1.0,
                    a.0,
                    narrow_type(narrow),
                    a.1,
                    b.0,
                    narrow_type(narrow),
                    b.1,
                    &0.0,
                    c.0,
                    narrow_type(narrow),
                    c.1,
                    count,
                    ADD_IN_SINGLE,
                    DEFAULT_ALGORITHM,
                ),
                Element::Single => (api.cublasSgemmBatched)(
                    handle, ta, tb, m, n, k, &1.0, a.0, a.1, b.0, b.1, &0.0, c.0, c.1, count,
                ),
                Element::Double => (api.cublasDgemmBatched)(
                    handle, ta, tb, m, n, k, &1.0, a.0, a.1, b.0, b.1, &0.0, c.0, c.1, count,
                ),
            }
        })
    }

    /// `count` products of matrices one after another. Each of `a`, `b`
    /// and `c` is an address, how far apart its columns are, and the
    /// elements from one matrix to the next.
    ///
    /// # Safety
    ///
    /// Each address must hold `count` whole matrices spaced by its step.
    unsafe fn gemm_strided(
        &self,
        product: Product,
        a: (DevicePointer, c_int, i64),
        b: (DevicePointer, c_int, i64),
        c: (DevicePointer, c_int, i64),
        count: c_int,
    ) -> Result<Status> {
        let (api, handle) = (&self.api, self.cublas);
        let ((ta, tb), (m, n, k)) = (product.ops, product.sizes);
        // SAFETY: the caller upholds the sizes and the spacing.
        Ok(unsafe {
            match product.kind {
                Element::Narrow(narrow) => (self.half()?.cublasGemmStridedBatchedEx)(
                    handle,
                    ta,
                    tb,
                    m,
                    n,
                    k,
                    &1.0,
                    a.0,
                    narrow_type(narrow),
                    a.1,
                    a.2,
                    b.0,
                    narrow_type(narrow),
                    b.1,
                    b.2,
                    &0.0,
                    c.0,
                    narrow_type(narrow),
                    c.1,
                    c.2,
                    count,
                    ADD_IN_SINGLE,
                    DEFAULT_ALGORITHM,
                ),
                Element::Single => (api.cublasSgemmStridedBatched)(
                    handle, ta, tb, m, n, k, &1.0, a.0, a.1, a.2, b.0, b.1, b.2, &0.0, c.0, c.1,
                    c.2, count,
                ),
                Element::Double => (api.cublasDgemmStridedBatched)(
                    handle, ta, tb, m, n, k, &1.0, a.0, a.1, a.2, b.0, b.1, b.2, &0.0, c.0, c.1,
                    c.2, count,
                ),
            }
        })
    }
}

static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();

fn runtime() -> Option<&'static Runtime> {
    RUNTIME.get_or_init(Runtime::start).as_ref()
}

fn started() -> Result<&'static Runtime> {
    runtime().ok_or_else(|| cuda_error("is not available on this machine"))
}

/// Whether this machine has an NVIDIA GPU with a driver, NVRTC and cuBLAS.
pub(crate) fn is_available() -> bool {
    runtime().is_some()
}

/// The elements of an Array as bytes.
fn storage_bytes(storage: &ArrayStorage) -> &[u8] {
    fn bytes_of<T>(values: &[T]) -> &[u8] {
        // SAFETY: the element types are plain numbers and `bool`, which
        // have no padding.
        unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), std::mem::size_of_val(values)) }
    }
    match storage {
        ArrayStorage::Int32(values) => bytes_of::<i32>(values),
        ArrayStorage::Int64(values) => bytes_of::<i64>(values),
        ArrayStorage::Float32(values) => bytes_of::<f32>(values),
        ArrayStorage::Float64(values) => bytes_of::<f64>(values),
        ArrayStorage::Bool(values) => bytes_of::<bool>(values),
    }
}

use super::tensor_host::SMALL_LEAF_BYTES as MAX_STAGED_LEAF_BYTES;

/// CUDA device memory.
pub(crate) struct Buffer {
    pointer: DevicePointer,
    bytes: usize,
    /// The buffer this one is a part of, which owns the memory.
    part_of: Option<Arc<Buffer>>,
    /// A copy of the elements on its way to host memory.
    leaving: Mutex<Option<tensor_cuda_host::Leaving>>,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // A buffer exists only after the runtime started. Reading the
        // started runtime, and not starting one, keeps the code that
        // loads the CUDA libraries out of a program that makes no tensor:
        // every program can drop a value, and a value can hold a tensor.
        let Some(runtime) = RUNTIME.get().and_then(Option::as_ref) else {
            return;
        };
        if let Some(leaving) = self.leaving().take() {
            tensor_cuda_host::forget(runtime, leaving);
        }
        if self.part_of.is_some() {
            return;
        }
        // The pool keeps every dropped buffer. Freeing one here would
        // wait for the kernels launched so far, in the middle of the
        // program. The run the program next waits for trims the pool.
        let mut pool = runtime.pool();
        pool.bytes = pool.bytes.saturating_add(self.bytes);
        pool.free.entry(self.bytes).or_default().push(self.pointer);
    }
}

impl Buffer {
    fn leaving(&self) -> std::sync::MutexGuard<'_, Option<tensor_cuda_host::Leaving>> {
        self.leaving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A buffer of `bytes` bytes whose contents are not set.
    fn new(bytes: usize) -> Result<Self> {
        let runtime = started()?;
        let pooled = {
            let mut pool = runtime.pool();
            let pointer = pool.free.get_mut(&bytes).and_then(Vec::pop);
            if pointer.is_some() {
                pool.bytes -= bytes;
            }
            pointer
        };
        if let Some(pointer) = pooled {
            return Ok(Self {
                pointer,
                bytes,
                part_of: None,
                leaving: Mutex::default(),
            });
        }
        runtime.enter()?;
        let mut pointer = 0;
        // SAFETY: `pointer` receives the allocation.
        let mut status = unsafe { (runtime.api.cuMemAlloc_v2)(&mut pointer, bytes) };
        if status != 0 {
            // The pool may hold the memory this buffer needs.
            let freed = runtime.pool().trim(0);
            for pointer in freed {
                // SAFETY: the pool owned the allocation, and freeing waits
                // for any kernel still using it.
                unsafe { (runtime.api.cuMemFree_v2)(pointer) };
            }
            // SAFETY: `pointer` receives the allocation.
            status = unsafe { (runtime.api.cuMemAlloc_v2)(&mut pointer, bytes) };
        }
        check(status, &format!("allocate {bytes} bytes"))?;
        Ok(Self {
            pointer,
            bytes,
            part_of: None,
            leaving: Mutex::default(),
        })
    }

    /// A buffer holding the elements of a non-empty Array in row-major
    /// order.
    pub(crate) fn from_array(elements: &ArrayValue) -> Result<Self> {
        let storage = elements.elements()?;
        Self::from_bytes(storage_bytes(&storage))
    }

    /// A buffer holding the elements of a non-empty `float32` Array as
    /// 16-bit floats: the memory of a `float16` or `bfloat16` tensor.
    pub(crate) fn from_narrow_array(elements: &ArrayValue, narrow: Narrow) -> Result<Self> {
        Self::from_bytes(&super::tensor_kernels::narrow_bytes(elements, narrow)?)
    }

    /// A `float32` Array holding the buffer's 16-bit float elements.
    pub(crate) fn to_narrow_array(&self, shape: &[usize], narrow: Narrow) -> Result<ArrayValue> {
        let runtime = started()?;
        let len = checked_array_element_count(shape)?;
        if len.checked_mul(2) != Some(self.bytes) {
            return Err(cuda_error(
                "received a buffer whose size does not match its shape",
            ));
        }
        runtime.enter()?;
        let mut bytes = vec![0_u8; self.bytes];
        // SAFETY: `bytes` has room for the buffer's bytes.
        unsafe { tensor_cuda_host::receive(runtime, self, bytes.as_mut_ptr().cast()) }?;
        super::tensor_kernels::from_narrow_bytes(shape, &bytes, narrow)
    }

    /// A buffer holding `bytes`.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let runtime = started()?;
        let buffer = Self::new(bytes.len())?;
        runtime.enter()?;
        if bytes.len() <= tensor_cuda_host::MOST_BYTES {
            tensor_cuda_host::send(runtime, &buffer, bytes)?;
            return Ok(buffer);
        }
        // SAFETY: the buffer holds `bytes.len()` bytes.
        let status = unsafe {
            (runtime.api.cuMemcpyHtoD_v2)(buffer.pointer, bytes.as_ptr().cast(), bytes.len())
        };
        check(status, "copy elements to the device")?;
        Ok(buffer)
    }

    /// The `bytes` bytes of `whole` that start `offset` bytes in.
    fn part(whole: &Arc<Buffer>, offset: usize, bytes: usize) -> Self {
        Self {
            pointer: whole.pointer + offset as DevicePointer,
            bytes,
            part_of: Some(Arc::clone(whole)),
            leaving: Mutex::default(),
        }
    }

    /// An Array holding a copy of the buffer's elements.
    pub(crate) fn to_array(&self, dtype: ArrayDType, shape: &[usize]) -> Result<ArrayValue> {
        let runtime = started()?;
        let (len, expected_bytes) = super::checked_tensor_byte_len(shape, dtype)?;
        if expected_bytes != self.bytes {
            return Err(cuda_error(
                "received a buffer whose size does not match its shape",
            ));
        }
        runtime.enter()?;
        fn read<T: Copy + Default>(
            runtime: &Runtime,
            buffer: &Buffer,
            len: usize,
        ) -> Result<Box<[T]>> {
            let mut values = try_array_buffer(len, "CUDA tensor read")?;
            values.resize(len, T::default());
            // SAFETY: the buffer's bytes are `len` elements
            // of `T`, and `values` has room for them.
            unsafe { tensor_cuda_host::receive(runtime, buffer, values.as_mut_ptr().cast()) }?;
            Ok(values.into_boxed_slice())
        }
        let storage = match dtype {
            ArrayDType::Int32 => ArrayStorage::Int32(read::<i32>(runtime, self, len)?.into()),
            ArrayDType::Int64 => ArrayStorage::Int64(read::<i64>(runtime, self, len)?.into()),
            ArrayDType::Float32 => ArrayStorage::Float32(read::<f32>(runtime, self, len)?.into()),
            ArrayDType::Float64 => ArrayStorage::Float64(read::<f64>(runtime, self, len)?.into()),
            ArrayDType::Bool => {
                let flags: Box<[bool]> = read::<u8>(runtime, self, len)?
                    .iter()
                    .map(|&byte| byte != 0)
                    .collect();
                ArrayStorage::Bool(flags.into())
            }
        };
        ArrayValue::new(shape.into(), storage)
    }
}

/// The file that keeps the compiled form of `source` between runs of a
/// program: `cuda-kernels` under `AURA_CACHE_DIR` when it is set, else
/// under `~/.cache/aura`. The name is a hash of the source and of the
/// compiler version, so a new compiler or a changed kernel is a new file.
fn kernel_cache_file(source: &str, compiler: (c_int, c_int)) -> Option<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    let root = match std::env::var_os("AURA_CACHE_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::path::PathBuf::from(std::env::var_os("HOME").filter(|home| !home.is_empty())?)
            .join(".cache")
            .join("aura"),
    };
    let mut hash = Sha256::new();
    hash.update(format!(
        "nvrtc {}.{} {COMPILE_OPTION}{}\n",
        compiler.0,
        compiler.1,
        if soft_half() { SOFT_HALF_OPTION } else { "" }
    ));
    hash.update(source);
    let name: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Some(root.join("cuda-kernels").join(format!("{name}.ptx")))
}

/// Maximum size of a cached PTX text image loaded into CUDA.
const MAX_KERNEL_IMAGE_BYTES: usize = 64 << 20;

/// Checks that `image` is a size-bounded, printable-ASCII PTX text buffer
/// ending in a single NUL byte and beginning with a `.version` directive
/// (after optional whitespace and PTX comments).
fn is_valid_ptx_image(image: &[u8]) -> bool {
    if image.len() < 2 || image.len() > MAX_KERNEL_IMAGE_BYTES || image.last() != Some(&0) {
        return false;
    }
    let body = &image[..image.len() - 1];
    if !body
        .iter()
        .all(|&byte| matches!(byte, b'\t' | b'\n' | b'\r' | 0x20..=0x7E))
    {
        return false;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        if let Some(after) = rest.strip_prefix("//") {
            match after.find('\n') {
                Some(end) => rest = &after[end + 1..],
                None => return false,
            }
        } else if let Some(after) = rest.strip_prefix("/*") {
            match after.find("*/") {
                Some(end) => rest = &after[end + 2..],
                None => return false,
            }
        } else {
            break;
        }
    }
    rest.strip_prefix(".version")
        .is_some_and(|after| after.starts_with([' ', '\t']))
}

/// Opens `directory` without following symlinks and verifies that it is a
/// private (`0700`) directory owned by the current effective user.
fn open_verified_cache_dir(directory: &std::path::Path) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    let path = CString::new(directory.as_os_str().as_bytes()).ok()?;
    // SAFETY: `path` is NUL-terminated; flags require a real directory and do
    // not follow symlinks.
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: `fd` is a newly opened owned descriptor.
    let dir = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` is open and `stat` is valid writable storage.
    if unsafe { libc::fstat(dir.as_raw_fd(), &mut stat) } != 0 {
        return None;
    }
    // SAFETY: `geteuid` has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR
        || stat.st_uid != euid
        || (stat.st_mode & 0o077) != 0
    {
        return None;
    }
    Some(dir)
}

/// Ensures `directory` exists with `0700` permissions and is owned by the
/// current effective user without following symlinks.
fn ensure_private_cache_dir(directory: &std::path::Path) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(directory).ok()?;
    let path = CString::new(directory.as_os_str().as_bytes()).ok()?;
    // SAFETY: `path` is NUL-terminated; flags require a real directory and do
    // not follow symlinks.
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: `fd` is a newly opened owned descriptor.
    let dir = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` is open and `stat` is valid writable storage.
    if unsafe { libc::fstat(dir.as_raw_fd(), &mut stat) } != 0 {
        return None;
    }
    // SAFETY: `geteuid` has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR
        || stat.st_uid != euid
        || (stat.st_mode & 0o022) != 0
    {
        return None;
    }
    if (stat.st_mode & 0o077) != 0 {
        // SAFETY: `dir` is an owned, non-group/world-writable directory fd.
        if unsafe { libc::fchmod(dir.as_raw_fd(), 0o700) } != 0 {
            return None;
        }
    }
    Some(dir)
}

/// Reads a cached PTX file only if its parent directory and file pass
/// ownership, permission, symlink, size, and PTX-text checks.
fn read_cached_kernel_image(file: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let directory = file.parent()?;
    let file_name = file.file_name()?;
    let dir = open_verified_cache_dir(directory)?;
    let name = CString::new(file_name.as_bytes()).ok()?;
    // SAFETY: `dir` is an open directory fd and `name` is a NUL-terminated
    // filename; `O_NOFOLLOW | O_NONBLOCK` avoids symlink and FIFO hazards.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: `fd` is a newly opened owned descriptor.
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `file` is open and `stat` is valid writable storage.
    if unsafe { libc::fstat(file.as_raw_fd(), &mut stat) } != 0 {
        return None;
    }
    // SAFETY: `geteuid` has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFREG
        || stat.st_uid != euid
        || (stat.st_mode & 0o022) != 0
        || stat.st_size < 2
        || stat.st_size as u64 > MAX_KERNEL_IMAGE_BYTES as u64
    {
        return None;
    }
    let expected = stat.st_size as usize;
    let mut image = Vec::new();
    image.try_reserve_exact(expected).ok()?;
    let limit = (MAX_KERNEL_IMAGE_BYTES as u64) + 1;
    file.take(limit).read_to_end(&mut image).ok()?;
    if image.len() > MAX_KERNEL_IMAGE_BYTES || !is_valid_ptx_image(&image) {
        return None;
    }
    Some(image)
}

fn random_hex_suffix() -> Option<String> {
    let mut bytes = [0_u8; 16];
    getrandom::getrandom(&mut bytes).ok()?;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    Some(out)
}

/// Keeps `image` in `file`. The cache only saves time, so a failure to
/// write it is not an error. The image is written to a private temporary
/// file in the verified cache directory and renamed atomically.
fn keep_kernel_image(file: &std::path::Path, image: &[u8]) {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let (Some(directory), Some(file_name)) = (file.parent(), file.file_name()) else {
        return;
    };
    let Some(dir) = ensure_private_cache_dir(directory) else {
        return;
    };
    let Ok(target_name) = CString::new(file_name.as_bytes()) else {
        return;
    };
    let mut created = None;
    for _ in 0..16 {
        let Some(suffix) = random_hex_suffix() else {
            return;
        };
        let Ok(temp_name) = CString::new(format!(".{suffix}.partial")) else {
            return;
        };
        // SAFETY: `dir` is a verified directory fd and `temp_name` is a single
        // NUL-terminated filename; `O_CREAT | O_EXCL | O_NOFOLLOW` guarantees a
        // fresh regular file with mode 0600.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                temp_name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd >= 0 {
            // SAFETY: `fd` is a newly created owned descriptor.
            let handle = unsafe { std::fs::File::from_raw_fd(fd) };
            created = Some((temp_name, handle));
            break;
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST) {
            return;
        }
    }
    let Some((temp_name, mut handle)) = created else {
        return;
    };
    let write_ok = handle
        .write_all(image)
        .and_then(|()| handle.flush())
        .is_ok();
    drop(handle);
    if !write_ok {
        // SAFETY: `dir` is open and `temp_name` is NUL-terminated.
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), temp_name.as_ptr(), 0);
        }
        return;
    }
    // SAFETY: `dir` is open and both names are NUL-terminated entries in `dir`.
    let renamed = unsafe {
        libc::renameat(
            dir.as_raw_fd(),
            temp_name.as_ptr(),
            dir.as_raw_fd(),
            target_name.as_ptr(),
        )
    };
    if renamed != 0 {
        // SAFETY: `dir` is open and `temp_name` is NUL-terminated.
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), temp_name.as_ptr(), 0);
        }
    }
}

/// A fused multiply-add would round differently from the CPU device,
/// whose `a * b + c` rounds twice.
const COMPILE_OPTION: &str = "--fmad=false";

/// Asks the kernels of a `float16` plan to convert in C, in place of the
/// GPU's own instructions. `AURA_TENSOR_SOFT_HALF=1` turns it on, for a
/// compiler that does not take the instructions.
const SOFT_HALF_OPTION: &str = "-DAURA_SOFT_HALF";

fn soft_half() -> bool {
    static SOFT: OnceLock<bool> = OnceLock::new();
    *SOFT.get_or_init(|| {
        std::env::var("AURA_TENSOR_SOFT_HALF").is_ok_and(|value| !value.is_empty() && value != "0")
    })
}

impl Compiled {
    /// The PTX image NVRTC compiles `source` to.
    fn compile(runtime: &Runtime, source: &str) -> Result<Vec<u8>> {
        let source =
            CString::new(source).map_err(|_| cuda_error("made a kernel source with a NUL byte"))?;
        let api = &runtime.api;
        let mut handle = std::ptr::null_mut();
        // SAFETY: `source` and the name are NUL-terminated and there are
        // no headers.
        let status = unsafe {
            (api.nvrtcCreateProgram)(
                &mut handle,
                source.as_ptr(),
                c"aura_plan.cu".as_ptr(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        check(status, "start a kernel compile")?;
        let option = CString::new(COMPILE_OPTION).expect("the option has no NUL byte");
        let soft = CString::new(SOFT_HALF_OPTION).expect("the option has no NUL byte");
        let options = [option.as_ptr(), soft.as_ptr()];
        let count = if soft_half() { 2 } else { 1 };
        // SAFETY: `handle` is the program just created, and `options`
        // holds `count` NUL-terminated strings at least.
        let status = unsafe { (api.nvrtcCompileProgram)(handle, count, options.as_ptr()) };
        let image = if status == 0 {
            read_nvrtc_ptx(handle, api.nvrtcGetPTXSize, api.nvrtcGetPTX)
        } else {
            let log = read_nvrtc_log(handle, api.nvrtcGetProgramLogSize, api.nvrtcGetProgramLog);
            Err(cuda_error(format!(
                "could not compile a kernel (status {status}): {log}"
            )))
        };
        // SAFETY: `handle` is a live program.
        let destroy_status = unsafe { (api.nvrtcDestroyProgram)(&mut handle) };
        let image = image?;
        check(destroy_status, "finish a kernel compile")?;
        Ok(image)
    }

    /// The loaded module of a PTX `image`, or `None` when the driver does
    /// not take it.
    fn load(runtime: &Runtime, image: &[u8]) -> Option<Module> {
        if !is_valid_ptx_image(image) {
            return None;
        }
        let mut module = std::ptr::null_mut();
        // SAFETY: `image` is verified printable ASCII PTX ending in a single
        // NUL byte.
        let status = unsafe { (runtime.api.cuModuleLoadData)(&mut module, image.as_ptr().cast()) };
        (status == 0 && !module.is_null()).then_some(Module {
            handle: module,
            unload: runtime.api.cuModuleUnload,
        })
    }

    fn new(runtime: &Runtime, plan: &Plan) -> Result<Self> {
        let program = tensor_codegen::generate(plan)?;
        let api = &runtime.api;
        // A kernel compiled by an earlier run of any program is read from
        // the cache. A file the driver does not take is compiled again.
        let file = kernel_cache_file(&program.source, runtime.compiler);
        let kept = file
            .as_deref()
            .and_then(read_cached_kernel_image)
            .and_then(|image| Self::load(runtime, &image));
        let module = match kept {
            Some(module) => module,
            None => {
                let image = Self::compile(runtime, &program.source)?;
                let module = Self::load(runtime, &image)
                    .ok_or_else(|| cuda_error("could not load a compiled kernel"))?;
                if let Some(file) = &file {
                    keep_kernel_image(file, &image);
                }
                module
            }
        };
        let mut functions: HashMap<&str, usize> = HashMap::new();
        let mut launches = Vec::with_capacity(program.actions.len());
        for action in &program.actions {
            let name = match action {
                Action::Kernel { name, .. } => Some(name.as_str()),
                Action::Matmul { .. } if action.is_tabled() => {
                    Some(tensor_codegen::ADDRESSES_KERNEL)
                }
                _ => None,
            };
            let known = name.and_then(|name| functions.get(name).copied());
            launches.push(match (name, known) {
                (None, _) => 0,
                (_, Some(function)) => function,
                (Some(name), None) => {
                    let symbol = CString::new(name).expect("a kernel name has no NUL byte");
                    let mut function = std::ptr::null_mut();
                    // SAFETY: `module.handle` is loaded and `symbol` is
                    // NUL-terminated.
                    let status = unsafe {
                        (api.cuModuleGetFunction)(&mut function, module.handle, symbol.as_ptr())
                    };
                    check(status, "find a compiled kernel")?;
                    functions.insert(name, function as usize);
                    function as usize
                }
            });
        }
        let finished = tensor_codegen::finished_buffers(&program, plan);
        Ok(Self {
            _module: module,
            program,
            launches,
            finished,
        })
    }
}

/// The times of one traced run.
struct Traced {
    known: bool,
    /// Host time since the last traced event: building the expression,
    /// collecting the plan, and everything else the program did.
    host: f64,
    prepared: std::time::Duration,
    launched: std::time::Duration,
    waited: std::time::Duration,
    /// Leaves copied from host memory for this run, and their elements.
    copied: usize,
    copied_elements: usize,
}

/// Writes one traced run: its size, the host time before it, the time to
/// find or compile its kernels, to launch its actions and to wait for
/// them, and with the fuller trace its actions by kind and its slowest
/// actions.
fn report(plan: &Plan, traced: &Traced, timings: &mut [(String, std::time::Duration)]) {
    let millis = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
    let of = |kind: &str| -> (usize, f64) {
        let chosen = timings.iter().filter(|(label, _)| label.starts_with(kind));
        (
            chosen.clone().count(),
            chosen.fold(0.0, |sum, (_, time)| sum + millis(*time)),
        )
    };
    let (kernels, kernel_time) = of("kernel");
    let (products, product_time) = of("matmul");
    eprintln!(
        "aura tensor: plan slots={} outputs={} {} host={:.2}ms prepare={:.2}ms launch={:.2}ms wait={:.2}ms copied={} of {} elements kernels={kernels} in {kernel_time:.2}ms matmuls={products} in {product_time:.2}ms",
        plan.slots.len(),
        plan.outputs.len(),
        if traced.known { "known" } else { "new" },
        traced.host,
        millis(traced.prepared),
        millis(traced.launched),
        millis(traced.waited),
        traced.copied,
        traced.copied_elements,
    );
    let level = super::tensor_host::trace_level();
    if level != 2 {
        timings.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        let shown = if level == 3 { timings.len() } else { 6 };
        for (label, time) in timings.iter().take(shown) {
            eprintln!("aura tensor:   {:.2}ms {label}", millis(*time));
        }
    }
}

/// The most staged sets of small leaves kept on the device. Each is a
/// few kilobytes at most.
const MAX_KEPT_CONSTANTS: usize = 512;

/// The device copy of `staged`, kept between runs by its bytes.
fn kept_constant(runtime: &Runtime, staged: &[u8]) -> Result<Arc<Buffer>> {
    let mut constants = runtime
        .constants
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(whole) = constants.get(staged) {
        return Ok(Arc::clone(whole));
    }
    if constants.len() >= MAX_KEPT_CONSTANTS {
        constants.clear();
    }
    let whole = Arc::new(Buffer::from_bytes(staged)?);
    constants.insert(staged.to_vec(), Arc::clone(&whole));
    Ok(whole)
}

/// The plans compiled so far.
static COMPILED_PLANS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// How many plans this program has made kernels for.
pub(crate) fn compiled_plans() -> i64 {
    COMPILED_PLANS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The most compiled plans kept.
const MAX_COMPILED_PLANS: usize = 256;

/// The memory a kernel writes its output into: a new buffer, or, for a
/// kernel that changes part of another buffer, that buffer itself when
/// nothing reads it again, and a copy of it otherwise.
fn start_output(
    runtime: &Runtime,
    bytes: usize,
    onto: Option<tensor_codegen::Onto>,
    buffers: &mut [Option<Arc<Buffer>>],
    owned: &[bool],
) -> Result<Arc<Buffer>> {
    let Some(onto) = onto else {
        return Buffer::new(bytes).map(Arc::new);
    };
    let from = buffers[onto.buffer]
        .as_ref()
        .expect("an action reads buffers made before it");
    if onto.taken && owned[onto.buffer] {
        // A copy made for a reader holds the elements before this write.
        if let Some(leaving) = from.leaving().take() {
            tensor_cuda_host::forget(runtime, leaving);
        }
        return Ok(Arc::clone(from));
    }
    let made = Buffer::new(bytes)?;
    // SAFETY: both buffers hold `bytes` bytes.
    let status = unsafe { (runtime.api.cuMemcpyDtoD_v2)(made.pointer, from.pointer, bytes) };
    check(status, "copy a buffer")?;
    Ok(Arc::new(made))
}

/// Runs `plan` over `leaves` and gives the buffer holding its result.
pub(crate) fn run(plan: &Plan, leaves: &[Storage], spent: &[bool]) -> Result<Vec<Storage>> {
    let runtime = started()?;
    runtime.enter()?;
    let api = &runtime.api;
    let trace = super::tensor_host::trace_level();
    let host = if trace > 0 {
        super::tensor_host::trace_gap()
    } else {
        0.0
    };
    let began = std::time::Instant::now();
    let mut compiled = runtime
        .compiled
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let found = compiled.get(plan);
    let known = found.is_some();
    if !known {
        if compiled.len() >= MAX_COMPILED_PLANS {
            // Ensure no in-flight kernels still reference modules being evicted.
            // SAFETY: the context is current on this thread.
            check(
                unsafe { (api.cuCtxSynchronize)() },
                "synchronize before unloading compiled kernels",
            )?;
            compiled.clear();
        }
        compiled.insert(plan.clone(), Compiled::new(runtime, plan)?);
        COMPILED_PLANS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    let compiled = &compiled[plan];
    let prepared = began.elapsed();
    let mut timings: Vec<(String, std::time::Duration)> = Vec::new();
    let mut buffers: Vec<Option<Arc<Buffer>>> = vec![None; compiled.program.buffers];
    // Whether nothing outside this run holds the memory of a buffer. For
    // a leaf that is its tensor and the list given here.
    let mut owned = vec![true; compiled.program.buffers];
    let mut leaves = leaves.iter().zip(spent);
    let mut copied = 0_usize;
    let mut copied_elements = 0_usize;
    // The small leaves in host memory, such as the numbers of an
    // expression, go to the device as one copy: their bytes one after
    // another, each starting at a multiple of eight.
    let mut staged: Vec<u8> = Vec::new();
    let mut parts: Vec<(usize, usize, usize)> = Vec::new();
    for (index, (slot, buffer)) in plan.slots.iter().zip(buffers.iter_mut()).enumerate() {
        if matches!(slot, Slot::Leaf { .. }) {
            let (leaf, spent) = leaves
                .next()
                .ok_or_else(|| cuda_error("received fewer leaves than the plan expects"))?;
            match leaf {
                Storage::Cuda(held) => {
                    validate_leaf_byte_len(slot, held.bytes)?;
                    owned[index] = *spent && held.part_of.is_none() && Arc::strong_count(held) == 2;
                    *buffer = Some(Arc::clone(held));
                }
                // A leaf in host memory is copied to the device for this
                // run.
                Storage::Host(elements) => {
                    copied += 1;
                    copied_elements += elements.len();
                    let storage = elements.elements()?;
                    // A 16-bit float leaf goes to the device in its bits.
                    let halves = match slot {
                        Slot::Leaf { dtype, .. } => Narrow::from_code(*dtype)
                            .map(|narrow| super::tensor_kernels::narrow_bytes(elements, narrow))
                            .transpose()?,
                        Slot::Step { .. } => None,
                    };
                    let bytes = halves.as_deref().unwrap_or_else(|| storage_bytes(&storage));
                    validate_leaf_byte_len(slot, bytes.len())?;
                    if bytes.len() <= MAX_STAGED_LEAF_BYTES {
                        staged.resize(staged.len().next_multiple_of(8), 0);
                        parts.push((index, staged.len(), bytes.len()));
                        staged.extend_from_slice(bytes);
                    } else {
                        *buffer = Some(Arc::new(Buffer::from_bytes(bytes)?));
                    }
                }
            }
        }
    }
    if leaves.next().is_some() {
        return Err(cuda_error("received more leaves than the plan expects"));
    }
    if !parts.is_empty() {
        // The numbers of an expression are the same on every pass of a
        // loop, so their copy on the device is kept. A copy waits for
        // the kernels launched so far, which would stop a run started
        // early from running beside the program.
        let whole = kept_constant(runtime, &staged)?;
        for (index, offset, bytes) in parts {
            buffers[index] = Some(Arc::new(Buffer::part(&whole, offset, bytes)));
        }
    }
    let pointer = |buffers: &[Option<Arc<Buffer>>], index: usize| {
        buffers[index]
            .as_ref()
            .expect("an action reads buffers made before it")
            .pointer
    };
    let mut outcome = Ok(());
    // The address tables of batched products, kept until the last
    // action is launched.
    let mut tables: Vec<Arc<Buffer>> = Vec::new();
    let run_guard = RunGuard::enter(&runtime.pool);
    for (index, action) in compiled.program.actions.iter().enumerate() {
        let action_began = std::time::Instant::now();
        outcome = match action {
            Action::Kernel {
                output,
                bytes,
                threads,
                inputs,
                clear,
                more,
                onto,
                ..
            } => start_output(runtime, *bytes, *onto, &mut buffers, &owned).and_then(|made| {
                if *clear {
                    // SAFETY: the buffer holds `bytes` bytes.
                    let status = unsafe { (api.cuMemsetD8_v2)(made.pointer, 0, *bytes) };
                    check(status, "clear a buffer")?;
                }
                let mut arguments: Vec<DevicePointer> = vec![made.pointer];
                for &(other, bytes) in more {
                    let beside = Buffer::new(bytes)?;
                    arguments.push(beside.pointer);
                    buffers[other] = Some(Arc::new(beside));
                }
                arguments.extend(inputs.iter().map(|&input| pointer(&buffers, input)));
                let mut addresses: Vec<*mut c_void> = arguments
                    .iter_mut()
                    .map(|argument| std::ptr::from_mut(argument).cast())
                    .collect();
                let blocks = checked_grid_blocks(*threads)?;
                buffers[*output] = Some(made);
                // SAFETY: the kernel takes one pointer for each entry of
                // `addresses`, and every buffer is alive and large enough
                // for the shapes the plan compiled in.
                let status = unsafe {
                    (api.cuLaunchKernel)(
                        compiled.launches[index] as *mut c_void,
                        blocks,
                        1,
                        1,
                        BLOCK_THREADS as c_uint,
                        1,
                        1,
                        0,
                        std::ptr::null_mut(),
                        addresses.as_mut_ptr(),
                        std::ptr::null_mut(),
                    )
                };
                check(status, "launch a kernel")
            }),
            Action::Matmul {
                left,
                right,
                output,
                bytes,
                double,
                narrow,
                rows,
                inner,
                columns,
                pairs,
                swapped,
                spread,
                wide,
            } => Buffer::new(*bytes).and_then(|made| {
                let (left, right) = (pointer(&buffers, *left), pointer(&buffers, *right));
                let kind = match (*narrow, *double) {
                    (Some(narrow), _) => Element::Narrow(narrow),
                    (_, true) => Element::Double,
                    _ => Element::Single,
                };
                let element = kind.bytes();
                let tabled = action.is_tabled();
                let params =
                    plan_cublas_matmul(*rows, *inner, *columns, element, pairs, *swapped, spread)?;
                let (rows, inner, columns) = (params.rows_i, params.inner_i, params.columns_i);
                // cuBLAS matrices are column-major. A row-major product
                // A B is the column-major product of B and A as stored,
                // which is the transpose of the same result. A matrix that
                // is part of wider rows has its columns that far apart.
                let (right_op, left_op) = (params.right_op, params.left_op);
                let right_step = match wide.1 {
                    Some(step) => checked_cublas_dim(step, "right row stride")?,
                    None => params.right_step,
                };
                let left_step = match wide.0 {
                    Some(step) => checked_cublas_dim(step, "left row stride")?,
                    None => params.left_step,
                };
                let shape = Product {
                    kind,
                    ops: (right_op, left_op),
                    sizes: (columns, rows, inner),
                };
                let product = params.product_bytes;
                let count = pairs.len();
                let status = if tabled {
                    // The matrices are not one after another: the
                    // products go beside each other in wider rows, or an
                    // operand is read from them. One batched call takes
                    // the address of every matrix. The offsets are the
                    // same on every run and their copy on the device is
                    // kept; a kernel adds the buffers of this run.
                    let table_params = match &params.spread {
                        Some(spread_params) => spread_params.table,
                        None => plan_address_table(count)?,
                    };
                    let result_step = match &params.spread {
                        Some(spread_params) => spread_params.step_i,
                        None => columns,
                    };
                    let count_i = checked_cublas_dim(count, "batch count")?;
                    let mut offsets = Vec::new();
                    offsets
                        .try_reserve_exact(table_params.table_bytes)
                        .map_err(|_| cuda_error("could not allocate matmul address offsets"))?;
                    let place = |offset: usize| -> Result<[u8; 8]> {
                        let byte_offset = offset
                            .checked_mul(element)
                            .and_then(|bytes| u64::try_from(bytes).ok())
                            .ok_or_else(|| cuda_error("matmul byte offset overflows 64 bits"))?;
                        Ok(byte_offset.to_ne_bytes())
                    };
                    for pair in pairs {
                        offsets.extend(place(pair.1)?);
                    }
                    for pair in pairs {
                        offsets.extend(place(pair.0)?);
                    }
                    let out_matrix = product / element;
                    for index in 0..count {
                        let start = match spread {
                            Some((_, starts)) => starts[index],
                            None => index
                                .checked_mul(out_matrix)
                                .ok_or_else(|| cuda_error("matmul output offset overflows"))?,
                        };
                        offsets.extend(place(start)?);
                    }
                    let table = kept_constant(runtime, &offsets).and_then(|offsets| {
                        let table = Buffer::new(table_params.table_bytes)?;
                        let mut arguments: [u64; 6] = [
                            table.pointer,
                            offsets.pointer,
                            right,
                            left,
                            made.pointer,
                            count as u64,
                        ];
                        let mut addresses: Vec<*mut c_void> = arguments
                            .iter_mut()
                            .map(|argument| std::ptr::from_mut(argument).cast())
                            .collect();
                        // SAFETY: the kernel takes these six 64-bit
                        // arguments, and both tables hold `3 * count`
                        // entries.
                        let status = unsafe {
                            (api.cuLaunchKernel)(
                                compiled.launches[index] as *mut c_void,
                                table_params.address_blocks,
                                1,
                                1,
                                BLOCK_THREADS as c_uint,
                                1,
                                1,
                                0,
                                std::ptr::null_mut(),
                                addresses.as_mut_ptr(),
                                std::ptr::null_mut(),
                            )
                        };
                        check(status, "launch a kernel")?;
                        tables.push(offsets);
                        Ok(Arc::new(table))
                    });
                    table.and_then(|table| {
                        let each = table_params.each_bytes;
                        // SAFETY: each address is a whole matrix inside
                        // its buffer, with rows the given steps apart.
                        let status = unsafe {
                            runtime.gemm_batched(
                                shape,
                                (table.pointer, right_step),
                                (table.pointer + each, left_step),
                                (table.pointer + 2 * each, result_step),
                                count_i,
                            )
                        };
                        tables.push(table);
                        status
                    })
                } else if let Some(tall) = params.tall.filter(|_| {
                    count > 1 && params.left_stacked && params.right_shared && !swapped.0
                }) {
                    // A stack of matrices times one shared matrix is one
                    // product with the stack read as a single tall matrix.
                    let shape = Product {
                        sizes: (columns, tall, inner),
                        ..shape
                    };
                    // SAFETY: the left buffer holds `count` matrices in a
                    // row and the output holds as many products.
                    unsafe {
                        runtime.gemm(
                            shape,
                            (right, right_step),
                            (left, left_step),
                            (made.pointer, columns),
                        )
                    }
                } else if let Some((a_step, b_step, c_step, batch_count)) = params
                    .strided_batch
                    .filter(|_| count > 1 && params.left_stacked && params.right_stacked)
                {
                    // Matching stacks on both sides are one batched call.
                    // SAFETY: every buffer holds `count` whole matrices
                    // spaced by its step.
                    unsafe {
                        runtime.gemm_strided(
                            shape,
                            (right, right_step, a_step),
                            (left, left_step, b_step),
                            (made.pointer, columns, c_step),
                            batch_count,
                        )
                    }
                } else {
                    let mut status = Ok(0);
                    for (index, (left_offset, right_offset)) in pairs.iter().enumerate() {
                        let a_bytes = right_offset
                            .checked_mul(element)
                            .and_then(|bytes| u64::try_from(bytes).ok())
                            .ok_or_else(|| cuda_error("matmul right offset overflows 64 bits"))?;
                        let b_bytes = left_offset
                            .checked_mul(element)
                            .and_then(|bytes| u64::try_from(bytes).ok())
                            .ok_or_else(|| cuda_error("matmul left offset overflows 64 bits"))?;
                        let c_bytes = index
                            .checked_mul(product)
                            .and_then(|bytes| u64::try_from(bytes).ok())
                            .ok_or_else(|| cuda_error("matmul output offset overflows 64 bits"))?;
                        let a = right + a_bytes;
                        let b = left + b_bytes;
                        let c = made.pointer + c_bytes;
                        // SAFETY: each pointer addresses a whole matrix of the
                        // given size inside its buffer.
                        status = unsafe {
                            runtime.gemm(shape, (a, right_step), (b, left_step), (c, columns))
                        };
                        if !matches!(status, Ok(0)) {
                            break;
                        }
                    }
                    status
                };
                buffers[*output] = Some(Arc::new(made));
                check(status?, "multiply matrices")
            }),
            Action::Alias { output, input } => {
                buffers[*output] = buffers[*input].clone();
                Ok(())
            }
        };
        if outcome.is_err() {
            break;
        }
        // Later actions run after this one on the device, so they can
        // write over what only this one and earlier ones read.
        for &buffer in &compiled.finished[index] {
            buffers[buffer] = None;
        }
        if trace > 0 {
            if trace != 2 {
                // Waiting after each action gives the action its own time.
                // SAFETY: the context is current on this thread.
                unsafe { (api.cuCtxSynchronize)() };
            }
            let label = match action {
                Action::Kernel {
                    name,
                    bytes,
                    threads,
                    ..
                } => format!("kernel {name} bytes={bytes} threads={threads}"),
                Action::Matmul {
                    rows,
                    inner,
                    columns,
                    pairs,
                    ..
                } => format!("matmul {rows}x{inner}x{columns} products={}", pairs.len()),
                Action::Alias { .. } => continue,
            };
            timings.push((label, action_began.elapsed()));
        }
    }
    let launched = began.elapsed();
    // The kernels run after the launch returns. A run started early
    // leaves them running: every later launch, copy and wait on this
    // device comes after them. Any other run waits here, before the
    // program reads a result, and the traces that time each action wait
    // for every run.
    let waits = !super::tensor_host::runs_early() || (trace > 0 && trace != 2);
    let finished = if waits {
        // SAFETY: the context is current on this thread.
        check(unsafe { (api.cuCtxSynchronize)() }, "finish a run")
    } else {
        Ok(())
    };
    let freed = run_guard.finish(waits, runtime.pooled);
    for pointer in freed {
        // SAFETY: the pool owned the allocation and no kernel is running.
        unsafe { (api.cuMemFree_v2)(pointer) };
    }
    if trace > 0 {
        let traced = Traced {
            known,
            host,
            prepared,
            launched,
            waited: began.elapsed() - launched,
            copied,
            copied_elements,
        };
        report(plan, &traced, &mut timings);
        super::tensor_host::trace_gap();
    }
    outcome?;
    finished?;
    Ok(plan
        .outputs
        .iter()
        .map(|&output| {
            Storage::Cuda(Arc::clone(
                buffers[output]
                    .as_ref()
                    .expect("an action writes each output of a plan"),
            ))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_keeps_a_quarter_of_a_device_and_two_gibibytes_at_least() {
        assert_eq!(pooled_bytes(48 << 30), 12 << 30);
        assert_eq!(pooled_bytes(4 << 30), MIN_POOLED_BYTES);
        assert_eq!(pooled_bytes(0), MIN_POOLED_BYTES);
    }

    #[test]
    fn a_kernel_image_is_kept_under_a_name_made_from_its_source_and_compiler() {
        let one = kernel_cache_file("kernel one", (13, 2)).expect("the tests run with a home");
        let same = kernel_cache_file("kernel one", (13, 2)).unwrap();
        let other_source = kernel_cache_file("kernel two", (13, 2)).unwrap();
        let other_compiler = kernel_cache_file("kernel one", (13, 3)).unwrap();
        assert_eq!(one, same);
        assert_ne!(one, other_source);
        assert_ne!(one, other_compiler);
        assert_eq!(one.extension().unwrap(), "ptx");
        assert_eq!(one.parent().unwrap().file_name().unwrap(), "cuda-kernels");

        let directory = std::env::temp_dir().join(format!("aura-kernels-{}", std::process::id()));
        let file = directory.join("deep").join("image.ptx");
        keep_kernel_image(&file, b"image\0");
        assert_eq!(std::fs::read(&file).unwrap(), b"image\0");
        keep_kernel_image(&file, b"again\0");
        assert_eq!(std::fs::read(&file).unwrap(), b"again\0");
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1,
            "no partial file is left"
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn kernel_cache_directory_uses_private_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let directory =
            std::env::temp_dir().join(format!("aura-kernels-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let cache_dir = directory.join("cuda-kernels");
        let file = cache_dir.join("sample.ptx");
        keep_kernel_image(&file, b".version 8.0\n\0");
        let mode = std::fs::metadata(&cache_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        // A group- or world-writable cache directory is not written to.
        let writable = directory.join("writable-kernels");
        std::fs::create_dir_all(&writable).unwrap();
        std::fs::set_permissions(&writable, std::fs::Permissions::from_mode(0o777)).unwrap();
        let skipped = writable.join("skipped.ptx");
        keep_kernel_image(&skipped, b".version 8.0\n\0");
        assert!(!skipped.exists());

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn cached_kernel_loading_validates_files_and_ptx_contents() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{symlink, PermissionsExt};

        let sample_ptx = b"// header\n/* block */\n.version 8.0\n.target sm_80\n\0";
        assert!(is_valid_ptx_image(sample_ptx));
        assert!(!is_valid_ptx_image(b""));
        assert!(!is_valid_ptx_image(b"\0"));
        assert!(!is_valid_ptx_image(b".version 8.0\n"));
        assert!(!is_valid_ptx_image(b".version 8.0\0extra\0"));
        assert!(!is_valid_ptx_image(b"\x7fELF\x02\x01\x01\0"));
        assert!(!is_valid_ptx_image(b"\x50\xed\x55\xba\x01\0"));
        assert!(!is_valid_ptx_image(b"\xba\x55\xed\x50\x01\0"));
        assert!(!is_valid_ptx_image(b"plain text without directive\0"));
        assert!(!is_valid_ptx_image(b"// comment only\0"));
        assert!(!is_valid_ptx_image(b"/* unclosed\0"));

        let root =
            std::env::temp_dir().join(format!("aura-kernels-validate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache_dir = root.join("cuda-kernels");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::set_permissions(&cache_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        // Valid private PTX loads cleanly.
        let good = cache_dir.join("good.ptx");
        std::fs::write(&good, sample_ptx).unwrap();
        std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            read_cached_kernel_image(&good).as_deref(),
            Some(&sample_ptx[..])
        );

        // Symlinked file is skipped.
        let link = cache_dir.join("link.ptx");
        symlink(&good, &link).unwrap();
        assert!(read_cached_kernel_image(&link).is_none());

        // Symlinked cache directory is skipped.
        let dir_link = root.join("dir-link");
        symlink(&cache_dir, &dir_link).unwrap();
        assert!(read_cached_kernel_image(&dir_link.join("good.ptx")).is_none());

        // Group-writable and world-writable files are skipped.
        let group_writable = cache_dir.join("group.ptx");
        std::fs::write(&group_writable, sample_ptx).unwrap();
        std::fs::set_permissions(&group_writable, std::fs::Permissions::from_mode(0o620)).unwrap();
        assert!(read_cached_kernel_image(&group_writable).is_none());

        let world_writable = cache_dir.join("world.ptx");
        std::fs::write(&world_writable, sample_ptx).unwrap();
        std::fs::set_permissions(&world_writable, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(read_cached_kernel_image(&world_writable).is_none());

        // Non-regular file (FIFO) is skipped without blocking.
        let fifo = cache_dir.join("fifo.ptx");
        let fifo_c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
        assert!(read_cached_kernel_image(&fifo).is_none());

        // Oversized file is skipped.
        let huge = cache_dir.join("huge.ptx");
        let huge_file = std::fs::File::create(&huge).unwrap();
        huge_file
            .set_len(MAX_KERNEL_IMAGE_BYTES as u64 + 1)
            .unwrap();
        std::fs::set_permissions(&huge, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_cached_kernel_image(&huge).is_none());

        // Binary ELF and interior NUL cached files are skipped.
        let elf = cache_dir.join("elf.ptx");
        std::fs::write(&elf, b"\x7fELF\x02\x01\x01\0").unwrap();
        std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_cached_kernel_image(&elf).is_none());

        let nul = cache_dir.join("nul.ptx");
        std::fs::write(&nul, b".version 8.0\n\0.target sm_80\0").unwrap();
        std::fs::set_permissions(&nul, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_cached_kernel_image(&nul).is_none());

        // Non-0700 parent directories are skipped.
        for bad_mode in [0o755, 0o770, 0o777] {
            std::fs::set_permissions(&cache_dir, std::fs::Permissions::from_mode(bad_mode))
                .unwrap();
            assert!(
                read_cached_kernel_image(&good).is_none(),
                "mode {bad_mode:o} should be skipped"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn leaf_byte_length_validation_rejects_mismatched_sizes() {
        let slot = Slot::Leaf {
            dtype: ArrayDType::Float32 as i64,
            shape: vec![2, 3],
        };
        assert_eq!(validate_leaf_byte_len(&slot, 24).unwrap(), 24);
        assert_eq!(validate_leaf_byte_len(&slot, 0).unwrap_err().code, "AU4007");
        assert_eq!(
            validate_leaf_byte_len(&slot, 20).unwrap_err().code,
            "AU4007"
        );
        let bad_dtype = Slot::Leaf {
            dtype: 99,
            shape: vec![1],
        };
        assert_eq!(
            validate_leaf_byte_len(&bad_dtype, 4).unwrap_err().code,
            "AU4007"
        );
    }

    #[test]
    fn cuda_root_validation_rejects_untrusted_paths() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("aura-cuda-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let valid_root = base.join("valid");
        let valid_lib64 = valid_root.join("lib64");
        std::fs::create_dir_all(&valid_lib64).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&valid_root, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&valid_lib64, std::fs::Permissions::from_mode(0o755)).unwrap();

        let group_writable_root = base.join("group-writable");
        std::fs::create_dir_all(group_writable_root.join("lib64")).unwrap();
        std::fs::set_permissions(&group_writable_root, std::fs::Permissions::from_mode(0o775))
            .unwrap();

        let world_writable_lib = base.join("world-writable-lib");
        let world_lib64 = world_writable_lib.join("lib64");
        std::fs::create_dir_all(&world_lib64).unwrap();
        std::fs::set_permissions(&world_writable_lib, std::fs::Permissions::from_mode(0o755))
            .unwrap();
        std::fs::set_permissions(&world_lib64, std::fs::Permissions::from_mode(0o777)).unwrap();

        let traversal = format!("{}/../valid", valid_root.display());
        let env_roots = vec![
            Some(".".to_string()),
            Some("relative/cuda".to_string()),
            Some(traversal),
            Some(group_writable_root.to_string_lossy().into_owned()),
            Some(world_writable_lib.to_string_lossy().into_owned()),
            Some(valid_root.to_string_lossy().into_owned()),
        ];

        let candidates = cuda_library_candidates("libnvrtc", &env_roots, false);
        assert!(
            !candidates
                .iter()
                .any(|c| c.starts_with("./") || c.starts_with("relative/")),
            "relative paths must be rejected: {candidates:?}"
        );
        assert!(
            !candidates.iter().any(|c| c.contains("..")),
            "parent traversal paths must be rejected: {candidates:?}"
        );
        assert!(
            !candidates
                .iter()
                .any(|c| c.contains("group-writable") || c.contains("world-writable-lib")),
            "group/world-writable directories must be rejected: {candidates:?}"
        );
        let canonical_lib = std::fs::canonicalize(&valid_lib64).unwrap();
        let expected_valid = format!("{}/libnvrtc.so", canonical_lib.display());
        assert!(
            candidates.contains(&expected_valid),
            "valid owned directory should be accepted: {candidates:?}"
        );

        let secure_candidates = cuda_library_candidates(
            "libnvrtc",
            &[Some(valid_root.to_string_lossy().into_owned())],
            true,
        );
        assert!(
            !secure_candidates.contains(&expected_valid),
            "AT_SECURE must ignore CUDA_HOME/CUDA_PATH: {secure_candidates:?}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cuda_grid_and_cublas_limits_reject_truncation_and_overflow() {
        // Grid block count exceeding i32::MAX must fail instead of truncating.
        let overflow_threads = (i32::MAX as usize + 1) * BLOCK_THREADS;
        assert_eq!(
            checked_grid_blocks(overflow_threads).unwrap_err().code,
            "AU4007"
        );
        assert_eq!(checked_grid_blocks(BLOCK_THREADS).unwrap(), 1);

        // Large 46341 x 46341 matrices fit in c_int, while rows * inner > i32::MAX.
        let side = 46_341_usize;
        let stride = side * side;
        let pairs = vec![(0, 0), (stride, side)];
        let params = plan_cublas_matmul(side, side, 1, 4, &pairs, (false, false), &None).unwrap();
        assert!(params.left_stacked);
        assert!(params.right_stacked);

        // cuBLAS dimensions above i32::MAX must fail with AU4007.
        let too_large = i32::MAX as usize + 1;
        assert_eq!(
            plan_cublas_matmul(too_large, 1, 1, 4, &[(0, 0)], (false, false), &None)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            plan_cublas_matmul(1, too_large, 1, 4, &[(0, 0)], (false, false), &None)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            plan_cublas_matmul(1, 1, too_large, 4, &[(0, 0)], (false, false), &None)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            plan_cublas_matmul(
                1,
                1,
                1,
                4,
                &[(0, 0)],
                (false, false),
                &Some((too_large, vec![0])),
            )
            .unwrap_err()
            .code,
            "AU4007"
        );
    }

    #[test]
    fn keep_kernel_image_does_not_clobber_predictable_partial_symlink() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let root =
            std::env::temp_dir().join(format!("aura-kernels-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache_dir = root.join("cuda-kernels");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::set_permissions(&cache_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let sentinel = root.join("sentinel.txt");
        std::fs::write(&sentinel, b"original-sentinel").unwrap();

        let file = cache_dir.join("abcd.ptx");
        let predictable = file.with_extension(format!("{}.partial", std::process::id()));
        symlink(&sentinel, &predictable).unwrap();

        keep_kernel_image(&file, b".version 8.0\n\0");

        assert_eq!(std::fs::read(&sentinel).unwrap(), b"original-sentinel");
        assert_eq!(std::fs::read(&file).unwrap(), b".version 8.0\n\0");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cuda_nvrtc_status_module_unload_and_run_guard() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        unsafe extern "C" fn fail_size(_: *mut c_void, _: *mut usize) -> Status {
            6
        }
        unsafe extern "C" fn zero_size(_: *mut c_void, size: *mut usize) -> Status {
            *size = 0;
            0
        }
        unsafe extern "C" fn huge_size(_: *mut c_void, size: *mut usize) -> Status {
            *size = MAX_KERNEL_IMAGE_BYTES + 1;
            0
        }
        unsafe extern "C" fn ok_size(_: *mut c_void, size: *mut usize) -> Status {
            *size = 4;
            0
        }
        unsafe extern "C" fn fail_read(_: *mut c_void, _: *mut c_char) -> Status {
            7
        }
        unsafe extern "C" fn write_bytes(_: *mut c_void, out: *mut c_char) -> Status {
            std::ptr::copy_nonoverlapping(c"ok!".as_ptr(), out, 4);
            0
        }

        // NVRTC PTX status and bounds checks.
        assert_eq!(
            read_nvrtc_ptx(std::ptr::null_mut(), fail_size, write_bytes)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            read_nvrtc_ptx(std::ptr::null_mut(), zero_size, write_bytes)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            read_nvrtc_ptx(std::ptr::null_mut(), huge_size, write_bytes)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            read_nvrtc_ptx(std::ptr::null_mut(), ok_size, fail_read)
                .unwrap_err()
                .code,
            "AU4007"
        );
        assert_eq!(
            read_nvrtc_ptx(std::ptr::null_mut(), ok_size, write_bytes).unwrap(),
            b"ok!\0"
        );

        // NVRTC log status checks degrade cleanly to empty string on error.
        assert_eq!(
            read_nvrtc_log(std::ptr::null_mut(), fail_size, write_bytes),
            ""
        );
        assert_eq!(read_nvrtc_log(std::ptr::null_mut(), ok_size, fail_read), "");
        assert_eq!(
            read_nvrtc_log(std::ptr::null_mut(), ok_size, write_bytes),
            "ok!"
        );

        // Module RAII unloads handles on drop and cache clear.
        static UNLOADED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn count_unload(handle: *mut c_void) -> Status {
            if !handle.is_null() {
                UNLOADED.fetch_add(1, Ordering::SeqCst);
            }
            0
        }
        let before = UNLOADED.load(Ordering::SeqCst);
        let mut cache: HashMap<usize, Module> = HashMap::new();
        cache.insert(
            0,
            Module {
                handle: std::ptr::dangling_mut::<c_void>(),
                unload: count_unload,
            },
        );
        cache.insert(
            1,
            Module {
                handle: std::ptr::dangling_mut::<c_void>(),
                unload: count_unload,
            },
        );
        cache.clear();
        assert_eq!(UNLOADED.load(Ordering::SeqCst) - before, 2);

        // RunGuard restores `pool.running` after panic so pool trimming still works.
        let pool = Mutex::new(Pool::default());
        {
            let mut guard = pool.lock().unwrap();
            guard.bytes = 64;
            guard.free.insert(64, vec![1]);
        }
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _running = RunGuard::enter(&pool);
            assert_eq!(pool.lock().unwrap().running, 1);
            panic!("simulated run unwind");
        }));
        assert!(panicked.is_err());
        assert_eq!(pool.lock().unwrap().running, 0);

        let running = RunGuard::enter(&pool);
        assert_eq!(pool.lock().unwrap().running, 1);
        let freed = running.finish(true, 0);
        assert_eq!(freed, vec![1]);
        assert_eq!(pool.lock().unwrap().running, 0);
    }
}

fn read_nvrtc_ptx(
    handle: *mut c_void,
    get_size: unsafe extern "C" fn(*mut c_void, *mut usize) -> Status,
    get_ptx: unsafe extern "C" fn(*mut c_void, *mut c_char) -> Status,
) -> Result<Vec<u8>> {
    let mut size = 0;
    // SAFETY: `handle` is a compiled NVRTC program and `size` is writable.
    let size_status = unsafe { get_size(handle, &mut size) };
    check(size_status, "measure a compiled kernel")?;
    if size == 0 || size > MAX_KERNEL_IMAGE_BYTES {
        return Err(cuda_error(format!(
            "compiled kernel reported invalid PTX size {size}"
        )));
    }
    let mut image = Vec::new();
    image
        .try_reserve_exact(size)
        .map_err(|_| cuda_error("could not allocate memory for a compiled kernel"))?;
    image.resize(size, 0);
    // SAFETY: `image` has `size` writable bytes reported by NVRTC.
    let ptx_status = unsafe { get_ptx(handle, image.as_mut_ptr().cast()) };
    check(ptx_status, "read a compiled kernel")?;
    Ok(image)
}

fn read_nvrtc_log(
    handle: *mut c_void,
    get_size: unsafe extern "C" fn(*mut c_void, *mut usize) -> Status,
    get_log: unsafe extern "C" fn(*mut c_void, *mut c_char) -> Status,
) -> String {
    let mut size = 0;
    // SAFETY: `handle` is a compiled NVRTC program and `size` is writable.
    if unsafe { get_size(handle, &mut size) } != 0 || size == 0 || size > MAX_KERNEL_IMAGE_BYTES {
        return String::new();
    }
    let mut log = Vec::new();
    if log.try_reserve_exact(size).is_err() {
        return String::new();
    }
    log.resize(size, 0);
    // SAFETY: `log` has `size` writable bytes reported by NVRTC.
    if unsafe { get_log(handle, log.as_mut_ptr().cast()) } != 0 {
        return String::new();
    }
    CStr::from_bytes_until_nul(&log)
        .map(|log| log.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The table of matrix addresses a batched product reads: its size, where
/// its second and third parts start, and the blocks of the kernel that
/// fills it.
#[derive(Clone, Copy, Debug)]
struct TableParams {
    table_bytes: usize,
    each_bytes: DevicePointer,
    address_blocks: c_uint,
}

#[derive(Debug)]
struct SpreadParams {
    step_i: c_int,
    table: TableParams,
}

fn plan_address_table(count: usize) -> Result<TableParams> {
    let table_bytes = count
        .checked_mul(24)
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or_else(|| cuda_error("matmul address table size overflows"))?;
    let each_bytes = count
        .checked_mul(8)
        .and_then(|bytes| DevicePointer::try_from(bytes).ok())
        .ok_or_else(|| cuda_error("matmul address table offset overflows"))?;
    let address_threads = count
        .checked_mul(3)
        .ok_or_else(|| cuda_error("matmul address thread count overflows"))?;
    let address_blocks = checked_grid_blocks(address_threads)?;
    Ok(TableParams {
        table_bytes,
        each_bytes,
        address_blocks,
    })
}

#[derive(Debug)]
struct CublasParams {
    rows_i: c_int,
    inner_i: c_int,
    columns_i: c_int,
    right_op: c_int,
    right_step: c_int,
    left_op: c_int,
    left_step: c_int,
    product_bytes: usize,
    left_stacked: bool,
    right_shared: bool,
    right_stacked: bool,
    tall: Option<c_int>,
    strided_batch: Option<(i64, i64, i64, c_int)>,
    spread: Option<SpreadParams>,
}

fn checked_grid_blocks(threads: usize) -> Result<c_uint> {
    let blocks = threads.div_ceil(BLOCK_THREADS).max(1);
    if blocks > i32::MAX as usize {
        return Err(cuda_error(format!(
            "kernel launch requires {blocks} blocks, which exceeds the CUDA 1D grid limit"
        )));
    }
    Ok(blocks as c_uint)
}

fn checked_cublas_dim(value: usize, label: &str) -> Result<c_int> {
    c_int::try_from(value).map_err(|_| {
        cuda_error(format!(
            "matmul {label} {value} exceeds the cuBLAS 32-bit dimension limit"
        ))
    })
}

fn pairs_stepped(
    pairs: &[(usize, usize)],
    side: fn(&(usize, usize)) -> usize,
    step: Option<usize>,
) -> bool {
    let Some(step) = step else {
        return false;
    };
    pairs
        .iter()
        .enumerate()
        .all(|(index, pair)| index.checked_mul(step) == Some(side(pair)))
}

fn plan_cublas_matmul(
    rows: usize,
    inner: usize,
    columns: usize,
    element: usize,
    pairs: &[(usize, usize)],
    swapped: (bool, bool),
    spread: &Option<(usize, Vec<usize>)>,
) -> Result<CublasParams> {
    let rows_i = checked_cublas_dim(rows, "rows")?;
    let inner_i = checked_cublas_dim(inner, "inner")?;
    let columns_i = checked_cublas_dim(columns, "columns")?;
    // cuBLAS reads a matrix stored with its rows and columns swapped when told
    // so: the operation and how far apart its columns are, for the right and
    // the left operand.
    let (right_op, right_step): (c_int, c_int) = if swapped.1 {
        (1, inner_i)
    } else {
        (0, columns_i)
    };
    let (left_op, left_step): (c_int, c_int) = if swapped.0 { (1, rows_i) } else { (0, inner_i) };
    let out_matrix = rows
        .checked_mul(columns)
        .ok_or_else(|| cuda_error("matmul output matrix size overflows"))?;
    let product_bytes = out_matrix
        .checked_mul(element)
        .ok_or_else(|| cuda_error("matmul output byte size overflows"))?;
    let left_matrix = rows.checked_mul(inner);
    let right_matrix = inner.checked_mul(columns);
    let count = pairs.len();
    let left_stacked = pairs_stepped(pairs, |pair| pair.0, left_matrix);
    let right_shared = pairs.iter().all(|pair| pair.1 == 0);
    let right_stacked = pairs_stepped(pairs, |pair| pair.1, right_matrix);
    let tall = rows
        .checked_mul(count)
        .and_then(|total| c_int::try_from(total).ok());
    let strided_batch = match (
        right_matrix.and_then(|v| i64::try_from(v).ok()),
        left_matrix.and_then(|v| i64::try_from(v).ok()),
        i64::try_from(out_matrix).ok(),
        c_int::try_from(count).ok(),
    ) {
        (Some(a_step), Some(b_step), Some(c_step), Some(batch_count)) => {
            Some((a_step, b_step, c_step, batch_count))
        }
        _ => None,
    };
    let spread = match spread {
        Some((step, starts)) => {
            if starts.len() != count {
                return Err(cuda_error(
                    "matmul spread start count does not match batch count",
                ));
            }
            let step_i = checked_cublas_dim(*step, "spread stride")?;
            checked_cublas_dim(count, "batch count")?;
            Some(SpreadParams {
                step_i,
                table: plan_address_table(count)?,
            })
        }
        None => None,
    };
    Ok(CublasParams {
        rows_i,
        inner_i,
        columns_i,
        right_op,
        right_step,
        left_op,
        left_step,
        product_bytes,
        left_stacked,
        right_shared,
        right_stacked,
        tall,
        strided_batch,
        spread,
    })
}

/// Validates that a leaf buffer has the exact byte length required by `slot`.
fn validate_leaf_byte_len(slot: &Slot, actual_bytes: usize) -> Result<usize> {
    let Slot::Leaf { dtype, shape } = slot else {
        return Err(cuda_error("expected a leaf slot"));
    };
    let expected_bytes = if Narrow::from_code(*dtype).is_some() {
        checked_array_element_count(shape)?
            .checked_mul(2)
            .filter(|&bytes| bytes <= isize::MAX as usize)
            .ok_or_else(|| cuda_error("16-bit float leaf byte size overflows"))?
    } else {
        let dtype = ArrayDType::from_code(*dtype)
            .ok_or_else(|| cuda_error("received an unknown leaf dtype"))?;
        super::checked_tensor_byte_len(shape, dtype)?.1
    };
    if actual_bytes != expected_bytes {
        return Err(cuda_error(format!(
            "received a leaf buffer of {actual_bytes} bytes for a shape requiring {expected_bytes} bytes"
        )));
    }
    Ok(expected_bytes)
}
