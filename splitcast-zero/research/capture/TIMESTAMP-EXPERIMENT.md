# Async capture timestamp experiment

Status: source candidate, not accepted. Do not activate it or replace the running compositor without operator approval.

The operator reported Linux 7.3.4 and Jay 1.15.0. Nixfiles main 1bf89c1 selects linuxPackages_latest and unstable Jay; unstable nixpkgs e21fec321 pins Jay 1.15.0. The installed derivation and any additional patches have not been compared byte-for-byte.

## Evidence

- [Linux v7.3.4 i915 display source](https://github.com/gregkh/linux/blob/v7.3.4/drivers/gpu/drm/i915/display/intel_display.c#L6043-L6052) documents that async flip events carry the previous vblank time and sequence, not their actual event time.
- [DRM core](https://github.com/gregkh/linux/blob/v7.3.4/drivers/gpu/drm/drm_vblank.c#L1147-L1164) obtains the vblank count and time when available.
- [Jay flip handler](https://github.com/mahkoh/jay/blob/cc66acd1342d7f852d7e20120a54f19326447224/src/backends/metal/video.rs#L2407-L2427) forwards the raw timestamp and sets PF_VSYNC only for synchronous presentation.
- [Capture session](https://github.com/mahkoh/jay/blob/cc66acd1342d7f852d7e20120a54f19326447224/src/ifs/ext_image_copy/ext_image_copy_capture_session_v1.rs#L311-L330) ignores those flags and forwards the raw timestamp. It already uses Time::now_unchecked in a separate toplevel listener fallback, which is precedent for an estimate, not proof of correctness here.
- A's protocol trace observed equal timestamps before encoder input. B also produced six duplicate DTS warnings. No image identity or kernel IRQ trace establishes exact flip time.

## Candidate and limitations

Only the ext-image-copy-capture listener changes. Synchronous presentation keeps the raw DRM timestamp. Non-vsync presentation uses CLOCK_MONOTONIC at the capture listener callback, an estimate of completion time, not hardware presentation time. The optional trace log retains the raw and estimated values. No DRM ABI, scheduler, compositor-wide presentation feedback, capture admission, copy, or fence changes. This is a diagnostic candidate for the observed i915 setup, not a portable upstream policy: PF_VSYNC absence alone does not identify the driver or guarantee identical semantics on other hardware.

A late callback can occur after a subsequent synchronous flip's hardware timestamp. Transition from async to sync can therefore produce timestamp reversal. Do not clamp or relabel this as exact source presentation time. Reject the candidate if transitions regress or if monotonicity requires fabricated timestamps. A distinct media timeline or a driver-specific, bounded estimate may be required. No claim of zero DTS errors, correct A/V sync, or exact freshness until measured.

## Build only

From this directory:

```sh
nix build --impure --file package-jay-timestamp-estimate.nix --out-link result-jay-timestamp-estimate
```

This builds a separate derivation; it does not activate a system or replace the running Jay. Do not start a second compositor or restart the session as part of this command. Physical test requires a separately authorized session switch and a rollback path. Compare the original and candidate with the same capture binary and workload. Test sustained async, sustained sync, async-to-sync, sync-to-async, focus changes and source loss; keep raw time and callback time separate when tracing. Count equal and reversed presentation timestamps, mux errors, decoded cadence, A/V sync, and gameplay noninferiority. Trace is diagnostic only; use untraced runs for performance. Existing gates remain open.

Authoring verification: patch context and hunk counts checked against exact pinned Jay source; reconstructed text equals the intended edit. Nix evaluation, Rust compile and physical execution not performed.
