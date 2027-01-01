//! The Aura native runtime.
//!
//! Executables built by `aura build` link this crate's static library. It
//! holds runtime values, the scheduler and reactor, host builtins, the JSON and
//! byte codecs, and the FFI bridge. It depends on `aura-core` and never on the
//! compiler, so nothing compiler-only can reach a user executable.

#[cfg(not(target_arch = "wasm32"))]
pub use aura_core::{diag, integer};

#[cfg(not(target_arch = "wasm32"))]
pub mod archive_host;
#[cfg(not(target_arch = "wasm32"))]
mod array_elementwise;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod array_kernel_corpus;
#[cfg(not(target_arch = "wasm32"))]
pub mod array_layout;
#[cfg(not(target_arch = "wasm32"))]
mod array_matmul;
#[cfg(not(target_arch = "wasm32"))]
mod array_members;
#[cfg(not(target_arch = "wasm32"))]
mod array_pool;
#[cfg(not(target_arch = "wasm32"))]
mod array_reduce;
#[cfg(not(target_arch = "wasm32"))]
pub mod array_simd;
#[cfg(not(target_arch = "wasm32"))]
pub mod array_views;
#[cfg(not(target_arch = "wasm32"))]
pub mod bmp_codec;
#[cfg(not(target_arch = "wasm32"))]
pub mod builtin_limit;
#[cfg(not(target_arch = "wasm32"))]
pub mod bytes_codec;
#[cfg(not(target_arch = "wasm32"))]
pub mod c_layout;
#[cfg(not(target_arch = "wasm32"))]
pub mod c_values;
#[cfg(not(target_arch = "wasm32"))]
pub mod collection_index;
#[cfg(all(doctest, not(feature = "data-formats-preview")))]
#[cfg(not(target_arch = "wasm32"))]
mod default_codec_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffi;
#[cfg(not(target_arch = "wasm32"))]
mod format_imports;
#[cfg(not(target_arch = "wasm32"))]
pub mod frozen_value;
#[cfg(not(target_arch = "wasm32"))]
pub mod fs_host;
#[cfg(not(target_arch = "wasm32"))]
pub mod gzip_codec;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_io;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod host_tools;
#[cfg(not(target_arch = "wasm32"))]
pub mod image_codec;
#[cfg(not(target_arch = "wasm32"))]
pub mod json_codec;
#[cfg(not(target_arch = "wasm32"))]
pub mod json_tape;
#[cfg(not(target_arch = "wasm32"))]
pub mod json_typed_encode;
#[cfg(not(target_arch = "wasm32"))]
pub mod json_typed_parts;
#[cfg(not(target_arch = "wasm32"))]
pub mod key_words;
#[cfg(not(target_arch = "wasm32"))]
pub mod list_elements;
#[cfg(not(target_arch = "wasm32"))]
pub mod list_field_sort;
#[cfg(not(target_arch = "wasm32"))]
pub mod list_sort;
#[cfg(not(target_arch = "wasm32"))]
mod native_allocator;
#[cfg(not(target_arch = "wasm32"))]
pub mod native_runtime;
#[cfg(not(target_arch = "wasm32"))]
pub mod numbers_host;
#[cfg(any(windows, test))]
#[cfg(not(target_arch = "wasm32"))]
mod pipe_bridge;
#[cfg(not(target_arch = "wasm32"))]
pub mod randomness;
#[cfg(not(target_arch = "wasm32"))]
pub mod raw_wide_memory;
#[cfg(not(target_arch = "wasm32"))]
pub mod runtime_config;
#[cfg(not(target_arch = "wasm32"))]
pub mod runtime_reactor;
#[cfg(not(target_arch = "wasm32"))]
pub mod runtime_value;
#[cfg(any(windows, test))]
#[cfg(not(target_arch = "wasm32"))]
mod socket_watcher;
#[cfg(not(target_arch = "wasm32"))]
pub mod text;
#[cfg(not(target_arch = "wasm32"))]
pub mod text_encodings;
#[cfg(not(target_arch = "wasm32"))]
pub mod text_methods;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod toml_values;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod toml_values_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod tuple_types;
#[cfg(not(target_arch = "wasm32"))]
pub mod tz_host;
#[cfg(not(target_arch = "wasm32"))]
pub mod union_runtime;
#[cfg(windows)]
#[cfg(not(target_arch = "wasm32"))]
mod windows_process;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod xml_codec;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod xml_file;
#[cfg(any(test, feature = "data-formats-preview"))]
#[cfg(not(target_arch = "wasm32"))]
mod xml_host;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod yaml_codec;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub mod yaml_host;

#[cfg(not(target_arch = "wasm32"))]
pub mod sqlite_host;
#[cfg(not(target_arch = "wasm32"))]
mod zstd_codec;

// On a musl target this crate defines `memcpy` and its relatives, and a
// static library holds a dependency's symbols only if the dependency is
// named.
#[cfg(not(target_arch = "wasm32"))]
use aura_mem as _;

#[cfg(not(target_arch = "wasm32"))]
#[global_allocator]
pub(crate) static ALLOCATOR: native_allocator::AuraAllocator = native_allocator::AuraAllocator;

#[doc(hidden)]
pub const INTERNAL_DIAGNOSTIC_FD_ENV: &str = "AURA_INTERNAL_DIAGNOSTIC_FD";
#[doc(hidden)]
pub const INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV: &str = "AURA_INTERNAL_DIAGNOSTIC_SIGNAL_FD";
#[doc(hidden)]
pub const INTERNAL_DIAGNOSTIC_SIGNAL_MARKER: u8 = 0x01;
#[doc(hidden)]
pub const MAX_INTERNAL_DIAGNOSTIC_BYTES: usize = 1024 * 1024;

#[cfg(test)]
pub(crate) fn hosted_ci_timing_limit(local_limit: std::time::Duration) -> std::time::Duration {
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        local_limit.saturating_mul(4)
    } else {
        local_limit
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm;
