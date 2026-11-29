# Start-to-start physical diagnostic — 2026-11-29

Operator-reported result on c194719, package-start-to-start.nix, ext-image-copy-capture, acquisition-fps=60, H.264 VAAPI low-power, NV12, CQP qp=23 bf=0, null muxer, no Wayland trace.

- requests=13034 ready=13033 failed=0 skipped_slots=0 (not applicable for B).
- Steady encoder-input counter predominantly 57–58 fps; occasional 59, startup and transition outliers.
- Six duplicate-DTS warnings (not necessarily six independent timestamp collisions).
- Draw remained at 480 Hz; Update approximately 750 ± 100 Hz, operator observation.
- No exact measured run duration, matched OFF P05, unique-frame freshness, game p99, audio or input latency result. Do not claim formal acceptance or quantitative comparison with A's traced run.

## Findings

Start-to-start admission B alone neither eliminates residual gameplay interference nor guarantees correct media timestamps. It is not yet an accepted scheduler. The previous A trace already establishes duplicate source presentation timestamps upstream of encoding. B's warning source is consistent with that mechanism but its own protocol timestamps were not traced.

Source-level pacing limitation: the shared patch uses mio::Poll::poll(timeout). The pinned wl-screenrec Cargo.lock resolves mio 1.2.0; [Linux selector](https://github.com/tokio-rs/mio/blob/v1.2.0/src/sys/unix/selector/epoll.rs#L46-L65) rounds relative timeouts up to milliseconds for epoll_wait. B resets its reference to each actual admission, so positive overshoot can accumulate. This is a plausible explanation for the systematic deficit, not measured attribution. A monotonic timerfd integrated into the same event loop is a possible later correction; do not add busy-waiting or compensate by arbitrarily raising the target rate.

## Next discriminating test

At the same B admission rate and same backend/encoder configuration, add --max-fps 1 to reduce post-capture filter/encode work. This differs from the earlier rejected max-fps-only experiment: here acquisition admission stays bounded. The encoder-side limiter retains one lookahead frame and can change buffer pressure, so this is an ablation of downstream work, not a pure encoder or capture-only measurement. Verify actual ready/request cadence remains comparable. Compare warmed-up gameplay Update and Draw against B without --max-fps and capture OFF under the same workload. If Update recovers, investigate color conversion/encoding and downstream lifetime first. If not, investigate capture copy/ownership/synchronization; mixed results imply shared costs. The experiment is local output-only and does not meet privacy, output cadence or production acceptance. Do not add a Jay patch, privileges, new services or new paid infrastructure on the basis of this result.

No algorithm changes in this receipt.
