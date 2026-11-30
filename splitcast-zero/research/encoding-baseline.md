# Encoding domain — R10 native surface integration

Experimental and independent of the product workspace. No host activation, stable release or NixOS changes. Base: release/splitcast-zero-next, 0119805795379485a18a7c4e0cbefda7d6ba9faf.

## Binding invariants

- Zero-copy: preserve the original RGB DMA-BUF; no capture-only RGB copy, CPU readback or CPU upload. RGB-to-NV12 conversion, if needed, writes only the encoder input, not a capture staging image.
- Zero-interference: no synchronous producer release wait, no extra producer scheduler or per-draw work; keep stock Mesa, two-pin limit, scanout, async flip, gameplay/audio/input acceptance.
- Zero-black: reuse a valid retained image within the same authorized source epoch after a miss. No synthetic black, no stale-source disclosure, no hidden repeats as fresh captures. Revocation is distinct from a miss.
- No Phase4ms fallback, second encoder, custom transport, service or product integration.
- Preserve the R10 process-scoped ARM and replaceable SOURCE lifetime.
- Gameplay Failure Isolation: capture/encoding/transport failure must not terminate gameplay or its display connection. Never release an uncertain GPU read. Stop admission and revoke the source, with bounded quarantine; physical progress with stock Mesa and recovery after a hard consumer death remain acceptance gates.

## Implemented first slice

The Rust library links the existing R10 transport.c directly. It does not copy or redefine the C wire protocol. Frame metadata matches the 80-byte ABI; the existing C receive validates format, FD identity, deadline, and ancillary data. The adapter retains directory/ARM/SOURCE inodes and rechecks them before grant/read. Offered and Reading separate pre-read cancellation from GPU completion. Dropping Reading closes the authority connection. The broker quarantines the BO and stops capture admission without terminating the proxy. A genuine final sync_file (F) remains valid for legacy OBS. The explicitly negotiated synchronous consumer can send S only after successful backend synchronization and destruction of its RGB import. Neither timeout nor a reservation stub is completion evidence.

The adapter takes a caller-provided monotonic deadline and has no timer, queue, retry, GPU work or fallback. The C broker remains the authoritative pin cap. The one-shot probe never sends R or reads pixels. Run it with OBS closed and an explicitly launched osu-lazer-capture process. It is not a physical Triple-Zero acceptance test.

    nix shell nixpkgs#cargo nixpkgs#rustc nixpkgs#gcc nixpkgs#binutils -c cargo test --locked --offline
    nix shell nixpkgs#cargo nixpkgs#rustc nixpkgs#gcc nixpkgs#binutils -c cargo run --locked --offline --bin probe

No dependencies beyond the standard library and existing C transport. Tests cover the marker lifecycle, no-read/read control transition and deadline. Native capture tests remain separate. No GPU/encoder test is claimed.

## Flestr integration gate

Pinned candidate: 750a70f1dc05d91aab5fa3fe7367466112914851 (see flestr-adapter/Cargo.toml and Cargo.lock). Use upstream VideoMode::with_provider, SenderHandle::spawn_live_audited, PlatformSurface, EncodeTarget, native VAAPI provider, managed admission/cadence and feedback. Do not reimplement them. Native QSV accepts typed DrmPrimeNv12Surface; R10 offers XRGB8888 with Intel tiled modifier, not NV12. A file descriptor alone is not a typed native encoder input.

VPP produces native NV12 with the existing API. The synchronous completion contract uses successful vaSyncSurface on the exclusive destination of this VPP operation, followed by destruction of its sole RGB import. This is a trusted local-consumer assertion, not a kernel fence. Do not substitute CPU mapping, a fabricated fence, elapsed time, or network completion. The old fence-only protocol is retained for legacy OBS; explicit async submission-fence export is a separate future design.

LiveCaptureInput currently accepts completed VideoFrame updates; VideoTickBudget is not an irrevocable admission reservation. Prefer actual admission-triggered acquisition/materialization; do not add a duplicate fixed scheduler. Verify where an existing provider extension can perform deferred conversion, and measure any remaining speculative capture. Native NV12 output owns independent storage and must remain live for all QSV readers; it must not pin the original RGB BO until WAN ACK or receiver delivery.

Before output publication, recheck the authorized epoch. Epoch revocation must invalidate pending media and the retained latest slot; already submitted asynchronous encoder work and receiver state require explicit review. Never claim that clearing the latest slot recalls encoded frames already sent. No streaming implementation is present in this slice.

## Acceptance / blocker register

| Gate | Status | Resume |
| --- | --- | --- |
| Rust compile and control tests | CI required | run locked offline tests on a Linux Rust toolchain |
| Actual R10 v0.1.2 capture probe | open | operator-run one-shot with OBS closed |
| RGB import / NV12 GPU conversion / synchronized completion | open | same Intel render node; verify format/modifier, actual completion and output correctness |
| Gameplay Failure Isolation | open | verify game survival, no BO reuse, bounded quarantine and matched gameplay progress after injected consumer failure |
| QSV native surface ownership | open | pinned flestr build and native QSV test; prove both RGB and NV12 release boundaries |
| Demand ownership / epoch revocation | open | compare managed API and provider hooks; no duplicate scheduler |
| WAN transport and private remote OBS | open | upstream CLI, SSH signaling over Tailnet and native ICE media |
| Physical Triple-Zero | open | existing R10/R6/R8 matched acceptance; no new arbitrary thresholds |

