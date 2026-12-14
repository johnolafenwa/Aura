//! The Aura native runtime.
//!
//! Executables built by `aura build` link this crate's static library. It
//! holds runtime values, the scheduler and reactor, host builtins, the JSON and
//! byte codecs, and the FFI bridge. It depends on `aura-core` and never on the
//! compiler, so nothing compiler-only can reach a user executable.

pub use aura_core::{diag, integer};

pub mod archive_host;
mod array_elementwise;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod array_kernel_corpus;
pub mod array_layout;
mod array_members;
mod array_reduce;
pub mod array_simd;
pub mod array_views;
pub mod bmp_codec;
pub mod builtin_limit;
pub mod bytes_codec;
pub mod c_layout;
pub mod c_values;
pub mod collection_index;
#[cfg(all(doctest, not(feature = "data-formats-preview")))]
mod default_codec_tests;
pub mod ffi;
mod format_imports;
pub mod frozen_value;
pub mod fs_host;
pub mod gzip_codec;
pub mod host_io;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod host_tools;
pub mod image_codec;
pub mod json_codec;
pub mod json_tape;
pub mod list_elements;
pub mod list_sort;
mod native_allocator;
pub mod native_runtime;
pub mod numbers_host;
#[cfg(any(windows, test))]
mod pipe_bridge;
pub mod randomness;
pub mod raw_wide_memory;
pub mod runtime_config;
pub mod runtime_reactor;
pub mod runtime_value;
#[cfg(any(windows, test))]
mod socket_watcher;
pub mod text;
pub mod text_encodings;
pub mod text_methods;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
pub mod toml_values;
#[cfg(test)]
mod toml_values_tests;
pub mod tz_host;
pub mod union_runtime;
#[cfg(windows)]
mod windows_process;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
pub mod xml_codec;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
pub mod xml_file;
#[cfg(any(test, feature = "data-formats-preview"))]
mod xml_host;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
pub mod yaml_codec;
#[cfg(any(test, feature = "data-formats-preview"))]
#[doc(hidden)]
pub mod yaml_host;

pub mod sqlite_host;
mod zstd_codec;

// On a musl target this crate defines `memcpy` and its relatives, and a
// static library holds a dependency's symbols only if the dependency is
// named.
use aura_mem as _;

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
