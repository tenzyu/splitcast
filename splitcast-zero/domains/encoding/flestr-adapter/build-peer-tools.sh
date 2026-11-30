#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
source ./upstream-pin.sh
check_staged_pin
# Use upstream's own tools for keygen, receiving and OBS NUT bridge.
args=(--release --manifest-path upstream/Cargo.toml -p flestr-cli --no-default-features --bin flestr-sender --bin flestr-receiver)
cargo build "${args[@]}"
python3 verify-lock.py
cargo build --locked --offline "${args[@]}"
