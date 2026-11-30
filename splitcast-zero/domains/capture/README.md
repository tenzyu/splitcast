# Capture

[Ownership and failure contract](ARCHITECTURE.md).

- `lease/` owns the C wire ABI, Rust lease client, broker pin state and
  protocol/broker tests. No compositor, OBS, encoder or WAN dependency.
- `wayland/` owns producer connection, surface selection, buffer forwarding
  and deferred release. It takes an explicit app ID and producer command.
  The osu-lazer scenario supplies both. Neither component launches OBS.

Run independently from the repository root:

    bash splitcast-zero/domains/capture/lease/tests/run.sh
    cargo test --locked --offline --manifest-path splitcast-zero/domains/capture/lease/Cargo.toml
    nix build .#zero-capture-proxy

The no-read probe is `nix run .#zero-capture-lease` in an explicitly authorized
isolated producer session. It is not a physical performance test.
