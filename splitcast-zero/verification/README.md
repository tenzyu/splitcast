# Verification

Use check-boundaries.py for source dependency and pin checks. The per-owner
build and test entry points are in the root README; they do not require
physical hardware. collect.py joins broker/consumer generations and video
evidence. host-sample.py collects host metrics for matched physical runs.

    python3 splitcast-zero/verification/check-boundaries.py
    python3 -m unittest discover -s splitcast-zero/verification/tests -p 'test_*.py'

Keep raw recordings and telemetry outside the repository. Reproduce physical
gates only with explicit authorization and an isolated replay.
