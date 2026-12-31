#!/usr/bin/env bash
# Prepares an NVIDIA machine for compare.py: vLLM, llama.cpp, the models, and
# the prompts, each at a fixed version. Every step is skipped when its result
# is already there, so the script can run again after a failure.
set -euo pipefail

ROOT="${1:-/root/inference-bench}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VLLM_VERSION=0.36.0
LLAMA_COMMIT=4a1463166047b40dcb533ef91d66d15a485e9f75
export PATH="/usr/local/cuda/bin:$HOME/.local/bin:$PATH"
export UV_LINK_MODE=copy

mkdir -p "$ROOT/models"
cd "$ROOT"
nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv,noheader
df -h "$ROOT" | tail -1

echo "== tools"
if [ "$(id -u)" = 0 ]; then
  # numactl lets vLLM place its worker beside the GPU, as its docs advise.
  apt-get update -qq
  apt-get install -y -qq git cmake g++ curl numactl libssl-dev >/dev/null
fi
command -v uv >/dev/null || curl -LsSf https://astral.sh/uv/install.sh | sh

fetch_models() {
  local hf="$ROOT/vllm/bin/hf"
  get() { # repository, revision, folder, files...
    local repo="$1" revision="$2" folder="$3"
    shift 3
    "$hf" download "$repo" "$@" --revision "$revision" --local-dir "$ROOT/models/$folder" >/dev/null
  }
  get Qwen/Qwen3-8B b968826d9c46dd6066d109eabc6255188de91218 8b-hf
  get Qwen/Qwen3-0.6B c1899de289a04d12100db370d81485cdf75e47ca 0.6b-hf
  get Qwen/Qwen3-8B-AWQ 4da05a8edb55c6046cce958586c33b61da07bb79 8b-vllm-4bit
  get RedHatAI/Qwen3-0.6B-quantized.w4a16 c4f20ac94e5c7461ff50193049359dc4a7f67c26 0.6b-vllm-4bit
  get RedHatAI/Qwen3-8B-speculator.eagle3 1bd6def50bb39f63760358017b4ce070929a5fb7 8b-draft-hf
  get unsloth/Qwen3-8B-GGUF a6adef130ffb23ddaf1a62fec9dced968c9bc482 gguf \
    Qwen3-8B-BF16.gguf Qwen3-8B-Q4_K_M.gguf
  get unsloth/Qwen3-0.6B-GGUF 50968a4468ef4233ed78cd7c3de230dd1d61a56b gguf \
    Qwen3-0.6B-BF16.gguf Qwen3-0.6B-Q4_K_M.gguf
  ln -sf gguf/Qwen3-8B-BF16.gguf "$ROOT/models/8b-16bit.gguf"
  ln -sf gguf/Qwen3-8B-Q4_K_M.gguf "$ROOT/models/8b-4bit.gguf"
  ln -sf gguf/Qwen3-0.6B-BF16.gguf "$ROOT/models/0.6b-16bit.gguf"
  ln -sf gguf/Qwen3-0.6B-Q4_K_M.gguf "$ROOT/models/0.6b-4bit.gguf"
}

build_llama() {
  if [ ! -d llama.cpp/.git ]; then
    git init -q llama.cpp
    git -C llama.cpp remote add origin https://github.com/ggml-org/llama.cpp
  fi
  git -C llama.cpp fetch -q --depth 1 origin "$LLAMA_COMMIT"
  git -C llama.cpp checkout -q "$LLAMA_COMMIT"
  cmake -S llama.cpp -B llama.cpp/build -DCMAKE_BUILD_TYPE=Release -DGGML_CUDA=ON \
    -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_USE_PREBUILT_UI=OFF
  cmake --build llama.cpp/build -j "$(nproc)" --target llama-server
}

echo "== vLLM $VLLM_VERSION"
[ -x vllm/bin/python ] || uv venv -q --python 3.12 vllm
uv pip install -q --python vllm/bin/python "vllm==$VLLM_VERSION" --torch-backend=auto
vllm/bin/vllm download-kernels || echo "vLLM will compile its kernels at its first start"

echo "== llama.cpp and the models"
build_llama >llama-build.log 2>&1 &
BUILD=$!
fetch_models
wait "$BUILD" || { tail -30 llama-build.log; exit 1; }

echo "== draft model for llama.cpp"
if [ ! -f models/8b-draft.gguf ]; then
  vllm/bin/python llama.cpp/convert_hf_to_gguf.py models/8b-draft-hf --target-model-dir models/8b-hf \
    --outtype bf16 --outfile models/8b-draft.partial.gguf >draft.log 2>&1 || { tail -30 draft.log; exit 1; }
  mv models/8b-draft.partial.gguf models/8b-draft.gguf
fi

echo "== prompts"
curl -fsSL -o dolly.jsonl https://huggingface.co/datasets/databricks/databricks-dolly-15k/resolve/bdd27f4d94b9c1f951818a7da7fd7aeea5dbff1a/databricks-dolly-15k.jsonl
echo "2df9083338b4abd6bceb5635764dab5d833b393b55759dffb0959b6fcbf794ec  dolly.jsonl" | sha256sum -c -
vllm/bin/python "$HERE/prompts.py" --tokenizer models/8b-hf/tokenizer.json --text dolly.jsonl --out prompts.json

{
  echo "vLLM $VLLM_VERSION"
  vllm/bin/python -c 'import torch; print(f"PyTorch {torch.__version__}")'
  echo "llama.cpp ${LLAMA_COMMIT:0:12}"
  nvcc --version | sed -n 's/.*release \([0-9.]*\).*/CUDA toolkit \1/p'
} >versions.txt
cat versions.txt
echo "ready: python3 $HERE/compare.py run --root $ROOT"
