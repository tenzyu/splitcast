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
