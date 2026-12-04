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

## Draft integration checks

`check-boundaries.py` also checks the encoding, transport, Flestr adapter and
native ICE dependency graph and their common upstream revision.
`.github/workflows/zero-encoding.yml` runs the independent crate tests,
receiver CLI interoperability, recorder tests and Nix package builds.

Those checks establish software behavior only. Capture acceptance reported by
the operator on 2026-12-04 applies to the v0.1.4 capture release; it does not
establish combined Flestr, Native ICE, game audio or production OBS acceptance.
