#!/usr/bin/env bash
# Stage only the exact user-provided source or exact upstream git revision.
set -euo pipefail
cd -- "$(dirname -- "$0")"
source ./upstream-pin.sh
root=$PWD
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
    source_dir="$stage/flestr"
elif [[ $# == 0 ]]; then
    git -C "$stage" init -q
    git -C "$stage" remote add origin https://git.yuki.rs/yuki/flestr.git
    GIT_TERMINAL_PROMPT=0 timeout 90 git -C "$stage" fetch --depth=1 origin "$pin"
    test "$(git -C "$stage" rev-parse FETCH_HEAD)" = "$pin"
    git -C "$stage" checkout -q --detach FETCH_HEAD
    mkdir "$stage/source"
    git -C "$stage" archive FETCH_HEAD | tar -xf - -C "$stage/source"
    source_dir="$stage/source"
else
    echo "usage: $0 [flestr-pinned.tar.gz]" >&2; exit 2
fi
# Independent provenance cross-check against the supplied archive. The commit
# fetch alone must not silently select different manifest/API contents.
(
    cd "$source_dir"
    printf '%s  %s\n' "$lock_sha" Cargo.lock | sha256sum -c -
    sha256sum -c <<'SUMS'
c3c538478798a72ae109e2ae282f22b2ab573956df43b426d965538b1ca75773  Cargo.toml
6b8e8bce0d86f55b88f08933dcd560be9fdc487749e50f16323d8ae411cd1fd5  crates/flestr/Cargo.toml
b0d767a6657365edcf0107c1f78cb5201cb428b3b4f9d3e52ebab758a36a3500  crates/flestr-platform/src/intel/va.rs
dd97dc6cc5379ab299c143c2b0cb9b28774436c900d8bb8cc63d5567667e4ac7  crates/flestr/src/managed/sender/live.rs
SUMS
    cp Cargo.lock Cargo.lock.pinned
    mkdir splitcast-zero-adapter
    cp "$root/Cargo.toml.in" splitcast-zero-adapter/Cargo.toml
    cp -r "$root/src" splitcast-zero-adapter/
    # Use the upstream workspace itself. Do not nest a separately resolving
    # Cargo workspace around crates with inherited package/dependency fields.
    python3 - <<'PY'
from pathlib import Path
p = Path("Cargo.toml")
s = p.read_text()
assert s.count("members = [") == 1
p.write_text(s.replace("members = [", 'members = [\n    "splitcast-zero-adapter",', 1))
PY
    printf '%s\n' "$pin" > .splitcast-pin
)
# Publish only a completely verified and staged source tree.
mv -T -- "$source_dir" upstream
check_staged_pin
printf 'staged pinned flestr %s\n' "$pin"
