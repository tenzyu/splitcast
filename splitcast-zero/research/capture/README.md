# Capture — demand-driven acquisition

Historical capture experiments. The selected R10 baseline is documented in [r10/README.md](r10/README.md). Phase4ms is retired and is not an installed fallback. Current runtime owners are described in [the capture domain](../../domains/capture/README.md).

**Current direction:** [Research contract revision 2](RESEARCH-CONTRACT.md) supersedes the fixed scheduler choice below; [A/B comparison](COMPARE.md). Keep the initial candidate as a baseline.

Status: design and source-level candidate; physical acceptance open.

Scope: first establish local laziness evidence, then selected-game capture. Output capture is diagnostic only and never a fallback. Do not change Jay, activate services, expand privileges or publish media.

## Prior evidence

Operator-reported observations, 2026-11-28, not raw telemetry: encoder limit 1 fps still yielded 4,649 capture request matches in 15 s (~310/s); completion parsing was inconclusive. An 8 ms blocking sleep before surface allocation supported Draw 480 ± 10 Hz versus 300 ± 30 Hz at 0 ms. Local recording yielded 3,614 frames at 59.25 fps. The blocking sleep is rejected as a production mechanism.

Source: [wl-screenrec v0.3.2](https://github.com/rosalyntg/wl-screenrec/tree/73b589070f03b47d144ad16de5b65c611d037cea). Completion immediately allocates the next frame, and encoder max-fps acts after copying. Nixpkgs revision e21fec321d73511849707a7585e4ea155ee4bf40 provides version 0.3.2. Jay [v1.15.0 presentation](https://github.com/mahkoh/jay/blob/cc66acd1342d7f852d7e20120a54f19326447224/src/backends/metal/present.rs#L184-L319) supports asynchronous page flips; its [capture session](https://github.com/mahkoh/jay/blob/cc66acd1342d7f852d7e20120a54f19326447224/src/ifs/ext_image_copy/ext_image_copy_capture_session_v1.rs#L223-L256) performs copies only for pending capture. The running host advertises ext-image-copy-capture, foreign-toplevel source and DMA-BUF globals. Installed source identity and actual successful copy frequency remain unverified.

## Contract

- Preserve existing capture behavior unless an explicit experimental acquisition rate is supplied.
- Reuse the existing event loop and frame state. Admission happens before RGB allocation, mapping and copy submission.
- One in-flight copy. Absolute monotonic deadlines at 60 Hz, skip expired slots; no catch-up queue or blocking sleep.
- Terminal source events and Stop prevent new admission. Physical release, failure, format renegotiation and actual signal handling remain separate tests.
- Count request submissions, ready/failed callbacks and expired slots separately. These do not prove GPU completion or output uniqueness.
- Do not conflate acquisition admission and the encoder-side temporal selection limiter.

## Acceptance

Use warmed-up, matched OFF/ON/OFF runs of 180 s per phase with repeated trials, same replay and game configuration. Draw 480 Hz, existing gameplay p99 increment <= 1 ms, input and audio non-regression and Direct Scanout remain required. Update P05 >= 90% of matched OFF is provisional. Measure actual acquisition requests, unique output frames, PTS gaps, freshness, temperature/power and throttling. Missing data are OPEN. Local recordings require explicit operator selection and stay outside the repository. A null muxer is the initial local diagnostic.

Later, require explicit game toplevel identity, fail-closed source loss, no desktop fallback, then encoder and transport experiments. Preserve existing R01/R04 and production gates.
