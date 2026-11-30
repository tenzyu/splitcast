# Splitcast Zero native OBS capture — R10 baseline

This is the wire-v3 R10 working baseline. Prior experiments are historical, not installed fallback paths. No deployment, new encoder, capture-only RGB copy or CPU readback. Not accepted for production. Read [DISPLAY-PRIMARY.md](DISPLAY-PRIMARY.md) for trial and rollback, [ARCHITECTURE.md](ARCHITECTURE.md) for the ownership contract.

Build on neko5 against the actual OBS runtime with `bash host-build.sh`; copy the previously working `Cargo.lock` into this directory first. Run `bash tests/run.sh` and `python3 -m unittest discover -s tests -p 'test_*.py'`. Stop OBS/game before installing matching wire-v3 binaries. The OBS source ID and scene settings stay unchanged. Do not mix v2 and v3.

The first successful authorized acquisition establishes the retained image. A subsequent missed acquisition repeats that image without an extra capture copy. No source image is shown before acquisition or after disarm/loss/invalid ownership. Repetition is reported, not called fresh capture. One OBS source instance only; scene references to that instance may draw multiple times.

Version 0.1.2: `osu-lazer-capture` uses `launch.sh auto`, no terminal required. The capture launch authorizes the process lifetime, independent of focus/fullscreen. A unique osu! toplevel and supported DMA-BUF remain required for new frames. Unsupported layout retains the last authorized frame if still pinned; actual source loss revokes that epoch and recovers automatically on the next eligible source. `launch.sh session` remains a manual diagnostic mode.
