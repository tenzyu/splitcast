# Cross-backend diagnostic: OBS OpenGL acquisition pacing — 2026-11-29

Status: operator-observed local diagnostic, not Splitcast acceptance. No change to the research contract or scheduler selection.

## Reproduction and provenance

- Sender: obs-vkcapture 1.5.5, [nixfiles experiment 01cd78b](https://github.com/tenzyu/nixfiles/commit/01cd78b0d67d5f75caad69b922713ea998de3ece), sender-only patch and launcher; unchanged OBS receiver protocol.
- Intel iGPU, Jay native Wayland, osu!lazer OpenGL, 1366x768 RGBA capture. Exact running game version at final test was not independently checked.
- Initial EGL surface creation failure and earlier DMA-BUF export crash were bypassed by aligning SDL_EGL_LIBRARY with the hook's pinned libGL EGL path; ordinary GL capture then started without GLVULKAN. This is an observed workaround, not a portable proof of root cause.
- [Upstream glinject.c](https://github.com/nowrep/obs-vkcapture/blob/v1.5.5/src/glinject.c#L782-L823) blits the back buffer to a shared texture on each admitted swap; [capture_ready](https://github.com/nowrep/obs-vkcapture/blob/v1.5.5/src/capture.c#L223-L226) has no cadence gate. DMA-BUF sharing avoids a transport copy, not the acquisition blit.

## Observations

An OBS Stroke filter was removed; the operator reported a substantial improvement. The original approximately 270 Hz Draw result is confounded by that filter and must not serve as the uncapped baseline. After removal, the operator compared the same patched launcher with the acquisition rate set to 0 (uncapped) and 60:

| Mode | Draw Hz | Update frametime ms |
| --- | --- | --- |
| Uncapped | approximately 420 ±20 | 2.2 ±0.5 |
| 60 Hz slots | approximately 470 ±20 | 1.7 ±0.5 |

Representative central-value changes: +11.9% Draw rate, -22.7% Update time. These are approximate operator readings, not sample means, confidence intervals, or matched noninferiority results.

The supplied sender log contains 83 approximately five-second rate reports: unweighted arithmetic mean 59.3620 blits/s, median 60.00, range 41.17–60.12; 73/83 at least 59.00. Excluding first six reports (descriptive sensitivity check, not a predeclared warm-up) gives 59.8418. Startup and later low-rate intervals remain in the record. Counts measure blit submissions, not completion, unique decoded frames, or stream FPS. Raw logs stay private.

## Transferable findings

1. Source admission is distinct from encoder/output normalization. An event-driven absolute slot gate before surface queries and blit can keep the submission rate near 60 while avoiding a timer wakeup when a high-frequency producer already invokes the hook. Do not sleep in the game thread or queue missed slots. At most one admission per slot per capture lifetime; near a boundary two admissions can be close together. Reinitialization resets the gate.
2. This is a third trigger model (push/swap-driven), not proof that the Splitcast pull/event-loop absolute lattice beats start-to-start. The previous 57–58 fps start-to-start result has timer rounding as a plausible confounder, and OBS does not share the ext-image-copy-capture timestamp path. Do not reuse its blit counter as a source timestamp or decoded cadence.
3. Downstream compositing can dominate whole-system interference even with DMA-BUF: isolate filters/overlays and encoder work at fixed acquisition cadence. For a fixed rectangular border prefer static composition over dynamic contour processing. The Stroke observation is qualitative, not a measured per-pass cost.
4. Compare the complete resource path: game swap hook vs compositor pre-DRM-commit capture (Jay), synchronization, shared texture reuse, GPU execution/thermal budgets. Neither path is inherently noninterfering, and Jay/PipeWire acquisition frequency must be measured rather than assumed 60 Hz.

## Next use

Keep the current timestamp-first order and A/B baselines in RESEARCH-CONTRACT.md. This evidence motivates a later admission-trigger and downstream-ablation comparison only if decision-relevant. Preserve matched warmed-up OFF/ON/OFF 180 s phases; independent decoded freshness, timestamps, direct scanout, input, audio, power, thermal and production gates remain OPEN. No host activation, merge, transport change, or new acceptance threshold is implied.
