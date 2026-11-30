#!/usr/bin/env bash
set -euo pipefail
if [[ -n "${ZC_MESA_RESERVE:-}" ]]; then
    root=$(readlink -f -- "$ZC_MESA_RESERVE")
    manifest=$root/share/glvnd/egl_vendor.d/50_mesa.json
    [[ "$root" == /nix/store/* && -f "$root/share/zc-mesa-reserve" && -f "$manifest" && -f "$root/lib/dri/iris_dri.so" ]] ||
        { echo 'BLOCKED invalid isolated Mesa reserve' >&2; exit 2; }
    export __EGL_VENDOR_LIBRARY_FILENAMES="$manifest"
    export LIBGL_DRIVERS_PATH="$root/lib/dri"
    printf 'ZC_MESA_RESERVE %s\n' "$root" >&2
elif [[ "${ZC_ALLOW_STOCK_POOL:-}" != 1 ]]; then
    echo 'BLOCKED choose isolated Mesa reserve or explicitly allow stock-pool diagnostic' >&2
    exit 2
fi
exec osu-lazer "$@"
