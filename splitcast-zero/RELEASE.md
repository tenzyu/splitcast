# Splitcast Zero 0.1.1 — R10 lifecycle and packaging

Based on the physically exercised R10 `63f3b39a7edd30f1c366d907c86fcd8aa4598db0` and immutable v0.1.0. The R10 host Cargo dependency versions remain unchanged; only the local package version is bumped. This release is scoped to local capture, not the Splitcast product or two-host acceptance.

## Consumer

Import `overlays.splitcast-zero` from this release (or `splitcast-zero/nix/overlay.nix`). With the overlay in the consumer package set:

```nix
programs.obs-studio.plugins = [ pkgs.obs-studio-plugins.splitcast-zero ];
home.packages = [ pkgs.osu-lazer-capture ];
````

When OBS is overridden, use `pkgs.obs-studio-plugins.splitcast-zero.override { obs-studio = config.programs.obs-studio.package; }`. Do not load the manually installed trial plugin alongside the packaged plugin. Choose osu! lazer (Capture) in the application launcher. No terminal or Enter. Normal osu! is untouched. The launcher uses stock Mesa and the existing osu-lazer command, preserving the host's scoped driver settings. No capture fallback, service, public endpoint, or automatic recording/streaming.

## Lifecycle and gates

- Auto authorization is the explicit capture launch, with capture admission gated by confirmed fullscreen, unique osu! source and supported allocation. Source loss or leaving fullscreen permanently disarms. Restart the capture launcher after loss; `--stop` explicitly disarms and `--diagnostic` retains manual arm.
- Pinned protocol destruction atomically revokes admission and retains the underlying DMA-BUF until genuine completion. No synthetic release; missing/invalid completion and alias violations remain fatal. The producer must comply with Wayland backing-storage lifetime. Actual neko5 startup/close regression and gameplay/scanout/freshness are not yet verified for this revision.
- Native tests, Rust unit tests through the Nix proxy package, exact-package OBS plugin and desktop launcher builds gate publication. Prior R10 recording contained 0 near-black frames in 11,633 decoded frames; that evidence is not a physical acceptance result for v0.1.1.
- Phase4ms stays archived upstream. Rollback is an explicit previous NixOS generation. Raw media/logs remain private.
