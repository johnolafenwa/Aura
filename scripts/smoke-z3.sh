#!/usr/bin/env bash
# Called in the smoke test's private working directory.
set -euo pipefail
aura="$1"
solver="${aura%/*}/solver"
test -s "$solver/THIRD-PARTY-NOTICES.txt"
version="$("$solver/z3" --version | tr -d '\r')"
echo "$version"
# The macOS wheel appends its source revision.
expected='^Z3 version 5[.]3[.]3 - 64 bit( - build hashcode [[:xdigit:]]{40})?$'
if ! [[ "$version" =~ $expected ]]; then
  echo "unexpected bundled Z3 version" >&2
  exit 1
fi

cat > solver-proof.au <<'AURA'
def successor(x: int64) -> int64:
    requires x < 100
    ensures result == x + 1
    return x + 1
AURA
# Neither a CI solver, a cached result nor the built-in engine may answer.
unset AURA_SMT_SOLVER
PATH="" "$aura" verify --no-cache --engine off solver-proof.au
