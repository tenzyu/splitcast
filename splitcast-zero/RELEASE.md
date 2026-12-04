# Splitcast Zero 0.1.3 — separate capture source ownership

This update extracts the structural portion of Draft #31. It moves the C
lease protocol and broker, Wayland proxy, OBS adapter, osu! launcher,
verification tools and historical research into separate source directories.

The v0.1.2 runtime implementation is preserved: capture admission and
completion, process authorization, source recovery, failure handling,
two-argument proxy CLI and installed launcher behavior are unchanged.
Only source paths, includes, build inputs, test entry points and release
metadata change. The Rust lease client, synchronous completion negotiation,
consumer quarantine, generic producer CLI and flestr integration are excluded.

Nix consumers keep the same overlay and package names. The launcher,
plugin and proxy all report package version 0.1.3. No host activation,
recording or streaming is performed by this update.

The release workflow runs the relocated native, Rust and Python tests,
builds the exact proxy/plugin/launcher and verifies the desktop entry before
publishing. Real GPU/gameplay/resize/teardown acceptance remains separate;
historical R10 success is not physical acceptance of this release.

Source baseline: v0.1.2 (69f60ef0ac3588daca9c98f6bb6c416344315542) plus
the release pipeline at 0119805795379485a18a7c4e0cbefda7d6ba9faf.
Structural source: 9491937a920256352e6bb9ad764f09766eb2faa9, with its
functional changes deliberately deferred to the next capture update.
