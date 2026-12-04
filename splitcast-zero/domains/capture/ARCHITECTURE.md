# R10 — retained original allocation, deferred release

## Goal and boundaries

Zero capture-only copy, no capture-induced gameplay regression, and no capture-miss blank after first valid acquisition in an authorized source session. These are the capture invariants; release verification is recorded separately. OBS is the shipped lease consumer; other consumers can use the independent Rust lease API. Driver internal copies, real KMS/async, GPU scheduling and total CPU/GPU cost still require physical evidence.

R9 coupled per-render acquire/draw/fence completion to a synchronous `wl_buffer.release` handler. Measured release gate maxima were 2.078–4.337 ms, with hundreds of blocked releases. Prior-only selection worsened miss frequency. R10 retains native producer allocations instead of choosing a different live generation policy or adding a pixel snapshot.

## Ownership

The producer's Wayland EGL WSI already treats a BO as locked until `wl_buffer.release`. A broker pin is independent of compositor ownership. A real compositor release is forwarded immediately when not pinned, or queued on the owning Wayland connection while pinned. GPU completion is waited on by either of two bounded completion workers, never by the release handler. A per-connection nonblocking eventfd signals readiness; only that connection's dispatch thread can send the deferred release. The allocator skips locked BOs. This is a cooperative use of existing Wayland release semantics, not a new Mesa synchronization API. The proxy remains a trial adapter, not the final product architecture.

* At most two pins (held current plus candidate/retiring). No new offer when full. Only live, valid, writer-ready original BOs can be acquired; a held retired BO cannot be re-granted. Release readiness is consumed once. No pin may be fabricated from an import-cache reference.
* Wire v3 changes a nonzero generation request to strictly newer within the same session. Offer reserves a pin before sending the FD. R precedes GPU access. The same retained connection authorizes repeated draws until final F. No-read cancellation frees the pin; a valid signaled sync_file after final F frees the pin. Missing/invalid completion quarantines the pin and stops capture without manufacturing a release; see failure containment below. A valid retained pin has no per-draw watchdog; the fence completion watchdog remains.
* OBS attempts at most once per video tick. It imports the replacement before relinquishing the old image, then submits a final fence covering prior reads. Failed refresh repeats the held texture while its authority connection and arm identity remain valid. All draws in the same tick use the same image. Disarm/hide/source loss clears pin/cache; no desktop fallback. Import cache keys allocation identity and layout; its FD lifetime is not read permission. The current successful texture is most recently used and protected by the >=2-entry LRU invariant.
* Producer publication, alias validation, and release remain in the Wayland/authority boundary. Completion workers own only completion. The broker owns admission and pin state; the OBS adapter owns its tick and displayed generation. The new poll loop uses wl-proxy State::poll_fd/before_poll/dispatch_available rather than periodic polling.

## Buffer capacity and open risks

The exact source for Mesa 26.1.8 and 26.3.1 has `color_buffers[4]`, `wl_buffer_release()` clearing `locked`, and `wait_for_free_buffer()` scanning unlocked entries before blocking on a roundtrip. See https://github.com/chaotic-cx/mesa-mirror/blob/mesa-26.1.8/src/egl/drivers/dri2/platform_wayland.c and https://github.com/chaotic-cx/mesa-mirror/blob/mesa-26.1.8/src/egl/drivers/dri2/egl_dri2.h. Jay 1.15.0 already tracks SurfaceBuffer references and read syncs: https://github.com/mahkoh/jay/blob/v1.15.0/src/ifs/wl_surface.rs. This supports exploring a future native compositor/producer implementation, not claiming one exists in this patch.

Stock Mesa may have enough spare BOs under the actual game/display workload, but may also block. `scenarios/osu-lazer/mesa-reserve.nix` is a separately built, game-only six-slot trial. Increasing the cap alone does not reserve slots exclusively for capture: it could increase display queue depth, allocation churn or baseline latency. Compare stock and reserve without capture before attributing benefit, and reject if display latency worsens. Strict zero GPU interference cannot be deduced from pool capacity; shared execution units, memory bandwidth, cache and power remain shared. Physical tests must measure the effect. Initial acquisition, intentional dark content, disarm and faults are not hidden. No fresh output guarantee when the producer has no fresh image.