No release promotion, main/develop merge or nixfiles activation. Rollback: do not use this consumer; continue existing R10 stable plugin/proxy.

## Recovered R2 evidence and same-display path

The previous direct game DMA-BUF evidence in ../capture/EVIDENCE-20261130-DIRECT-GAME-DMABUF.md already establishes RGB import/re-export identity and VPP feasibility on iHD 26.1.6. Its synchronous release gate was rejected, not VPP. R10's deferred release permits independent consumer-side VPP.

Prefer flestr's existing IntelVaDisplay + EncodeTarget::allocator() + VaNv12Surface::retain() path: the QSV provider accepts the supplied Arc<Display> and uses the same VA surface ID. DrmPrimeNv12Surface is the separate-display alternative, not the initial preference. For R10, QSV aligns 1366x768 to a coded 1376x768, keeping crop 1366x768. This is source-derived, not a measured color/crop acceptance.

The optional vaapi feature contains an isolated one-shot GPU probe in Rust. The C file is header-checked ABI marshaling derived from the R2 import/VPP code. The probe prepares an exclusive NV12 allocation before acquiring a negotiated synchronous R10 pin, imports the original RGB BO with re-export identity validation, submits VPP, waits for successful vaSyncSurface on its destination, destroys the RGB import, and sends S. It never maps pixels, transmits media or starts a game. Exporting a dma_resv snapshot after submission is insufficient: a completed fence can already have been pruned and replaced by a signaled stub. This candidate does not use that snapshot as completion evidence. **Run only in isolated tests with OBS closed until physical failure isolation and stock-pool progress are accepted.** No repeated requests or GPU fallback.

From this directory, with the actual iHD runtime already working:

    nix shell nixpkgs#cargo nixpkgs#rustc nixpkgs#gcc nixpkgs#binutils nixpkgs#pkg-config nixpkgs#libva nixpkgs#libdrm -c cargo run --locked --offline --features vaapi --bin vpp-probe -- --isolated-game /dev/dri/renderD128

The output reports a real generation, visible/coded dimensions, synchronous completion, elapsed monotonic time, and epoch status. No grant is an inconclusive test; a post-R fault must be investigated, not retried blindly. No claim of physical acceptance until actual output and ownership, color, freshness, gameplay and completion evidence are collected. This optional probe uses its own display only for diagnosis; final integration must share flestr's display and native surface lifetime, rather than keep a second VA device or encoder.

## Same-display integration candidate

The reusable VPP conversion is now in src/vaapi.rs and shared by vpp-probe
and the experimental [pinned flestr adapter](../adapters/flestr/README.md).
The latter selects direct native QSV on the supplied IntelVaDisplay, uses
two bounded NV12 slots, retains the slot through upstream VaNv12Surface,
and keeps the latest slot on a capture miss. It does not contain a periodic
scheduler, encoder implementation, or network stack. Its API is deliberately
not a runnable streaming service. The negotiated completion protocol, physical
GPU execution, actual pinned-source build, lifecycle/recovery and upstream
admission/demand integration are separate open acceptance gates.

## Comet Lake physical evidence, 2026-12-01 JST

The operator built the Nix shell and pinned adapter. iHD VA-API 1.23.0 initialized,
but QSV failed before R10 acquisition: no matching oneVPL implementation and
missing libmfx.so.1. No insecure EOL SDK override. Intel VPL GPU runtime begins
with Tiger Lake; keep QSV for supported hardware, not as a requirement here.
The independent original-allocation VPP test then passed on the actual host:
1366x768 visible, 1376x768 coded, writer fence 0->1, service time 3.934241 ms,
epoch current. One sample, no decoded output or sustained interference claim.
No raw private log or session identifier committed.

The optional ffmpeg-probe feature reuses the existing h264_vaapi encoder,
borrowing the same VADisplay and native NV12 ID. No pixel upload/download or
second encoder. It opens the codec before acquisition, submits one native
frame, drains one key packet, closes the codec, checks native completion and
then destroys the output surface. No file or network output. Compile-only
CI is not a physical pass. The same synchronous VPP completion contract applies. This is not
a flestr provider yet; validate direct encode before integrating the upstream
provider interface or coded ingress. Dynamic bitrate, IDR, actual decoded
crop/color and sustained pool/lease correctness remain open.

    nix develop .#zero-encoding -c cargo build --locked --offline --features ffmpeg-probe --bin vpp-probe --manifest-path splitcast-zero/domains/encoding/Cargo.toml

Use the same isolated vpp-probe command with --encode appended after the
render node. Stop on any post-R uncertainty. No normal gameplay use yet.
