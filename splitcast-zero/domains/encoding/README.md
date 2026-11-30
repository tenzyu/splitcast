# Encoding

Owns native VAAPI VPP and the one-shot h264_vaapi diagnostic. The lease client
belongs to capture/lease. The NV12 pool and upstream provider integration
belong to adapters/flestr. No OBS, ICE, SSH, game launch or sender orchestration.

VPP imports the original RGB DMA-BUF, verifies re-export identity, writes
into an exclusive NV12 output, waits for vaSyncSurface, destroys the original
import and sends negotiated S. This is a trusted same-UID completion
assertion, not a synthetic kernel fence. Any uncertainty must quarantine the
source BO; no timeout permits release. The C ABI marshals VA/FFmpeg calls only.

    nix build .#zero-vpp-probe
    nix run .#zero-vpp-probe -- --isolated-game /dev/dri/renderD128
    nix run .#zero-vpp-probe -- --isolated-game /dev/dri/renderD128 --encode

Run hardware diagnostics only with the matching candidate capture launcher
in an isolated authorized replay/menu session, OBS closed. Stop on post-R
uncertainty. Record actual formats, dimensions, completion and decode evidence.
The QSV runtime on Comet Lake was unavailable; retain QSV for supported hardware
without an EOL SDK override. The earlier VPP test measured 1366x768 visible,
1376x768 coded, 3.934241 ms, one successful sample; it does not prove sustained
performance. [Previous detailed evidence](../../research/encoding-baseline.md).
