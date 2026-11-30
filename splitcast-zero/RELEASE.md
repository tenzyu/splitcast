# Splitcast Zero 0.1.0 — R10 working baseline

Status: source release candidate; operator accepted R10 as working baseline on 2026-11-30. Exact physically exercised code: `63f3b39a7edd30f1c366d907c86fcd8aa4598db0`. No runtime change to R10 in this candidate. Native C and Python regression tests rerun successfully. Raw media/logs remain private.

## Distribution contract

- Wire v3, retained original DMA-BUF, stock Mesa, one OBS instance and one encoder. No fallback injection or capture-only RGB copy. No Mesa patch by default.
- Nix consumers use the Zero module with the consumer's own pkgs and exact OBS package. Keep the separate Splitcast product input unchanged.
- The candidate Cargo.lock is derived from the pinned wl-proxy upstream workspace lock (dependency closure, excluding dev-only env_logger); it is **not** the operator's tested Cargo.lock and must pass Cargo --locked, Nix build and exact OBS ABI checks before release publication. Git dependencies are commit-pinned; provisional packaging uses builtins.fetchGit during evaluation instead of an unverified output hash.
- Known defect: closing osu! while a BO is capture-pinned triggers the intentional fail-closed fatal. Stop recording, disarm in launcher, close OBS (drains the pin), then exit osu!. Never relax the fence/ownership contract to hide it.
- Zero-black observed in one matched-identity recording, not a universal guarantee. Full gameplay/scanout/input/audio/thermal and freshness acceptance remains open; no private two-host claim.
- Phase4ms archived outside active configuration. No automatic fallback. Rollback is an explicitly selected previous NixOS generation, not a second active capture pipeline.