## v0.1.2 lifecycle

ARM authorizes the launched osu! process, not compositor fullscreen/focus state. SOURCE identifies the current selected source epoch. Ordinary focus changes have no capture state transition. Unsupported allocations invalidate pending offers without dropping the existing valid pin. Source loss, ambiguity or pinned destruction invalidates live offers and revokes SOURCE, while leaving ARM intact; the next eligible unique osu! publication creates a new SOURCE. OBS holds marker inode references and checks both identities before and after admission. No old-epoch pixels are drawn after observing revocation. Temporary absence of an eligible source can produce an empty image; no guarantee of freshness or zero-black across actual source loss. The two-pin cap and deferred real GPU completion are unchanged. An explicit stop, process exit, or unsafe protocol/ownership fault remains a terminal stop. No synthetic release.


## Synchronous completion and consumer failure containment

Gameplay Failure Isolation is an independent acceptance invariant in addition to Triple-Zero. Consumer failure must not shorten the game or display connection lifetime. Safety has precedence: an unproven GPU read must not authorize wl_buffer.release. Version 0.1.4 removes the fatal exit in the completion worker for missing/invalid completion and capture listener loss. Producer protocol violations (e.g. actual leased BO reuse or aliasing) still fail closed; they are not equivalent to consumer death.

The request reserved field now supports bit 0 for synchronous completion. Legacy flag-zero OBS clients retain their F-only protocol and two-pin cap. An old broker rejects the new flag before granting an FD. New brokers admit a synchronous lease only with no other active pin; no legacy or second synchronous offer can overlap it. A synchronous lease is exclusive and bounded to one original RGB BO.

R followed by S is a trusted local cooperative assertion of completed GPU access, allowed only for an explicitly negotiated request and no ancillary FD. The consumer must establish successful backend synchronization covering every read and ensure that no future reader can use the allocation. The Rust completion method is unsafe and documents those obligations. This does not manufacture a sync_file or treat a stub, elapsed time, process exit, or timeout as completion. The trust boundary is the existing private same-UID cooperative peer, not a malicious-peer-resistant proof. Legacy F still requires a signaled sync_file.

After R, synchronous completion has a 2 s watchdog. Missing/invalid completion or timeout permanently quarantines the original pin, revokes ARM/SOURCE, marks BLOCKED, and disables all future grants for that game session. No synthetic release, automatic rearm or retry. Other known-safe pins can still finish and ordinary unpinned BO releases still forward. Quarantine is bounded to one BO for exclusive synchronous mode (two for legacy); an already-reserved legacy offer may be in flight on fault. The producer lifetime is the quarantine lifetime. A game restart is required before capture rearm; late completion after socket close is not accepted.

This is a bounded fail-closed containment mechanism, not proof of arbitrary fault-tolerant gameplay. Mesa's stock four-slot pool can lose usable capacity when a BO is quarantined; actual forward progress, frame pacing and eventual safe retirement/recovery under consumer death require workload-specific physical verification. Native tests establish broker survival and no fabricated release, not real GPU or Wayland gameplay survival. The producer-side protocol violation and deferred-eventfd failure paths remain separate safety stops.

## Release verification provenance

On 2026-12-04 JST, the operator reported real-machine verification of the
capture changes and explicitly approved their promotion. The report did
not include raw logs or new numerical measurements. The source-bound
software regressions and historical measurements remain separate evidence.

The capture-only release does not require or ship the Native ICE scenario.
Consumer-failure diagnostics must still distinguish broker survival,
safe BO ownership and actual gameplay progress. Quarantine deliberately
retains an unproven allocation and requires a new game session before
capture rearm; it is not proof of recovery from every GPU/producer fault.
