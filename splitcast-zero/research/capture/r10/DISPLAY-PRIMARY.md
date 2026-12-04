> Historical R10 procedure retained from v0.1.2. Commands below refer to its original source layout. Current build entry points are in the [capture domain](../../../domains/capture/README.md), [OBS adapter](../../../adapters/obs/README.md) and [osu! scenario](../../../scenarios/osu-lazer/README.md).

# R10 physical trial (not production acceptance)

## Fastest useful test

Close OBS and osu!, retain working R9/R8 and Phase4ms directories and their matching plugin. Copy the known-good Cargo.lock into this worktree. `bash host-build.sh && bash uninstall.sh && bash install.sh` builds against the loaded OBS runtime and swaps the trial module; restart OBS. This changes only the manually installed trial, not system NixOS configuration. Select the existing Splitcast Zero source; no scene/encoder/audio changes. Use local recording, not public streaming.

First use stock Mesa, explicitly diagnostic: `ZC_ALLOW_STOCK_POOL=1 ZC_TRACE=0 bash launch.sh session`. For normal gameplay without capture keep the session unarmed; compare the same warmed replay to native osu! without proxy and then arm. Start recording after a valid image is visible. If gameplay spikes or startup/teardown failure occur, disarm, close game, and roll back explicitly to the previous working generation (older experiments are archived). Do not claim zero interference with four-slot Mesa. `ZC_TRACE=1` on both proxy and OBS only in a short diagnosis, then `ZC_TRACE=0` for performance. Launch OBS with `ZC_TRACE=0 obs` (or `ZC_TRACE=1 obs --verbose` for diagnostic logs).

## Optional game-only Mesa reserve build

The current repository nixpkgs pins map to Mesa 26.1.8 (stable `f68407657ad294471eb4b2e65d193df26edf729f`) and 26.3.1 (unstable `9de57ddbd4f8f6001f08020a2db0187e2e499888`). These are repository facts, not proof of the installed game driver. Inspect `/proc/GAME_PID/maps` for `libEGL_mesa`, `iris_dri`, `libgallium` on an existing unmodified game. Determine matching source revision first. For example, **only if the stable Mesa matches**:

```sh
nix build --impure --out-link mesa-reserve-result --expr '
  let pkgs = (builtins.getFlake "github:NixOS/nixpkgs/f68407657ad294471eb4b2e65d193df26edf729f").legacyPackages.${builtins.currentSystem};
  in import ./mesa-reserve.nix { inherit pkgs; }
'
ZC_MESA_RESERVE="$PWD/mesa-reserve-result" ZC_TRACE=0 bash launch.sh session
```

No NixOS rebuild, no driver change to Jay or OBS. The proxy sets the patched Mesa manifest and DRI path only on the spawned game. The build is unexecuted in the author environment and may be expensive. Verify the actual child loader using `rg 'libEGL_mesa|iris_dri|libgallium' /proc/GAME_PID/maps` (the proxy log prints `ZC_GAME_PID`; use the actual game PID if its launcher spawns a child). Reject the run if the mapped libraries are not from the chosen output. No automatic fallback to another driver is evidence. With `ZC_MESA_POOL_TRACE=1` only on short diagnostic runs, `ZC_MESA_POOL_EXHAUSTED` reports Mesa's actual no-unlocked-buffer slow path; the log can perturb timing. For performance omit that environment variable. Compare unarmed reserve-only to unarmed stock to detect changed display queue behavior before attributing improvement to retention.

## Evidence and inherited acceptance

Preserve exact commits, loaded libraries, Cargo.lock, OBS/Jay/game versions and settings. `python3 host-sample.py --out /tmp/zc-r10-UNIQUE --label PHASE --seconds 180` captures raw CPU/RSS and accessible GPU/thermal counters. Use `--gpu-top` optionally without privilege escalation. Record actual gameplay Draw/Update distributions, panel/KMS and async flip evidence, input/audio and temperature/frequency. Record proxy log (printed private directory), OBS full log, and local MKV. `python3 collect.py PROXY_LOG OBS_LOG RECORDING > summary.json` reports acquired/repeated ticks, mixed generations, pool slow path and Near-black frame indices; no recording argument means logs only. Full trace required for source joins. Near-black is a detector, not proof of source miss. Source tick is not encoded-frame mapping. Broker `deferred_releases` is not blocked dispatch; `ready_releases` counts dequeue eligibility, not physical socket flush. `pin_high_water` must remain <=2. Fatal, unsafe reuse, unbounded hold count or source-loss leakage reject immediately.

Inherited formal gates unchanged: matched warmed 180 s OFF/ON/OFF phases, >=5 alternating comparisons, less gameplay interference and total CPU/GPU cost than Phase4ms, fresh 60fps fidelity with repeat accounting, Direct Scanout/async flip/input/audio not regressed, Draw near480, Update P05 >=90% matched OFF provisional, gameplay p99 increment <=1ms. R8/R9 are diagnostic comparisons. Do not treat zero black in a short sample, native C tests, or successful build as acceptance. No public streaming, persistent activation, privilege changes, or raw evidence publication. Roll back matching plugin and proxy together; wire v2/v3 cannot mix.

For normal v0.1.2 use the packaged `osu-lazer-capture` desktop entry. `--diagnostic` retains manual arm; `--stop` explicitly revokes authorization. Window/focus/fullscreen transitions never revoke ARM. Source loss or pinned destruction suspends only the selected source epoch; reacquisition is automatic when a compatible unique source publishes. Collect the private proxy log from /tmp/splitcast-zero-obs.*.
