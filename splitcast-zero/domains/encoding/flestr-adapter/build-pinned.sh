#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
cargo test --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr
python3 verify-lock.py
cargo test --locked --offline --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr
