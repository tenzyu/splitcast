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
cp upstream/Cargo.lock Cargo.lock
printf 'staged pinned flestr %s\n' "$pin"
