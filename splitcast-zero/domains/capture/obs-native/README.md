# Splitcast Zero — local OBS capture

Status: original trial physically recorded on neko5 on 2026-11-30 (OBS 32.1.2, 1364x768 encoded, 60 fps). This revision changes SDR sampling and launcher/build workflow; those changes still need physical verification. Not accepted for streaming. Keep Phase4ms intact.

## Install or update the reversible trial

Run in a normal terminal with the intended OBS launcher on PATH, with OBS and osu! closed. Preserve the working Cargo.lock from the first physical build. `host-build.sh` resolves the OBS runtime closure before entering a Nix dev shell, selects its libobs headers and link target and refuses mismatches. No NixOS rebuild or flake update.

```sh
bash host-build.sh
bash uninstall.sh   # only if this trial was previously installed
bash install.sh
```

Start OBS normally (not from a separate build shell). Duplicate the existing scene collection once; disable the old Game Capture source, add `Splitcast Zero (osu! / trial)` and retain the established audio/encoder settings. Use one source instance, preview and Studio Mode off, no source filter initially. Do not enable public streaming during validation.

```sh
bash launch.sh session
```

This opens osu! through the private Wayland proxy and writes logs to the printed `/tmp/splitcast-zero-obs.*` directory. Once the local replay is fullscreen, return to the same terminal and press Enter to explicitly arm. Start recording from OBS. Stop recording, then press Enter again to disarm and close osu! normally. A Ctrl+C disarms; it is not an authorization to release a live BO. The old `launch.sh`, `launch.sh arm`, `launch.sh stop` commands remain available. On source loss or unsupported buffer/sync, restart; do not arm menus/private screens. A healthy exit reports `active=None`.

## Correctness and scope

- Original XR24 client BO (1366x768, stride 5504, Intel Y_TILED, offset 0), prior-commit bounded overlap, one active lease, implicit producer readiness, same-UID local socket, SCM_RIGHTS, read intent, EGL native fence, consumer completion before wl_buffer.release. No capture-only copy, readback or second encoder. OBS retains normal composition and A/V encode.
- No fallback to output/desktop capture. Unsupported/ambiguous layout, aliases, explicit synchronization, source loss disarm; uncertain read completion terminates the proxy without forwarding release. Do not forcibly kill the proxy while an allocation is leased.
- SDR uses the opaque GS_CS_SRGB path of obs-vkcapture v1.5.5 (`linear_sample = !gs_get_linear_srgb()`). Same FourCC/GS format pairing as OBS 32.1.2. No output range change. Physical color equivalence open.
- Import, fence creation, socket connect and up to 6ms demand wait per draw; missing demand yields no image. Multi-render per tick, static menus, preview/filter, resizing, reconnect, per-frame logs, and fence failures remain open.

## Evidence / acceptance

First successful recording: 91.413s, 5482 decoded H.264 frames, 60fps, BT.709 limited, AAC stereo 48kHz. Sorted packet PTS gaps: 1827 x 16ms, 3654 x 17ms. On decoded grayscale 160x90 with passthrough timing, max luma <=8/255 occurred in 0/1560 frames during 0–26s, 342/780 during 26–39s, 0/3060 during 39–90s, 79/82 after 90s. Menus showed intermittent black; not all dark frames imply capture failure. No source-to-encoded-frame mapping. Operator observed smooth gameplay. Screenshot reports accepted=4821 cancelled=10 active=None child=exit status:0, for a proxy lifetime not coextensive with recording.

Run the existing local analyzer with the actual files:

```sh
python3 collect.py /tmp/splitcast-zero-obs.XXXXXX/proxy.log "$HOME/.config/obs-studio/logs/ACTUAL-LOG.txt" /path/to/recording.mkv > trial-summary.json
```

Use matched Phase4ms / Zero runs of 180s, at least five alternating comparisons. Measure game Draw/Update, whole CPU/GPU engine usage, thermal/power, release gate tails, actual source identities/presentation and decoded content, Direct Scanout, Async Flip, physical audio/input latency. Preserve original checkpoint acceptance gates. PTS, hashes, screenshot FPS, successful IPC tests and a successful recording do not establish performance superiority.

## Nix integration

`plugin.nix` builds only the C plugin via `pkgs.callPackage`, using the exact same `pkgs.obs-studio` as its caller; no manual copying into the user profile for packaged installation. `ZC_OBS_PROXY` can select a packaged executable without writing into the source tree. The Rust proxy needs the successful host's Cargo.lock and fixed-output vendor hash before a reproducible Nix package is possible. Do not use a placeholder hash in the system configuration. Do not load manual and packaged modules together. Nixfiles should add an opt-in mode and preserve the Phase4ms source/launcher; no persistent service.

## Rollback

Disarm, stop recording, exit osu! and OBS normally, run `bash uninstall.sh` (manual trial only), restore previous scene collection, use `OBS_VKCAPTURE_GL_SYNC=1 osu-lazer-capture`. No system changes.

## Source

`src/main.rs` and `transport.{c,h}` implement the R4-derived lease adapter. `obs/source.c` implements OBS source. `tests/run.sh` exercises Linux IPC and shell syntax. `UPSTREAM.md` records prior decisions. The physical trial source is from the R6 continuation archive; local operator build fixes are superseded by runtime-derived dependency resolution, not silently claimed reproduced.
