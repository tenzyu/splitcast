#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
: "${ZC_OBS_RUNTIME:?use host-build.sh}" "${ZC_OBS_VERSION:?use host-build.sh}"
for cmd in cc cargo pkg-config ldd; do command -v "$cmd" >/dev/null || { echo "missing $cmd" >&2; exit 2; }; done
pc=$(find "$ZC_OBS_RUNTIME" -name libobs.pc -print -quit)
[[ -n "$pc" ]] || { echo 'BLOCKED: libobs.pc missing' >&2; exit 2; }
export PKG_CONFIG_PATH="$(dirname "$pc"):${PKG_CONFIG_PATH:-}"
pkg-config --exists "libobs = $ZC_OBS_VERSION" egl gl
pkg-config --modversion libobs egl gl
inc=$(pkg-config --variable=includedir libobs)
[[ -f "$inc/obs-module.h" ]] || inc="$inc/obs"
[[ -f "$inc/obs-module.h" ]] || { echo 'BLOCKED: obs-module.h missing' >&2; exit 2; }
lease=../../domains/capture/lease
mkdir -p build
cargo build --release --locked --offline --manifest-path reconcile/Cargo.toml --target-dir build/rust
cc -std=c11 -O2 -fPIC -shared -Wall -Wextra -I"$lease" -I"$inc" \
  $(pkg-config --cflags libobs egl gl) obs/source.c obs/import_cache.c obs/native_fence.c "$lease/lease_protocol.c" build/rust/release/libsplitcast_zero_obs_reconcile.a -ldl -lpthread -lm -lrt -lutil -o build/splitcast-zero-obs.so \
  -L"$ZC_OBS_RUNTIME/lib" $(pkg-config --libs libobs egl gl) \
  -Wl,-rpath,"$ZC_OBS_RUNTIME/lib" -Wl,-z,defs
linked=$(ldd build/splitcast-zero-obs.so | awk '$1 ~ /^libobs\.so/ {print $3}')
printf 'Linked libobs: %s\n' "$linked"
[[ "$linked" == "$ZC_OBS_RUNTIME"/lib/* ]] || { echo 'BLOCKED: libobs closure mismatch' >&2; exit 2; }
bash tests/run.sh
