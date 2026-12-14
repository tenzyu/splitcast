# Capture verification

From the repository root:

~~~sh
python3 splitcast-zero/verification/check-boundaries.py
bash splitcast-zero/domains/capture/lease/tests/run.sh
bash splitcast-zero/adapters/obs/tests/run.sh
python3 -m unittest discover -s splitcast-zero/scenarios/osu-lazer/tests -p 'test_*.py'
python3 -m unittest discover -s splitcast-zero/verification/tests -p 'test_*.py'
cargo test --locked --offline --manifest-path splitcast-zero/domains/capture/lease/Cargo.toml
cargo test --locked --manifest-path splitcast-zero/domains/capture/wayland/Cargo.toml
nix build .#checks.x86_64-linux.zero-capture
~~~

The Nix check also builds the Rust lease client/probe, exact proxy, OBS
plugin and desktop launcher. The Rust package builds run their unit tests.
These are software checks. Real GPU completion, gameplay behavior and
teardown under physical faults require separate operator observations.
The operator reported real-machine verification and approved this capture
promotion on 2026-12-04 JST; no raw log or numerical result was supplied.
See the release notes for the scope of that report.

## Reproducible development tools

Use the locked Zero toolchain rather than an unrelated global compiler:

    nix develop .#zero-encoding
    rustfmt --version
    cargo clippy --version
    tlc -workers 2 -config Model.cfg Model.tla

The shell provides FFmpeg, PipeWire tools and diagnostic/benchmark tools.
`checks.x86_64-linux.zero-devshell-tools` checks the shell's tool availability.
Formatting, linting and model-checking a specific crate or model are separate
checks; tool availability alone is not evidence of passing them.

On a sandbox worker, realize `.#devShells.x86_64-linux.zero-encoding`
through its build queue first. Run both endpoints of each network fixture
in a single private loopback job. Use a CPU-affine benchmark job with
exclusive admission for measurements. Keep logs, Python caches and Cargo
targets outside the checkout used for portability checks.

## Draft integration checks

`check-boundaries.py` also checks the encoding, transport, Flestr adapter and
native ICE dependency graph and their common upstream revision.
`.github/workflows/zero-encoding.yml` runs the independent crate tests,
receiver CLI interoperability, recorder tests and Nix package builds.

Those checks establish software behavior only. Capture acceptance reported by
the operator on 2026-12-04 applies to the v0.1.4 capture release; it does not
establish combined Flestr, Native ICE, game audio or production OBS acceptance.


## Product candidate

Run from the repository root:

    cargo test --release --locked --offline --manifest-path splitcast-zero/reactive/Cargo.toml
    cargo test --release --locked --offline --manifest-path splitcast-zero/scenarios/native-ice/Cargo.toml
    python3 -m unittest discover -s splitcast-zero/scenarios/native-ice/tests -p 'test_*.py'

The same declarative graph is exercised by both profiles, three modes,
all startup and retirement fault points, and pending readiness/retirement.
The runtime tests exhaust 4096 six-step affine command sequences. These
are executable finite tests, not a proof of all possible interleavings.
The managed worker handshake test is opt-in and needs UDP loopback.
See PRODUCT.md for the physical gates.


The desired-state interface tests also check declaration-order independence,
startup and retirement cycle rejection before effects, scope identity,
pending readiness/retirement, and order-only policy changes without host
recreation. The native composition tests exercise the exact production
declaration and require exactly two evaluations for an entire session.


The resource contract tests require callbacks to receive committed props and
inputs, reject invocation before graph settlement, enforce one foreground task
invocation per mounted generation, and preserve the actual dependency graph
on health drift or panic. The same session declaration is exercised in both
profiles and all three modes; loopback has 12, remote raw has 14, and remote
with OBS has 16 resources. All 16 mount/retirement fault points are injected.
The local OBS authorization scenario has four resources.

The domain architecture also checks the common local/remote capture graph,
retained commit exhaustive sequences and OBS mock retirement failure, independent
encoding pool ownership, and the receiver-local OBS graph via the real Rust
FFI with mocked native effects. Build .#zero-production for the receiver v3
contract; its check phase exercises these Python fixtures. Local authorization
receipts deliberately do not assert OBS output success. Physical GPU/OBS and
real network interoperability remain release gates.

## Resumed generational verification

