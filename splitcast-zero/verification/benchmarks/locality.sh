#!/usr/bin/env bash
# bash locality.sh BASE/splitcast-zero/reactive CANDIDATE/splitcast-zero/reactive
# Use the same checkout of this fixture for both libraries. One warmup batch
# and seven measured batches. Allocation counts include reallocation requests.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
printf 'variant\tmode\tleaves\tbatch\troot_visits\trenders\tmounts\tupdates\tretires\tmin_ns\tmedian_ns\tmax_ns\talloc_calls\talloc_bytes\n'
for variant in base candidate; do
    src=$1
    shift
    lib="$out/lib$variant.rlib"
    rustc --edition 2024 -O --crate-type rlib --crate-name splitcast_zero_reactive "$src/src/lib.rs" -o "$lib"
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--cfg count_alloc); fi
        rustc --edition 2024 -O "${flags[@]}" --extern "splitcast_zero_reactive=$lib" "$here/locality.rs" -o "$out/bench"
        "$out/bench" | awk -v v="$variant" -v m="$mode" '{print v "\t" m "\t" $0}'
    done
done
