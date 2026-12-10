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

On neko7, realize `.#devShells.x86_64-linux.zero-encoding` with the durable
Nix build worker first. When the isolated profiles are deployed, run socket
integration tests with `neko7-exec --profile loopback submit -- ...` and
benchmarks with `neko7-exec --profile benchmark submit -- ...`. Keep both
ends of a local network test in one job. The loopback profile has no route
to a real remote OBS/ICE peer; physical capture and network acceptance stay
separate.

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