See [the finite TLA+ model and trace-refinement results](model/README.md)
and [the paired control-plane measurements](benchmarks/README.md#resumed-generation-migration-2026-12-10).
Run both ends of the FFmpeg and managed-worker tests under the loopback
execution profile. Use ZC_REQUIRE_RECORDER_TCP=1 so the TCP regression
cannot silently skip. The pinned upstream ICE CLI uses AF_NETLINK through
if-addrs even for explicit bind addresses; its interoperability test does
not pass in the current loopback profile.

The candidate retains 16 syntactic lifecycle predicates (15 active with
remote OBS), compared with 24 in the original adapter. The software checks
do not certify remote abort completion, arbitrary native worker cleanup,
or physical GPU/capture acceptance. Strict control-plane performance
noninferiority is not met for all workloads. The release remains gated.

### Executed validation for the resumed candidate

Code commit: 1ebbbf730f42c179ae74224c2c05611db5d689ef.

- TLC 1.7.4: 93,983 generated states, 7,586 distinct states, no
  invariant or conditional-liveness violation in three finite models.
- Independent reference interpreter: 7,203 matching completion traces.
- Reactive: 63 tests in both release and debug. Five affected Rust
  crates: 90 release tests passed before explicitly ignored tests.
  Managed UDP worker test executed separately and passed.
- Python: 16 native-ice and 5 production-graph tests passed; actual
  FFmpeg TCP fixture ran without skips. OBS C mock and Rust FFI passed.
- rustfmt checked the eleven changed Rust files. Clippy all-targets
  completed on five affected crates with warnings, not warning-free.
- CPU-affine benchmark: three rotated runs per revision, 180 summary
  rows; allocation counts unchanged from the preceding generation model.

Nix batch 73b06b0f16d7465388863697bed01b3e finished with all seven
installables successful (exit 0):

| Installable | Result |
| --- | --- |
| splitcast-zero | PASS |
| zero-obs-plugin | PASS |
| zero-production | PASS |
| checks.x86_64-linux.zero-capture | PASS |
| zero-vpp-probe | PASS |
| zero-encoder-probes | PASS |
| zero-transport-probes | PASS |

The immutable Nix build snapshot has tree
ed6d83ed50334c696e1580a3018a519bdeb6e14c. The code commit differs from it
only by verification documentation and measured benchmark TSV. The
ICE interoperability test was executed separately and failed during
AF_NETLINK interface enumeration. Package success does not waive that
failure.

Remaining native proof gaps include the journal's consuming finish
path (timeout is currently reported as a media failure, not a retained
writer retirement obligation), and audio child wait error handling.
The remote abort protocols still lack positive remote exit receipts.
The foreground session still chooses a terminal policy on aggregate
faults; independent runtime branches are not an automatic recovery
scheduler. These are not resolved by the finite generation model.

## Ownership and completion evidence, 2026-12-14

Base 123e2bba78688b50d29dded54faf3e76a630a9f0, code
20c25e95944403242571e5497cb5392aa9bb13ec. Verification used an isolated
checkout of the preceding build snapshot with the same source patch.
The SHA-256 of `git diff 123e2bb 20c25e9` was
`2abbbd6e2528d3cff8ebf82ae20dc4c680d080d40f203d007b0fede9d7097c3d`.
The earlier journal and audio retirement gaps above apply to the base.

### Falsifiable contracts

- An external fixture could consume a shared transfer and overwrite an
  owner through Runtime::get_mut on the base. The first fixture used
  incorrect App generics. After correction, both functions compiled.
  The two reactive compile-fail doctests now reject those functions.
  Consumer mount also attempts and fails a second authorized take.
- One immutable declaration per resource evaluation owns the exclusive
  claim, props and inputs. The update fixture measures two claim calls
  and zero props clones across two declarations, a clean flush and shutdown.
  A six-node reverse-key chain enumerates 32 strict/identity patterns by
  64 edit masks. Compare generation and revision against the first strict
  edge downstream of an edited parent in all 2,048 cases.
- The [existing three finite models](model/README.md) completed with
  93,983 generated and 7,586 distinct states. The independent Rust oracle
  passed 7,203 external-completion traces. These bounds do not model native
  file durability, kernel scheduling or remote exit.
- The native fixtures inject late writer exit, a panicking worker, a
  child wait error and a missed deadline. A held channel prevents journal
  termination deterministically. Releasing it permits a join but no
  receipt. A real disposable child covers repeated reap. Resource-level
  failure injection covers every role in the remote production graph.

### Reproduction

Use the pinned zero-encoding tools. Initial nested Nix development shell
attempts failed on kernel namespace restrictions. Reused the realized
toolchain. TLC could not bind in the default worker, so loopback was
used for TLC and local socket tests. No isolation change is required.
Run the TLC commands in the model README and the following from the root.
The interop test requires ZC_TEST_RECEIVER pointing at the pinned binary.
The Python production tests require websockets and the reactive FFI module.

~~~bash
z=splitcast-zero
export CARGO_TARGET_DIR="$PWD/target/zero"
python3 "$z/verification/check-boundaries.py"
rustfmt --edition 2024 --check --config skip_children=true "$z"/reactive/src/{reconcile,resource}.rs
for c in reactive domains/evidence domains/audio adapters/flestr scenarios/native-ice \
         domains/transport adapters/obs-production adapters/obs/reconcile reactive/ffi \
         domains/capture/lease domains/capture/wayland domains/capture/control domains/encoding
do
  cargo test --release --locked --offline --manifest-path "$z/$c/Cargo.toml"
done
cargo test --locked --offline --manifest-path "$z/reactive/Cargo.toml"
cargo build --release --locked --offline --manifest-path "$z/reactive/ffi/Cargo.toml"
export ZC_REACTIVE_FFI="$CARGO_TARGET_DIR/release/libsplitcast_zero_reactive_ffi.so"
export PYTHONPATH="$PWD/$z/reactive/ffi:${PYTHONPATH:-}"
export ZC_REQUIRE_RECORDER_TCP=1
for c in adapters/obs-production scenarios/native-ice scenarios/osu-lazer verification
do
  python3 -m unittest discover -s "$z/$c/tests" -p 'test_*.py'
done
bash "$z/domains/capture/lease/tests/run.sh"
bash "$z/adapters/obs/tests/run.sh"
cargo test --release --locked --offline --manifest-path "$z/adapters/flestr/Cargo.toml" \
  actual_managed_workers_retire_after_affine_driver_transfer -- --ignored
cargo test --release --locked --offline --manifest-path "$z/domains/transport/Cargo.toml" \
  ice_cli_interop -- --ignored --nocapture
~~~

### Control-plane cost

[Raw paired sample](benchmarks/ownership.tsv). Use the benchmark README
build instructions for the base (previous) and candidate, each with a
fresh target. Three benchmark-profile rounds ran previous first, candidate
first, then previous first. Each executable has seven timed batches per
case. Compare the median of the three medians from the time binaries.
Allocation counts come from separate instrumented binaries.

| Operation | Calls before → after | Bytes before → after | Median ns before → after |
| --- | --- | --- | --- |
| Clean flush | 0 → 0 | 0 → 0 | 13.67 → 13.62 |
| One leaf update | 81 → 80 | 14960 → 13736 | 14540.89 → 14764.84 |
| Toggle 12 nodes | 135 → 118 | 23470.5 → 21710.5 | 25210.25 → 25257.84 |
| Typed lookup | 0 → 0 | 0 → 0 | 28.64 → 37.88 |
| Dirty chain of 256 | 2281 → 2281 | 157488 → 165680 | 193478.10 → 215787.67 |

The cached claim adds declaration storage. Full dirty renders and registry
scans remain. These samples do not establish performance noninferiority
or gameplay latency. No new scheduler runs in the native media loop.

### Results and remaining gates

The 13 independent Zero release test suites passed 114 tests with five
ignored. The managed UDP worker passed separately (115 total). The
reactive suite passed 67 tests in each of debug and release, including
doctests. The two counts overlap. The Python suites passed 5 production
graph, 16 native session, 5 launcher and 4 verification tests. The real
FFmpeg TCP test ran. Lease C tests, OBS mock, Rust FFI and architecture
boundaries passed. The initial formatting check reported differences.
After correction the two-file rustfmt command above passed. For the
first nine crates in the loop, `cargo clippy --all-targets --locked
--offline --manifest-path "$z/$c/Cargo.toml"` completed with warnings.

All seven Nix installables succeeded in batch
`5e350566a2cc44999a89efd35c0c693b` on snapshot tree
`501da7e7f5ed8706c014ebea8e65b65bf2a1a0e0`. The sender package check
also rejected all four unguarded CLI invocations. Reproduce with
`nix build --no-link --keep-going .#splitcast-zero .#zero-obs-plugin
.#zero-production .#checks.x86_64-linux.zero-capture .#zero-vpp-probe
.#zero-encoder-probes .#zero-transport-probes`. The source inventory
excluding verification and README/PRODUCT documentation matched the code
commit (SHA-256 `4815a2beffe3ef4149547543e8dc2c0cf9a00e6a168291f5df69cfe1f4c68f55`
over `git ls-tree -r HEAD splitcast-zero | grep -Ev 'verification|README.md|PRODUCT.md'`).

The local pinned ICE CLI test failed before nomination while enumerating
UDP interfaces (OS error 97). The [hosted transport job](https://github.com/tenzyu/splitcast/actions/runs/49215118584/job/151403652989)
ran the real pinned CLI on the code commit and passed, including
`ICE_CLI_INTEROP_OK receiver_control_eof_reaped=true`. Local reproduction
still requires a sandbox supporting upstream interface enumeration.
Three ignored Intel QSV/VAAPI probes need authorized hardware. Positive
remote exit receipts, real physical capture and fault isolation,
Triple-Zero, gameplay p99, synchronization, OBS lag and endurance remain
[release gates](../PRODUCT.md#release-gates). No promotion or activation.

For rollback revert the documentation, output composition, native
retirement and runtime commits in reverse order as a unit. The base
permits the two authority bypasses and premature retirement again.
Keep isolation enabled.


### Repository verifier

The root workspace is separate from the Zero crates. An initial offline
run lacked ureq. After `cargo fetch --locked` the default sandbox rejected
socket operations, and local loopback runs saw two-agent timeouts.
Generating caches and logs inside the checkout also polluted portability.
The hosted [verify and verify-virtual jobs](https://github.com/tenzyu/splitcast/actions/runs/49215118570)
passed all functional stages on the code commit, including native return
and local transport. Both failed the final portability check. The two
verification READMEs contained legacy machine aliases. This documentation
revision removes those references without changing the verifier. Recheck
with `cargo run --offline --locked -p splitcast-xtask -- portability`
in a clean tree, then run `verify` in a loopback-enabled environment.

## Independent receiver recording experiment

The transport crate exports RecordingSink<S> for a receiver-local host
implementing RecordingSource. Its sole method supplies a nonzero loopback
port. In a resource scope with an existing source reference, the entire
additional declaration is:

```rust
if let Some(path) = scope.read(&secondary_path) {
    scope.resource::<RecordingSink<Receiver>>("secondary", path, source.clone())?;
}
```

Here Receiver is the application's source type and secondary_path is a
State<Option<PathBuf>>. Use a fresh path in a private directory per take.
The receiver must provide an independent NUT stream per subscriber. FFmpeg
connects to that port. Detaching writes q to FFmpeg's private stdin. Closing
TCP at a byte offset inside a PCM packet previously produced a zero exit
with an undecodable file. Continue supplying data while retirement is pending.
Failure to drain within five seconds triggers kill and reap, with no publication.
A successful mux requires both streams, a clean exit, nonempty staging file
and atomic no-replace link. Duration and file size options are media limits.
An observed premature exit faults the generation even with exit code zero.

On the Linux receiver host, during an authorized isolated run, start one
release controller after the local NUT listener announcement. Use the actual
32-character lowercase hex ID printed by the receiver wrapper.

    ZC_ISOLATED_PROBE=1 splitcast-zero recordings "$RUN_ID"

Enter one decimal u64 per line. For example, 1, 1, 0, 2, 0 on separate lines
requests two takes. A repeated current value reuses the subscription. A new
positive value replaces it exclusively. Zero withdraws it. EOF, SIGINT or
SIGTERM drains the controller. The sender, primary recorder and receiver
are never stopped by this command. No frame scheduling enters the reconciler.
A cooperative sender prototype also passed its task tests but required
explicit yield points in long-running tasks and put control latency on the
sender's scheduling path.

RECORDING active=N confirms process acquisition, not media arrival.
RECORDING failed=N requires withdrawal with 0 before retrying. A failed
retirement exits with an error. RECORDING idle confirms no optional owner.
Check successful takes in ~/.local/share/splitcast-zero/runs/$RUN_ID/takes/N.mkv.
The takes directory is exclusive for this run, including after controller
exit. No restart or overwrite of earlier takes is attempted. The controller
checks the PID, working directory and listening socket inode on each new
acquisition. This assumes a trusted same-user receiver in the same Linux
network namespace with readable procfs. The check and FFmpeg connect are
separate operations, so this cannot authenticate a hostile port takeover.

Run from the repository root with private loopback and FFmpeg:

    cargo test --locked --offline --release --manifest-path splitcast-zero/reactive/Cargo.toml --test generations
    cargo test --release --locked --offline --manifest-path splitcast-zero/domains/transport/Cargo.toml secondary_recording_loopback -- --ignored --nocapture
    out=$(nix build --no-link --print-out-paths .#splitcast-zero)
    python3 splitcast-zero/scenarios/native-ice/tests/live_recordings.py "$out/bin/splitcast-zero"

The integration fixture uses a synthetic NUT listener, real TCP subscribers
and FFmpeg. Compare primary frame hashes and timestamps with uninterrupted
playback and each take's decoded audio and video with its source prefix.
Exercise duplicates, malformed input, stale PID, reattachment and active EOF.
The transport tests also cover an input stall and mid-packet detach.
The first hosted transport run at e3bef88 exposed a stop before either
stream had produced packets. Both fixtures now require ffprobe evidence
of staged A/V packets before a successful cut. The muxer flushes short
250 ms clusters. An immediate stop before media can still fail closed.
The isolated experiment does not enable production. Actual live receiver
fan-out, keyframe availability, remote storage limits, long-run A/V sync,
R10, Triple-Zero and gameplay isolation on physical hosts remain release gates.

For comparison use the same current verification/benchmarks/control-plane.rs
against 7499521 and the current library following verification/benchmarks/README.md.
The sink cases include flat render, declaration comparison, reconciliation
and, on membership changes, topology validation. They use inert native hosts.
