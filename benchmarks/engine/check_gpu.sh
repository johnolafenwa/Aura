#!/usr/bin/env bash
# Builds Aura, runs the runtime's tensor tests on the CUDA device, then checks
# and times the engine on each model folder given. The first one must be
# Qwen3-0.6B, whose tokens `src/main.au` knows.
#
#   [DRAFT=<folder>] benchmarks/engine/check_gpu.sh <Qwen3-0.6B folder> [folder ...]
set -euo pipefail
cd "$(dirname "$0")/../.."
[ $# -ge 1 ] || { sed -n '2,6s/^# \{0,1\}//p' "$0"; exit 2; }
[ -n "${LLVM_SYS_221_PREFIX:-}" ] || eval "$(bash scripts/install-llvm.sh | grep '^export ')"
# Without the prover a build keeps every run-time check, and a step is slower.
command -v z3 >/dev/null || eval "$(bash scripts/install-z3.sh | grep '^export ')"
export RUST_MIN_STACK=33554432
# Quicker to build than a release, and as fast in the parts that run here:
# the kernels are compiled by NVRTC.
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv
cargo test --release -p aura-runtime --lib tensor
cargo build --release -p aura
aura="$PWD/target/release/aura"
"$aura" build -o target/engine-bench benchmarks/engine/src/main.au
target/engine-bench "$1" gpu check
for model in "$@"; do
  echo "== $model"
  target/engine-bench "$model" gpu speed
done
# DRAFT is the folder of an EAGLE-3 draft model for the last model given.
if [ -n "${DRAFT:-}" ]; then
  target/engine-bench "$model" gpu "guess=$DRAFT"
fi
