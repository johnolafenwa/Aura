#!/usr/bin/env bash
# Copy only the native solver and its dependencies from the pinned wheel.
set -euo pipefail

destination="${1:?expected the solver directory}"
source_dir="${AURA_RELEASE_Z3:-}"
if [[ -z "$source_dir" ]]; then
  # Standalone packaging and CI use the same installer as release jobs.
  work_root="$(mktemp -d "${TMPDIR:-/tmp}/aura-package-z3.XXXXXX")"
  trap 'rm -rf "$work_root"' EXIT
  GITHUB_PATH='' bash scripts/install-z3.sh "$work_root"
  source_dir="$work_root/solver"
fi

mkdir -p "$destination"
cp THIRD-PARTY-NOTICES.txt "$destination/"
case "$(uname -s)" in
  MINGW* | MSYS*)
    # z3.exe links Z3 statically and the Visual C++ runtime dynamically.
    cp "$source_dir"/{z3.exe,msvcp140.dll,vcruntime140.dll,vcruntime140_1.dll} "$destination/"
    ;;
  *)
    # The installer uses a symlink into its virtual environment.
    cp -L "$source_dir/z3" "$destination/z3"
    chmod 755 "$destination/z3"
    ;;
esac
"$destination/z3" --version
