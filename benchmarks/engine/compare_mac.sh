#!/usr/bin/env bash
# Tests Aura's kernels on this Mac's GPU, then times the engine and llama.cpp
# on the same model files, one after the other. Takes about an hour, most of
# it downloads and builds the first time. A run that stops can start again.
#
#   benchmarks/engine/compare_mac.sh <work folder> [stage ...]
#
# The stages, in order: tests build models check speed tune. All of them run
# when none is named. Results go to <work folder>/results.
set -uo pipefail
cd "$(dirname "$0")/../.."
[ $# -ge 1 ] || { sed -n '2,10s/^# \{0,1\}//p' "$0"; exit 2; }
mkdir -p "$1/results" "$1/models"
WORK="$(cd "$1" && pwd)"
shift
STAGES="${*:-tests build models check speed tune}"
OUT="$WORK/results"
LLAMA_COMMIT=4a1463166047b40dcb533ef91d66d15a485e9f75
SMALL_REPO=unsloth/Qwen3-0.6B-GGUF/resolve/50968a4468ef4233ed78cd7c3de230dd1d61a56b
LARGE_REPO=unsloth/Qwen3-8B-GGUF/resolve/a6adef130ffb23ddaf1a62fec9dced968c9bc482
SMALL="$WORK/models/Qwen3-0.6B-Q4_K_M.gguf"
WIDE="$WORK/models/Qwen3-0.6B-BF16.gguf"
LARGE="$WORK/models/Qwen3-8B-Q4_K_M.gguf"
LLAMA="$WORK/llama.cpp/build/bin/llama-batched-bench"
ENGINE="$WORK/engine-bench"
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 RUST_MIN_STACK=33554432

say() { echo "== $(date +%H:%M:%S) $*"; }
wants() { case " $STAGES " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
free_gb() { df -g "$WORK" | awk 'NR == 2 { print $4 }'; }
fail() { echo "FAILED: $*"; exit 1; }

# The Mac stays awake, and the settings that change its speed are on record.
[ -n "${AURA_AWAKE:-}" ] || exec env AURA_AWAKE=1 caffeinate -dims bash benchmarks/engine/compare_mac.sh "$WORK" $STAGES
{ date; git rev-parse HEAD; sw_vers; sysctl -n machdep.cpu.brand_string hw.memsize
  pmset -g batt; pmset -g | grep -i lowpower; echo "free $(free_gb) GB"; } | tee "$OUT/machine.txt"

if wants tests; then
  say "kernels on the GPU against the CPU"
  cargo test -p aura-runtime --lib tensor -- --nocapture >"$OUT/tests.txt" 2>&1
  grep -E "test result|FAILED|panicked|SKIPPED" "$OUT/tests.txt" | sort | uniq -c
  say "the same with every plan on Aura's kernels"
  AURA_TENSOR_METAL_KERNELS=all cargo test -p aura-runtime --lib tensor >"$OUT/tests-all.txt" 2>&1
  grep -E "test result|FAILED|panicked" "$OUT/tests-all.txt"
fi

if wants build; then
  say "Aura"
  cargo build --release -p aura -p aura-runtime >"$OUT/build.txt" 2>&1 || { tail -20 "$OUT/build.txt"; fail "Aura did not build"; }
  target/release/aura build -o "$ENGINE" benchmarks/engine/src/main.au || fail "the engine did not build"
  say "llama.cpp $LLAMA_COMMIT"
  if [ ! -x "$LLAMA" ]; then
    CMAKE="$(command -v cmake)" || {
      python3 -m venv "$WORK/tools" && "$WORK/tools/bin/pip" -q install cmake && CMAKE="$WORK/tools/bin/cmake"
    }
    [ -d "$WORK/llama.cpp/.git" ] || { git init -q "$WORK/llama.cpp"
      git -C "$WORK/llama.cpp" remote add origin https://github.com/ggml-org/llama.cpp; }
    git -C "$WORK/llama.cpp" fetch -q --depth 1 origin "$LLAMA_COMMIT" && git -C "$WORK/llama.cpp" checkout -q "$LLAMA_COMMIT"
    { "$CMAKE" -S "$WORK/llama.cpp" -B "$WORK/llama.cpp/build" -DCMAKE_BUILD_TYPE=Release -DGGML_METAL=ON \
        -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_USE_PREBUILT_UI=OFF &&
      "$CMAKE" --build "$WORK/llama.cpp/build" -j 8 --target llama-batched-bench; } >"$OUT/llama-build.txt" 2>&1 ||
      { tail -20 "$OUT/llama-build.txt"; fail "llama.cpp did not build"; }
  fi
fi

get() { # <file> <address> <gigabytes it needs>
  [ -f "$1" ] && return
  [ "$(free_gb)" -gt "$3" ] || { echo "SKIPPED: $(basename "$1") needs $3 GB and $(free_gb) GB are free"; return; }
  curl -fsSL --retry 3 -C - -o "$1.part" "https://huggingface.co/$2" && mv "$1.part" "$1" || echo "FAILED: could not fetch $1"
}
if wants models; then
  say "model files"
  get "$SMALL" "$SMALL_REPO/Qwen3-0.6B-Q4_K_M.gguf" 2
  get "$WIDE" "$SMALL_REPO/Qwen3-0.6B-BF16.gguf" 3
  get "$LARGE" "$LARGE_REPO/Qwen3-8B-Q4_K_M.gguf" 7
  ls -l "$WORK/models"
fi

if wants check; then
  say "tokens on the GPU and on the CPU, which should agree but for near ties"
  for model in "$SMALL" "$WIDE"; do
    [ -f "$model" ] || continue
    for device in gpu cpu; do
      echo "$(basename "$model") $device"
      "$ENGINE" "$model" "$device" tokens
    done
  done 2>&1 | tee "$OUT/tokens.txt"
fi

aura_speed() { # <name> <model> <shape>
  "$ENGINE" "$2" gpu "speed=$3" | sed "s/^/$1 $(basename "$2" .gguf) /" | tee -a "$OUT/speed.txt"
}
llama_speed() { # <model> <texts> <tokens> <flash attention>
  "$LLAMA" -m "$1" -c $(($2 * ($3 + 80))) -b 2048 -ub 512 -ngl 99 -fa "$4" -npp "$3" -ntg 64 -npl "$2" \
    --output-format jsonl 2>>"$OUT/llama.log" | grep '^{' | sed "s/^/llama $(basename "$1" .gguf) /" | tee -a "$OUT/speed.txt"
}
if wants speed; then
  say "speed, one engine after the other, three times"
  for round in 1 2 3; do
    for model in "$LARGE" "$SMALL" "$WIDE"; do
      [ -f "$model" ] || continue
      for shape in 1x512 8x512 32x512; do
        aura_speed aura "$model" "$shape"
        sleep 5
        llama_speed "$model" "${shape%x*}" "${shape#*x}" on
        sleep 5
      done
    done
  done
  python3 benchmarks/engine/report_mac.py "$OUT/speed.txt" | tee "$OUT/report.md"
fi

if wants tune; then
  model="$LARGE"
  [ -f "$model" ] || model="$SMALL"
  say "Aura's own settings on $(basename "$model")"
  for setting in AURA_TENSOR_METAL_PACKED_LINES=1 AURA_TENSOR_METAL_PACKED_LINES=2 AURA_TENSOR_METAL_PACKED_LINES=8 \
    AURA_TENSOR_METAL_FEW=0 AURA_TENSOR_METAL_FEW=1 AURA_TENSOR_METAL_FEW=8; do
    for shape in 1x512 8x512; do
      env "$setting" "$ENGINE" "$model" gpu "speed=$shape" | sed "s/^/$setting /"
    done
  done | tee "$OUT/tune.txt"
  say "time of each kind of kernel"
  AURA_TENSOR_TRACE=1 "$ENGINE" "$model" gpu speed=1x512 >"$OUT/trace.txt" 2>&1
  tail -25 "$OUT/trace.txt"
  grep "runs on the CPU" "$OUT/trace.txt" | sort | uniq -c
fi
say "finished, results in $OUT"
