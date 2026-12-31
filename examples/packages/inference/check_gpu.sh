#!/usr/bin/env bash
# Builds Aura, runs the runtime's tensor tests on the CUDA device, then checks
# and times the engine on each model folder given. The first one must be
# Qwen3-0.6B, whose tokens `src/bench.au` knows.
#
#   examples/packages/inference/check_gpu.sh <Qwen3-0.6B folder> [folder ...]
set -euo pipefail
cd "$(dirname "$0")/../../.."
[ $# -ge 1 ] || { sed -n '2,6s/^# \{0,1\}//p' "$0"; exit 2; }
LLVM_SYS_221_PREFIX="${LLVM_SYS_221_PREFIX:-$(bash scripts/install-llvm.sh | tail -1)}"
export LLVM_SYS_221_PREFIX RUST_MIN_STACK=33554432
# Quicker to build than a release, and as fast in the parts that run here:
# the kernels are compiled by NVRTC.
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv
cargo test --release -p aura-runtime --lib tensor
cargo build --release -p aura
aura="$PWD/target/release/aura"
"$aura" build --no-verify -o target/engine-bench examples/packages/inference/src/bench.au
target/engine-bench "$1" gpu check
for model in "$@"; do
  echo "== $model"
  target/engine-bench "$model" gpu speed
done
