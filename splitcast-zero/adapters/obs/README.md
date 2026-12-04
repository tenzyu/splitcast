# OBS capture adapter

This adapter imports and renders retained capture leases. It owns its import
cache and the final native read fence, and uses the canonical protocol in
../../domains/capture/lease. It does not own the capture broker.

Run bash tests/run.sh for the cache and source regression tests.
Build the exact OBS package with the stable overlay or
nix build .#zero-obs-plugin from the repository root.
