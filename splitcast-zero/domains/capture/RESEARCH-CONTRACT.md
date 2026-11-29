# Capture-to-encode research contract, revision 2

This supersedes the fixed scheduler choice and work order in the initial research notes, not the existing acceptance or authorization gates. Keep the original a5c4eb3 experiment as an immutable comparison baseline. The objective is minimum presentation interference and unnecessary work at the required freshness, source privacy and output quality, not maximum capture rate or minimum copy count in isolation.

## Decision and evidence

The research report Resource-Efficient Real-Time Frame Acquisition under Presentation Interference identifies established start-to-start admission, deadline pacing and latest-value semantics. Its strongest directly rechecked precedent is [xdg-desktop-portal-wlr 19865c8](https://github.com/emersion/xdg-desktop-portal-wlr/commit/19865c8bffebc4de3cf2da37ec28a315ba30c5c5): measurement begins at capture start, rather than the ready callback; remaining delay is scheduled by an event-loop timer. Sunshine #5751 and KWin 3fad2bbc are report-derived leads, not independently reverified in this change.

Earlier 8 ms sleep improved Draw to 480 ± 10 Hz, and a separate recording delivered 59.25 fps. These are diagnostic observations, not matched physical acceptance. The sleep and encoder-only dropping remain rejected as final demand-control mechanisms. The user subsequently built a5c4eb3 and observed requests=1116, ready=1115, failed=0, skipped_slots=172 in a traced run; steady-play rate and unique decoded cadence remain open. Four duplicate DTS warnings occurred. The submitted protocol excerpts show two separate groups of three identical presentation timestamps with differing arrival times (2.802 and 7.972 ms between arrivals in one group). Duplicate source timestamps therefore precede encoder rescaling. The actual origin in i915/Jay and whether the images differ remain unproven. Trace overhead and startup/idle periods confound rate measurements.

Latest baseline interpretation: see [the corrected start-to-start diagnostic](EVIDENCE-20261129-START-TO-START.md#baseline-correction-later-on-2026-11-29). Historical 960 Hz Update is not a fixed acceptance threshold. The later Capture OFF observation is approximately 750 ± 100 Hz, similar to B ON; formal matched noninferiority remains open. Defer downstream ablation until decision-relevant residual interference is established.

## Experimental alternatives

- A: existing absolute slot lattice, a5c4eb3, unmodified. A late admission may be followed shortly by the next slot.
- B: start-to-start admission, reusing the same event loop, frame state and copy path. At 60 Hz, minimum 16,666,667 ns between admission starts; a late completion allows one new admission, with no stored debt. This is a minimum interval at the admission boundary before allocation, not a guaranteed bound on wire request spacing. No epoch, backlog or separate timer. It does not guarantee exact 60 fps when timer rounding, dispatch or capture latency intervene.
- C: change-driven eligibility combined with B. The ext protocol already permits waiting for damage; implement extra gating only if evidence of redundant acquisition warrants it.

Keep every admission before allocation/mapping/copy, one in-flight, no catch-up queue, no blocking sleep, and no automatic desktop fallback. A/B uses the same input, backend, encoder and environment. Compare requests, ready, service/arrival interval distributions, missed deadlines, independent decoded freshness and gameplay metrics. B has no slot lattice, so its legacy skipped_slots field is zero/not applicable and must not be compared with A's missed-slot count. Preserve request, ready and failure counters. Stop or source loss is terminal for the experimental path; physical cleanup still requires validation.

## Temporal correctness

Keep request monotonic time, ready monotonic time, source presentation time, frame identity, encoder PTS and packet DTS separate. Do not fabricate source presentation time by clamping DTS or silently relabeling ready time. Analyze existing traces first. Distinguish source timestamp semantics from a separately declared media timeline policy. Inspect the actual Jay capture timestamp path and installed kernel behavior before any Jay change. Preserve raw observations; fix or explicitly model uncertain timestamps, and verify output monotonicity and freshness independently. Do not treat a null muxer or encoder input counter as decoded cadence.

## Execution alternatives after admission and temporal correctness

Maintain output-copy baseline only as a local diagnostic. Require explicitly selected game toplevel and fail-closed source loss. Then compare existing DMA-BUF copy with direct export/import if viable. The attached branch research identified FFmpeg kmsgrab and wlr-export-dmabuf as references; kmsgrab is not authorized as a physical test or product fallback. An imported FD alone is not an immutable frame: ownership, acquire/release fences, modifiers, format, device compatibility and bounded leases must be established. No raw-frame IPC, separate process or shared ABI merely for domain separation. Direct buffer sharing may increase game swapchain reuse latency, so reject it if gameplay regresses even if copy count falls. At 1280x720x60, an eliminated RGB4 read+write copy is a theoretical 442.368 MB/s of logical traffic, not measured DRAM bandwidth. Intel RGB/low-power encode capability is a lead, not established on the actual host. Hardware color conversion and direct import are joint capture/encoder decisions.

## Order and acceptance

1. Preserve admission A/B as comparison candidates. Prioritize the confirmed upstream timestamp collision; inspect installed kernel and Jay identity, and separate raw source time from any estimated media time. Do not repeat broad load experiments.
2. Resolve timestamp semantics, then refine acquisition cadence and validate selected-game capture. Test residual interference against contemporary matched OFF.
3. Evaluate direct export/import and bounded lease against the copy baseline only if worthwhile; compare conversion/encoding at fixed admitted cadence.
4. Evaluate flestr as a pinned existing private transport candidate, then end-to-end acceptance.

Preserve matched warmed-up OFF/ON/OFF repeats of 180 s per phase, Draw near 480 Hz, Update P05 >=90% of matched OFF (provisional), gameplay p99 increment <=1 ms, input noninferiority, DSO, no extra audio XRUN, temperature/power/throttle measurement, unique output freshness, source privacy and Stop. Keep R01/R04, private two-host delivery, independent 1080p60 and production OBS late-render <=1% gates open until evidenced. No arbitrary new performance thresholds are claimed accepted. No host activation, privilege expansion, new public output/listener, product integration or main/develop merge. Jay patch is a separately scoped candidate, not approved for host activation by this contract.

Store sanitized evidence and exact source identity, not private raw traces or recordings. Missing tests are OPEN. Compare results before choosing a winner; do not prematurely commit to start-to-start, direct export, a Jay fork, or a new transport.
