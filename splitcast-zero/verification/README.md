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
profiles and all three modes; loopback has 11, remote raw has 13, and remote
with OBS has 15 resources. All 15 mount/retirement fault points are injected.

The domain architecture also checks the common local/remote capture graph,
retained commit exhaustive sequences and OBS mock retirement failure, independent
encoding pool ownership, and the receiver-local OBS graph via the real Rust
FFI with mocked native effects. Build .#zero-production for the receiver v3
contract; its check phase exercises these Python fixtures. Local authorization
receipts deliberately do not assert OBS output success. Physical GPU/OBS and
real network interoperability remain release gates.
