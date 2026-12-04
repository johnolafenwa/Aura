#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# `tensor_metal.rs` and `tensor_cuda.rs` call a GPU, which the hosted CI
# machines do not have. Their tests run on a machine with one.
IGNORE_REGEX='crates/aura-(compiler|core|mem|runtime)/src/.*_tests\.rs$|crates/aura-runtime/src/array_kernel_corpus\.rs$|crates/aura-runtime/src/tensor_(metal|cuda)\.rs$|crates/aura/.*|crates/aura-mutate/.*'

cargo llvm-cov clean --workspace
RUST_MIN_STACK=33554432 cargo llvm-cov \
  --workspace \
  --no-report \
  -- \
  --test-threads=1

# `aura-runtime` also emits a static archive for packaged native builds. The
# archive has a different LLVM coverage map from the test-profile rlib, so it
# must not be presented to llvm-cov when the test profiles are reported.
rm -f \
  target/llvm-cov-target/debug/libaura_runtime.a \
  target/llvm-cov-target/debug/deps/libaura_runtime-*.a

report_args=(
  report
  --ignore-filename-regex "$IGNORE_REGEX"
)
if [[ "${1:-}" == "--check" ]]; then
  report_args+=(
    --fail-under-lines 96.46
    --fail-under-functions 97.33
    --fail-under-regions 95.23
  )
fi

cargo llvm-cov "${report_args[@]}"
