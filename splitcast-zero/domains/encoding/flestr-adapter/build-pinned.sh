#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
# Refresh only adapter-owned generated files; retain verified upstream and lock.
test -f upstream/Cargo.lock.pinned
test -d upstream/splitcast-zero-adapter/src
cp Cargo.toml.in upstream/splitcast-zero-adapter/Cargo.toml
cp -r src/. upstream/splitcast-zero-adapter/src/
cargo test --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr
python3 verify-lock.py
cargo test --locked --offline --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr
