# Splitcast Zero — R8 native capture PoC

R7 recorded successfully on the selected physical host. R8 restructures ownership and removes the dependency of demand on a future commit. It is a reversible candidate, not performance-accepted. See [ARCHITECTURE.md](ARCHITECTURE.md) for exact responsibilities, decisions and known limitations.

## Install / trial

Keep the working R7 directory and its Cargo.lock. Close OBS and osu!, extract R8 in a separate directory, copy the existing lockfile, and use the intended OBS launcher on PATH. R8's plugin and proxy MUST be rebuilt and installed together (wire v2). No NixOS rebuild, flake update or separate OBS install.

```sh
bash host-build.sh && bash uninstall.sh && bash install.sh
```

Start OBS normally and select the existing `Splitcast Zero (osu! / trial)` source in a duplicated scene collection. Preserve the tested SDR NV12/BT.709 limited encoder and audio settings. Start with one instance, no filters, preview and Studio Mode off; test repeats/preview separately. Use the same single-terminal flow:

```sh
bash launch.sh session
```

Fullscreen the game, press Enter to explicitly arm, record locally, stop recording, press Enter to disarm, then close the game normally. Do not publish media or stream publicly during validation. The launcher prints a local evidence directory. Ordinary use disables per-frame logs; for a diagnostic session launch both components with trace enabled:

```sh
ZC_TRACE=1 ZC_DEMAND_WAIT_MS=2 obs --verbose
# Separate terminal, same session launcher:
ZC_TRACE=1 bash launch.sh session
```

If 2ms causes misses, a 6ms diagnostic control is available with `ZC_DEMAND_WAIT_MS=6` on OBS. A deadline never permits a read after expiration. Start with the same local replay for each comparison. Preserve the log paths, collect using:

```sh
python3 collect.py /tmp/splitcast-zero-obs.XXXXXX/proxy.log \
  "$HOME/.config/obs-studio/logs/ACTUAL-LOG.txt" /path/to/recording.mkv > trial-summary.json
```

Compare against R7 and Phase4ms under the original acceptance contract. R8 still does not prove actual source-to-encoded-frame identity or presentation timing. No successful local synthetic result is a physical performance pass.

## Rollback

Disarm, stop recording, close game and OBS normally. From the saved working R7 directory run `bash uninstall.sh && bash install.sh` (its already-built matching .so); use its matching proxy and launcher, or uninstall R8 and restore Phase4ms using `OBS_VKCAPTURE_GL_SYNC=1 osu-lazer-capture`. Never mix the old/new protocol halves. No source or system settings are changed by this package.

## Scope

One selected osu! surface, XR24 1366x768, stride 5504, Intel Y_TILED, no explicit sync, one live read lease, no separate capture copy/readback/encoder. Latest-ready live allocation selection changes R7's prior-commit admission and needs physical interference verification. No capture on released BO. Single-source tick coherence only; source miss may still be black. Cache maximum four import objects with retained FD pins; no contents cache. R8 is intended to grow toward two-host integration PoCs before any Splitcast product generalization.

R7's successful recording and subsequent second recording are documented in `verification.txt`; raw media and host logs remain private. `plugin.nix` builds against caller's exact OBS package. Reproducible Rust Nix packaging still requires the working lockfile and vendor hash.

## Display-primary diagnostic candidate

See [DISPLAY-PRIMARY.md](DISPLAY-PRIMARY.md) for controlled latest/prior comparison and trace interpretation. Default selection retains R8 behavior.
