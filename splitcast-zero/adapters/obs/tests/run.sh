#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
lease=../../domains/capture/lease
cargo build --release --locked --offline --manifest-path reconcile/Cargo.toml --target-dir build/rust
archive=build/rust/release/libsplitcast_zero_obs_reconcile.a
bin=$(mktemp); trap 'rm -f "$bin"' EXIT
cc -std=c11 -O2 -Wall -Wextra -Werror -I"$lease" obs/import_cache.c tests/test_cache.c -o "$bin"
"$bin"
cc -std=c11 -O2 -Wall -Wextra -Werror -I"$lease" -Itests/stubs obs/import_cache.c tests/test_source.c "$archive" -ldl -lpthread -lm -lrt -lutil -o "$bin"
"$bin"
for f in host-build.sh build.sh install.sh uninstall.sh; do bash -n "$f"; done
