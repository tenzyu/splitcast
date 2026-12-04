# Capture verification

From the repository root:

~~~sh
python3 splitcast-zero/verification/check-boundaries.py
bash splitcast-zero/domains/capture/lease/tests/run.sh
bash splitcast-zero/adapters/obs/tests/run.sh
python3 -m unittest discover -s splitcast-zero/scenarios/osu-lazer/tests -p 'test_*.py'
python3 -m unittest discover -s splitcast-zero/verification/tests -p 'test_*.py'
cargo test --locked --manifest-path splitcast-zero/domains/capture/wayland/Cargo.toml
nix build .#checks.x86_64-linux.zero-capture
~~~

The Nix check also builds the exact proxy, OBS plugin and desktop launcher.
These are software checks. Real GPU completion, gameplay behavior and
teardown under physical faults require separate operator observations.
