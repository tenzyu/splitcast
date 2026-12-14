# Computational-model benchmark

Baseline: 2c74ec699234c9a88c5a2a5df88618e1d2a6262b. Candidate:
the code in this commit. Same Threadripper 1950X, x86_64, Rust toolchain
and optimized host fixture, no physical GPU or ICE traffic. The first
three paired runs alternated executable order without affinity, then
three more pairs ran on CPU 2 (chosen by a brief idle sample). Other builds
were running: even the pinned CPU was not isolated. The baseline executable
and candidate were compiled independently against their corresponding
reactive library. Do not interpret these timings as a stable speedup or
a physical frame-latency measurement. The counter values are deterministic.

From each checkout (set ROOT to its splitcast-zero directory, FIXTURES
to this benchmark directory; use the repository's pinned dev toolchain):

    cd "$ROOT"
    cargo build --release --locked --offline --manifest-path reactive/Cargo.toml
    LIB=$(find reactive/target/release/deps -name 'libsplitcast_zero_reactive-*.rlib' | head -1)
    rustc --edition 2024 -C opt-level=3 --extern splitcast_zero_reactive="$LIB" \
      -L dependency=reactive/target/release/deps "$FIXTURES/control-plane.rs" -o /tmp/zc-time
    rustc --edition 2024 -C opt-level=3 --cfg count_alloc --extern splitcast_zero_reactive="$LIB" \
      -L dependency=reactive/target/release/deps "$FIXTURES/control-plane.rs" -o /tmp/zc-alloc

Use separate fresh targets or identify the correct library if multiple
rlibs exist. Each executable warms up 100 operations and measures 7
batches per workload. The allocation counter measures allocation and
reallocation requests, not peak memory. Time and allocation instrumented
runs are separate. Each row in results.tsv aggregates the median of
within-run medians (or deterministic counts) and the min/max of those
medians across paired runs.

For the actual OBS C adapter with mock graphics/protocol boundaries:

    cargo build --release --locked --offline --manifest-path adapters/obs/reconcile/Cargo.toml \
      --target-dir adapters/obs/build/rust
    cc -std=c11 -O2 -Wall -Wextra -Werror -Idomains/capture/lease \
      -Iadapters/obs/obs -Iadapters/obs/tests/stubs adapters/obs/obs/import_cache.c \
      "$FIXTURES/obs-source.c" adapters/obs/build/rust/release/libsplitcast_zero_obs_reconcile.a \
      -ldl -lpthread -lm -lrt -lutil -o /tmp/zc-obs-bench

The modes are same tick, capture miss, and replacement. Each uses 10,000
renders, one warm-up batch and one timed batch. These measurements include
mock OS operations such as open/stat/eventfd; the OBS and GPU functions
are mocks. The unpinned and pinned samples have conflicting latency
directions: no statistically defensible physical performance conclusion.

Control-plane allocation counts per operation changed:
unchanged derived graph 106 to 50; leaf update 134 to 79; readiness-only
poll 2 to 0; 12-node toggle 131.5 to 131. Clean flush and typed handle lookup
remain allocation-free. The unchanged desired graph no longer enters
validation or native commit (tested by counters). An actual pending
readiness test additionally verifies that the independent branch starts,
so the pending workload is not necessarily the same set of native effects
as the previous globally blocking implementation.

## Generation migration

[generations.tsv](generations.tsv) records the separate optimized candidate
versus baseline 6f894e926429c146ac1eb6a2a586c0636c53b3ba control-plane
binaries, with identical existing fixture and Rust 1.99.1. The control-plane
batches were not CPU-isolated; concurrent builds and frequency changes may
affect timings. Counts are instrumentation results, not timing estimates.
The OBS mock pairs alternated execution order on one permitted CPU, three
times, 10,000 renders per mode; baseline adapter binary was rebuilt for
the preceding computational model commit (the examples-only intervening
change did not touch the adapter or runtime implementation).

Identical dirty declarations and readiness-only polling preserve the
50 and 0 allocation counts respectively. Leaf update (79 to 81) and
12-node toggle (131 to 135) have extra control-plane allocations;
lookup and healthy observation also cost more. The first candidate
poll took about 6 us and allocated four times; the optimized readiness
continuation takes about 1.18 us and allocates zero times. The OBS
mock timings vary widely across paired runs. These results do not
establish performance noninferiority, and the candidate is not a
release-approved replacement. No physical GPU or real network work
was measured.

## Resumed generation migration (2026-12-10)

[resume-comparison.tsv](resume-comparison.tsv) contains every within-run
summary from the actual private benchmark profile. All three executables
were built with the realized zero-encoding Rust 1.95.0 toolchain, identical
control-plane.rs and optimization level 3, and separate fresh target
directories. Variants are original (6f894e926429c146ac1eb6a2a586c0636c53b3ba),
previous (59494971d2a621d33962c80966523dee78619ad2), and this candidate.
The process reported Cpus_allowed_list: 0; the profile's worker admission
excludes other build/execution workers, not every process or interrupt
on the host. No hardware performance inference is made.

To reproduce, realize the pinned toolchain first, prepare the three
checkouts and set their paths as ORIGINAL, PREVIOUS and CANDIDATE.
Use an unused output directory OUT, on the same machine.
Submit the following sequence in one benchmark-profile job, with the
toolchain already on PATH (do not invoke a build worker from within it):

    set -euo pipefail
    mkdir "$OUT"
    grep Cpus_allowed_list /proc/self/status
    rustc --version
    for variant in original previous candidate; do
      case "$variant" in
        original) root="$ORIGINAL";;
        previous) root="$PREVIOUS";;
        candidate) root="$CANDIDATE";;
      esac
      target="$OUT/target-$variant"
      cargo build --release --locked --offline \
        --manifest-path "$root/splitcast-zero/reactive/Cargo.toml" --target-dir "$target"
      lib=$(find "$target/release/deps" -name 'libsplitcast_zero_reactive-*.rlib' -print -quit)
      for kind in time alloc; do
        args=()
        if [ "$kind" = alloc ]; then args+=(--cfg count_alloc); fi
        rustc --edition 2024 -C opt-level=3 "${args[@]}" \
          --extern "splitcast_zero_reactive=$lib" -L "dependency=$target/release/deps" \
          "$CANDIDATE/splitcast-zero/verification/benchmarks/control-plane.rs" \
          -o "$OUT/$variant-$kind"
      done
    done
    for round in 1 2 3; do
      case "$round" in
        1) variants="original previous candidate";;
        2) variants="candidate original previous";;
        3) variants="previous candidate original";;
      esac
      for variant in $variants; do
        for kind in time alloc; do
          "$OUT/$variant-$kind" >"$OUT/$variant-$kind-$round.tsv"
        done
      done
    done

