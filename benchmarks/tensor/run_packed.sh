#!/usr/bin/env bash
# Times the packed matrices of a GGUF model on the GPU device, once for
# each shape of a warp's tile and for each number of tokens from which a
# product unpacks the matrix. Pass the path of the file. `packed.au` says
# what the rows are.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
AURA="${AURA:-$ROOT/target/release/aura}"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT

"$AURA" build -o "$OUT/packed" "$HERE/packed.au" >/dev/null
echo "== the defaults"
"$OUT/packed" "$1" gpu
for tile in 1x8 2x8 4x4 4x8 8x4 2x16; do
  echo "== tile $tile, never unpacking"
  AURA_TENSOR_PACKED_TILE="$tile" AURA_TENSOR_UNPACK_FROM=0 "$OUT/packed" "$1" gpu
done
echo "== always unpacking"
AURA_TENSOR_UNPACK_FROM=1 "$OUT/packed" "$1" gpu
