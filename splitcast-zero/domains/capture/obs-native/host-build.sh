#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
# Resolve the actual launcher before entering a different package set.
obs_bin=$(readlink -f -- "$(command -v obs)")
case "$obs_bin" in /nix/store/*/bin/*) ;; *) echo "BLOCKED: OBS is not a Nix store launcher: $obs_bin" >&2; exit 2;; esac
root=${obs_bin%/bin/*}
version=$(obs --version | sed -nE 's/^OBS Studio - ([0-9]+\.[0-9]+\.[0-9]+).*$/\1/p' | head -n1)
[[ -n "$version" ]] || { echo 'BLOCKED: cannot identify OBS runtime version' >&2; exit 2; }
if [[ -z ${ZC_OBS_RUNTIME:-} ]]; then
  mapfile -t candidates < <(nix-store -qR "$root" | while IFS= read -r p; do
    [[ "$p" == *-obs-studio-"$version" ]] || continue
    [[ -f "$p/include/obs/obs-module.h" && -d "$p/lib" ]] && printf '%s\n' "$p"
  done)
  [[ ${#candidates[@]} == 1 ]] || { printf 'BLOCKED: expected one OBS %s runtime with headers; found %s\n' "$version" "${#candidates[@]}" >&2; exit 2; }
  ZC_OBS_RUNTIME=${candidates[0]}
fi
[[ "$ZC_OBS_RUNTIME" == /nix/store/*-obs-studio-"$version" ]] || { echo 'BLOCKED: runtime path/version mismatch' >&2; exit 2; }
closure=$(nix-store -qR "$root")
[[ $'\n'$closure$'\n' == *$'\n'"$ZC_OBS_RUNTIME"$'\n'* ]] || { echo 'BLOCKED: runtime not in launcher closure' >&2; exit 2; }
export ZC_OBS_RUNTIME ZC_OBS_VERSION=$version
printf 'OBS runtime: %s\n' "$ZC_OBS_RUNTIME"
exec nix develop --impure --expr '
let pkgs = (builtins.getFlake "github:NixOS/nixpkgs/9de57ddbd4f8f6001f08020a2db0187e2e499888").legacyPackages.${builtins.currentSystem};
in pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ rustc cargo gcc pkg-config python3 ffmpeg ];
  buildInputs = with pkgs; [ libglvnd simde wayland ];
}' --command bash ./build.sh