Compare the median of the three medians, not a single minimum. The
healthy observation pass no longer constructs a Stamp or resolves the
same logical index multiple times: it walks the actual generation IDs
and still validates external stamps at the public event boundary.
It improves from 638.68 ns (original) and 1344.51 ns (previous) to
258.60 ns per fixture operation. Allocation counts of the candidate equal
the previous generation runtime. Clean flush, typed lookup and pending
readiness polling allocate nothing. Typed lookup, leaf update, toggle and
some chain workloads remain slower than the original. Extra physical
index resolution is a control-plane cost, not part of the per-frame
native scheduling loop. Strict performance noninferiority is not met;
physical OBS and GPU performance remain unverified.

## Per-component edit cost

Use two checkouts with the same toolchain. From the current repository root:

    git worktree add --detach ../splitcast-before 43e46f10d17c16d9fb647acdfb9207d56a83e13e
    bash splitcast-zero/verification/benchmarks/locality.sh ../splitcast-before/splitcast-zero/reactive splitcast-zero/reactive

Each independently keyed child subscribes to its own State, exports () and
updates one inert host in place. The fixture changes the last child and
checks the resulting host id and value, counts all callbacks and checks
certified teardown. Seven batches follow an unmeasured warmup. Times and
allocator requests use separate optimized binaries. root_visits counts
iterations of the user's root loop, not internal tree comparisons.

| Children | Root visits before / after | Allocation calls before / after | Requested bytes before / after |
| ---: | ---: | ---: | ---: |
| 16 | 16 / 0 | 99 / 21 | 11,040 / 3,192 |
| 256 | 256 / 0 | 1,251 / 22 | 132,104 / 3,216 |
| 4,096 | 4,096 / 0 | 19,647 / 22 | 2,089,992 / 3,216 |
| 65,536 | 65,536 / 0 | 313,850 / 22 | 33,381,440 / 3,216 |

Both variants rendered one child and performed one update, zero mounts
and zero retirements per edit. Counts were reproduced in the private
loopback sandbox. Timings in that shared environment are diagnostic.
This measures steady edits. It excludes upfront indexing, topology
validation, pending operations, teardown, arbitrary root computation and
all media work. It does not establish general performance noninferiority.
