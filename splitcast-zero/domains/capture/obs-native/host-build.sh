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
  trace=$(env -u LD_DEBUG_OUTPUT LD_DEBUG=libs obs --version 2>&1) || {
    echo 'BLOCKED: OBS loader trace failed' >&2; exit 2;
  }
  mapfile -t loaded < <(printf '%s\n' "$trace" | awk '/calling init:/ && $NF ~ /\/libobs\.so(\.[0-9]+)*$/ {print $NF}' | sort -u)
  if [[ ${#loaded[@]} != 1 || ! -f ${loaded[0]:-} ]]; then
    printf 'BLOCKED: cannot uniquely resolve loaded libobs (%s matches)\n' "${#loaded[@]}" >&2
    printf '%s\n' "${loaded[@]}" >&2
    exit 2
  fi
  ZC_OBS_RUNTIME=${loaded[0]%/lib/*}
fi
[[ "$ZC_OBS_RUNTIME" == /nix/store/*-obs-studio-"$version" ]] || { echo 'BLOCKED: runtime path/version mismatch' >&2; exit 2; }
closure=$(nix-store -qR "$root")
[[ $'\n'$closure$'\n' == *$'\n'"$ZC_OBS_RUNTIME"$'\n'* ]] || { echo 'BLOCKED: runtime not in launcher closure' >&2; exit 2; }
[[ -f "$ZC_OBS_RUNTIME/include/obs/obs-module.h" ]] || { echo 'BLOCKED: loaded OBS headers missing' >&2; exit 2; }
export ZC_OBS_RUNTIME ZC_OBS_VERSION=$version
printf 'OBS runtime: %s\n' "$ZC_OBS_RUNTIME"
exec nix develop --impure --expr '
let pkgs = (builtins.getFlake "github:NixOS/nixpkgs/9de57ddbd4f8f6001f08020a2db0187e2e499888").legacyPackages.${builtins.currentSystem};
in pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ rustc cargo gcc pkg-config python3 ffmpeg ];
  buildInputs = with pkgs; [ libglvnd simde wayland ];
}' --command bash ./build.sh
