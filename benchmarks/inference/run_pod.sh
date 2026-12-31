#!/usr/bin/env bash
# Sets the machine up and runs every baseline, without anyone watching. Start
# it with `setsid nohup bash run_pod.sh >run.log 2>&1 &` and read run.log. It
# can start again after a stop, and goes on from the rows it already has.
# AFTER_CHECK names a script to run between the quick check and the long runs,
# for other GPU work that must not overlap with the measurements.
set -uo pipefail

ROOT="${1:-/root/inference-bench}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export PATH="/usr/local/cuda/bin:$PATH"
compare() { python3 "$HERE/compare.py" "$@" --root "$ROOT"; }

bash "$HERE/setup_pod.sh" "$ROOT" || exit 1

NSYS="$(command -v nsys || find /usr/local /opt/nvidia -name nsys -type f 2>/dev/null | head -1)"
echo "== $(date -u +%H:%M) quick check on the small model"
compare run --only 0.6b --cells c1,c32 --rounds 1 --repeats 1 --results "$ROOT/quick.jsonl"
[ -z "$NSYS" ] || compare profile --nsys "$NSYS" --only 0.6b --cells c32 --results "$ROOT/quick.jsonl"

if [ -n "${AFTER_CHECK:-}" ]; then
  echo "== $(date -u +%H:%M) $AFTER_CHECK"
  bash "$AFTER_CHECK" || echo "FAILED: $AFTER_CHECK"
fi

echo "== $(date -u +%H:%M) every row, one start of each server"
compare run --rounds 1
compare report >"$ROOT/report.md"
echo "== $(date -u +%H:%M) GPU time in each step"
if [ -n "$NSYS" ]; then
  compare profile --nsys "$NSYS" --cells c1,c32
else
  echo "nsys is not installed, so only nvidia-smi's own GPU use is recorded"
fi
compare report >"$ROOT/report.md"
echo "== $(date -u +%H:%M) every row again, a second start of each server"
compare run --rounds 2
compare report >"$ROOT/report.md"
echo "== $(date -u +%H:%M) finished, see $ROOT/report.md"
