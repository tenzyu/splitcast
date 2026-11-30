# R8: demand independent of commits

Splitcast Zero is an integration PoC for eventual generalization in Splitcast, not a capture product. The constrained target is osu! on native Wayland/Jay, local OBS first, then private capture-host/studio-host streaming. Encoder and transport remain subsequent domains; do not generalize hardware or introduce a second encoder into local OBS.

## Responsibility boundaries

| Module | Owns | Does not own |
|---|---|---|
| `src/main.rs` | Process startup, game child, orderly exit | Frame selection, rendering |
| `src/wayland.rs` | Protocol forwarding, app/surface identity and allocation lifecycle | Demand scheduling or OBS state |
| `src/authority.rs` | Selection/ambiguity/alias policy, registration RAII, monotonic generation | GPU import or fence semantics |
| `lease_broker.{c,h}` | Registered allocation references, live generation publication, deadline demand, exclusive grant and retirement gate | OBS ticks or format conversion |
| `transport.{c,h}` | Versioned private local wire ABI, SCM_RIGHTS validation, read intent and sync_file validation | Selection or GPU draw policy |
| `obs/epoch.h` | Session-scoped render-generation latch | Wayland ownership |
| `obs/import_cache.{c,h}` | Bounded import-object reuse and retained FD lifetime | Content snapshots or reuse permission |
| `obs/native_fence.{c,h}` | EGL capability/procedure resolution and native completion fence submission | Granting, release forwarding |
| `obs/source.c` | OBS lifecycle, SDR rendering, demand deadline, evidence | Producer ownership or encoding |

`SimpleProxy` at the pinned revision uses one blocking dispatch thread per Wayland client; its poller is internal. Do not wait for an OBS demand or poll the GPU in those dispatch threads. The broker uses one sleeping listener worker. Registration duplicates the FD once, not per commit. Commit publication is metadata-only and does not wait for demand. Release invalidates the candidate under the same lock as grant before any release is forwarded. Only an outstanding lease of that allocation may delay release. A broker worker completes that lease off the Wayland thread. Uncertain read completion terminates the proxy without forwarding release. The original trial's same-UID and explicit ARM constraints remain.

## State and invariants

- Allocation: registered -> live generation -> retired; alias invalidation is permanent. `generation` is a proxy-observed commit sequence, not a presentation timestamp.
- Demand: one local connection, session/generation target (zero/zero means latest), single absolute CLOCK_MONOTONIC deadline, at most one granted lease globally. The newest write-ready, unreleased generation is selected. Same-generation reacquisition is possible only if that generation is still live. No offer after expiry; no GPU read before successful `R` read intent. `C` is only valid before any GPU operation. The `F` sync_file must be signaled successfully before release.
- Session: random nonzero epoch scopes generation identifiers; old-session exact requests fail. Source loss/alias/explicit-sync/unsupported layout retain fail-closed behavior. No desktop fallback. Manual disarm prevents new grants; in-flight authorized read completes or fails closed.
- OBS: all successful draws of a single source for an OBS video tick must use the same session/generation. A retired generation cannot be reacquired merely because its imported texture remains cached. A miss remains a miss; don't silently select a different generation within that tick. Multiple source instances are outside the current PoC contract.
- Import cache: four entries, complete layout and session + dev/inode key, retained FD pins the object against inode reuse. No content copy, no access without a new read lease. Evict under the owning graphics context; clear on observed disarm/source loss, hide, session change, one second without successful draw, or destruction. Graphics-device/context replacement is unsupported: fail closed, abandon at most four old texture handles rather than delete against a different context, and restart OBS. This exceptional bounded leak is not production-acceptable.
- Explicit synchronization unsupported; producer readiness uses the same implicit DMA-BUF poll contract as R7. No assertion that driver internals avoid all copies.

## Why the black frames are not yet fully solved

R7 admitted a previous buffer only at the next commit and a later release retired it; a static producer could not respond to demand. R8 can grant a still-owned live generation without waiting for a new commit, and can reacquire it for static content while live. If Jay has already released the last allocation, its contents are no longer guaranteed. Reusing a cached texture is not a valid remedy. Indefinitely withholding a release could stall the producer. Output continuity after no eligible BO belongs to composition/output or a revised producer ownership contract, not to import caching. No capture-only RGB snapshot is introduced. Missing-frame behavior stays fail closed. A source rendered multiple times in a tick may still miss after the first draw if that generation was retired. Full preview/program continuity is open.

The current candidate changes R7's prior-commit-only selection to the newest live ready generation. It may contend with current scanout and may regress gameplay/release gates. This is an explicit trial, not an accepted replacement. Default 2ms is a trial deadline (R7 6ms); set `ZC_DEMAND_WAIT_MS=6` in the OBS environment as a diagnostic control if necessary. Kernel scheduling delay cannot be bounded by a userspace deadline; a late frame is rejected before read intent. No prefetch lease spanning an entire tick. OBS 32.1.2 `obs_queue_task(OBS_TASK_GRAPHICS, ...)` calls the task immediately when already on the graphics task thread, so it is not a reliable end-of-frame hook. The main-rendered callback covers individual main mixes, not all displays. Do not extend a lease through the whole OBS frame without measuring the release-gate impact.

Sources: [wl-proxy SimpleProxy](https://github.com/mahkoh/wl-proxy/blob/add6395265ebf61e91bffd89b3d57e22a92d0457/wl-proxy/src/simple.rs), [OBS graphics loop](https://github.com/obsproject/obs-studio/blob/32.1.2/libobs/obs-video.c), [OBS task semantics](https://github.com/obsproject/obs-studio/blob/32.1.2/libobs/obs.c), [OBS source/filter lifecycle](https://github.com/obsproject/obs-studio/blob/32.1.2/libobs/obs-source.c).

## Promotion gates

Compare physically verified R7, R8 and Phase4ms using matched warmed replay, with identical settings and alternating repeated runs. Keep source generation, commit observation, acquisition time, draw tick, release wait, encoded PTS and actual presentation separate. Assess no-read misses, stale/black frames, exact session/generation consistency, cache hit rate, request wait, release-gate tails, overall CPU/GPU/temperature/power, Draw/Update and scanout/audio/input non-regression. No public streaming, persistent activation or extra privilege. When no live BO remains, do not disguise the absence as fresh video. R7 and Phase4ms remain rollback choices. The next domain work is encoder ownership/quality/latency on matched capture input, then existing private transport candidates; do not productize an unvalidated common ABI.
