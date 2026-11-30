#!/usr/bin/env bash
# Stage only the exact user-provided source or exact upstream git revision.
set -euo pipefail
cd -- "$(dirname -- "$0")"
pin=c9eb0bfb68148d38ad9128bde56774533eb7f67e
digest=35f312345731bc28c5b43fb84c47a06a035e9fa8f753b5ff305104ba95c6706c
if [[ -e upstream ]]; then
    echo 'Refusing to replace upstream; use a fresh checkout or remove your own staging directory.' >&2
    exit 1
fi
stage=$(mktemp -d "$PWD/.upstream.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
if [[ $# == 1 ]]; then
    archive=$(realpath -- "$1")
    printf '%s  %s\n' "$digest" "$archive" | sha256sum -c -
    tar -xzf "$archive" -C "$stage"
    test -f "$stage/flestr/Cargo.lock"
    mv "$stage/flestr" upstream
elif [[ $# == 0 ]]; then
    git -C "$stage" init -q
    git -C "$stage" remote add origin https://git.yuki.rs/yuki/flestr.git
    GIT_TERMINAL_PROMPT=0 timeout 90 git -C "$stage" fetch --depth=1 origin "$pin"
    test "$(git -C "$stage" rev-parse FETCH_HEAD)" = "$pin"
    git -C "$stage" checkout -q --detach FETCH_HEAD
    mkdir "$stage/source"
    git -C "$stage" archive FETCH_HEAD | tar -xf - -C "$stage/source"
    mv "$stage/source" upstream
else
    echo "usage: $0 [flestr-pinned.tar.gz]" >&2; exit 2
fi
# Independent provenance cross-check against the supplied archive. The commit
# fetch alone must not silently select different manifest/API contents.
(
    cd upstream
    sha256sum -c <<'SUMS'
e3e20b6a0398d9fd7d23284ac71b02664d4f5f2ddfd5825e863618760b7dbd4b  Cargo.toml
1eb53495d16a6dc3201cdafa26a99317641577c1e59de79e85489d65dc3a3f6c  Cargo.lock
41652c8114de3f28e2b26fde8f57b987fb632fd18fbfe82a902b36552b473e93  crates/flestr/Cargo.toml
b0d767a6657365edcf0107c1f78cb5201cb428b3b4f9d3e52ebab758a36a3500  crates/flestr-platform/src/intel/va.rs
11b5887f5c98458974131fd6923e82ccd5fa4f7477c2628f90a80ffdf3f50aa2  crates/flestr/src/managed/sender/live.rs
SUMS
    cp Cargo.lock Cargo.lock.pinned
    mkdir splitcast-zero-adapter
    cp ../Cargo.toml.in splitcast-zero-adapter/Cargo.toml
    cp -r ../src splitcast-zero-adapter/
    # Use the upstream workspace itself. Do not nest a separately resolving
    # Cargo workspace around crates with inherited package/dependency fields.
    python3 - <<'PY'
from pathlib import Path
p = Path("Cargo.toml")
s = p.read_text()
assert s.count("members = [") == 1
p.write_text(s.replace("members = [", 'members = [\n    "splitcast-zero-adapter",', 1))
PY
)
printf 'staged pinned flestr %s\n' "$pin"
