#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
# Refresh only adapter-owned generated files; retain verified upstream and lock.
source ./upstream-pin.sh
check_staged_pin
test -d upstream/splitcast-zero-adapter/src
cp Cargo.toml.in upstream/splitcast-zero-adapter/Cargo.toml
cp -r src/. upstream/splitcast-zero-adapter/src/
case "${1:-}" in
    "") profile=() ;;
    --release) profile=(--release) ;;
    *) echo "usage: $0 [--release]" >&2; exit 2 ;;
esac
cargo test "${profile[@]}" --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr
python3 verify-lock.py
cargo test "${profile[@]}" --locked --offline --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr
