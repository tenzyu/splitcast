# Pinned flestr integration (experimental)

This is a compile target and a same-display integration library, not a streaming CLI.
No external source is redistributed here. Pin: 9f61540f41ce53fc9e4ffbd00c5ff1b069e2f9fc (canonical values in upstream-pin.sh).
Stage a verified user archive or fetch that exact public revision. No credentials
are sent. The staged source and generated lock are ignored; the adapter is copied into
the disposable upstream workspace and the original upstream lock seeds Cargo resolution and verify-lock.py rejects dependency drift.
A checked-in adapter lock is deferred until actual pinned-source build evidence.

From this directory, when Rust and the libva/libdrm headers are available:

    bash prepare-upstream.sh /absolute/path/to/flestr-9f61540.tar.gz
    bash build-pinned.sh

On NixOS, use a shell containing cargo, rustc, gcc, binutils, pkg-config,
libva, libdrm and python3; Rust is not required to be globally installed.
For public upstream acquisition, omit the archive argument. The GitHub job
may be blocked by the upstream endpoint; that is not a passed build.

## Integration

Create the upstream IntelVaDisplay for the selected QSV adapter, then Source
for the current R10 Epoch. Set SenderMedia.video to Source::video_mode with
BackendChoice::Require(QSV), and use the upstream spawn_live_capture API.
Source::update is a one-opportunity function called from a dedicated consumer
thread with an upstream-derived tick and a valid R10 monotonic deadline.
It has no scheduler or retry loop. No sender/receiver process or audio
pipeline is implemented by this library.

Use two reusable NV12 allocations on the same display. Select a free pool
slot before asking R10 for a buffer. The native owner remains alive for all
QSV readers; a full pool skips acquisition. Conversion uses the very same
Rust VPP function as the isolated diagnostic. A miss leaves the upstream
latest slot untouched. Successful conversion returns the genuine completion
fence to R10 before handing the independent NV12 lease to flestr. It never
pins the RGB allocation for the encoder or network. Raw broker commit time
is kept as evidence, not mislabelled as a sender-relative timestamp.
The strict pending-to-signaled fence check is diagnostic, not a production
fast-fence policy. Immediate completion without independent evidence is
inconclusive. Any uncertain post-R failure requires isolated process
termination; no retry. Source loss clears the latest slot and aborts the
sender; it does not recall transmitted frames, and automatic session
reestablishment/receiver epoch isolation still need implementation.

## Remaining decisions

- Managed LiveCaptureInput accepts already materialized frames. VideoTickBudget
  is advisory, not a reservation. Do not add a fixed-rate scheduler or call
  conversion from the transport loop to pretend admission is atomic.
- Measure the isolated R10 VPP probe first. Verify physical color/crop, fence
  provenance (including fast completion), native QSV ownership, throughput,
  pool exhaustion, zero-black, source revocation and gameplay interference.
- Only then decide whether an existing demand notification is enough or
  whether a small upstream async demand hook is warranted.
- No streaming activation, host config, or stable release changes.

## Operator hardware diagnostic

Run only on the Intel capture host, with OBS closed and a disposable
explicitly authorized osu-lazer-capture process. Build first, before the game.
The test opens the existing QSV provider and selects a direct same-display
NV12 offer before any R10 request. It then converts one original RGB BO,
verifies the genuine VPP fence, produces a native H.264 random-access AU,
checks the upstream transfer counters, and drains the encoder to verify that
both NV12 allocations are free. No media is written, sent, or decoded. This
does not establish decoded color, sustained cadence, or gameplay acceptance.

    ZC_ISOLATED_PROBE=1 cargo test --locked --offline --manifest-path upstream/Cargo.toml -p splitcast-zero-flestr isolated_qsv_probe -- --ignored --nocapture

No grant is inconclusive. A post-R error may stop the game/capture; do not
retry uncertain work. The test remains ignored by normal CI. QSV runtime
availability on the Comet Lake host is not assumed; the standalone VPP probe
remains the independent alternative when QSV cannot open before acquisition.

### NixOS operator procedure (no system activation)

From the Splitcast checkout root, use its pinned flake devShell to compile
both diagnostics before launching the game:

    nix develop .#zero-encoding -c bash -euc '
      cargo build --locked --offline --features vaapi --bin vpp-probe --manifest-path splitcast-zero/domains/encoding/Cargo.toml
      cd splitcast-zero/domains/encoding/flestr-adapter
      if [ ! -d upstream ]; then bash prepare-upstream.sh; fi
      bash build-pinned.sh
    '

Close OBS and ordinary osu! first, launch osu-lazer-capture in an isolated
menu session (not a real play), and leave its authorized SOURCE available.
From the same checkout root:

    nix develop .#zero-encoding -c env LIBVA_DRIVER_NAME=iHD LIBVA_DRIVERS_PATH=/run/opengl-driver/lib/dri ZC_ISOLATED_PROBE=1 cargo test --locked --offline --manifest-path splitcast-zero/domains/encoding/flestr-adapter/upstream/Cargo.toml -p splitcast-zero-flestr isolated_qsv_probe -- --ignored --nocapture

If QSV fails before QSV_OPENED (no R10 read attempted), the independent
standalone VPP diagnostic can be used in the same isolated session:

    nix develop .#zero-encoding -c env LIBVA_DRIVER_NAME=iHD LIBVA_DRIVERS_PATH=/run/opengl-driver/lib/dri splitcast-zero/domains/encoding/target/debug/vpp-probe --isolated-game /dev/dri/renderD128

If QSV_OPENED is present but R10_VPP_OK is absent, stop and report the
complete error; do not blindly run another probe. Preserve the existing
installed graphics driver, no sudo, no nixos-rebuild, no stream or recording.
A post-R uncertainty can end the isolated capture/game. Exit the game after
the diagnostic. The shell includes libvpl but does not permit the insecure
EOL Intel Media SDK; existing compatible host runtimes may still be detected.
The Comet Lake runtime choice requires actual host evidence. Shell evaluation
and execution on this particular NixOS closure are separate from Ubuntu CI.

Observed Comet Lake QSV runtime mismatch; standalone VPP physical probe passed. See ../README.md for the direct VAAPI diagnostic. QSV remains a candidate on supported hardware, not a requirement for neko5.

## Direct VAAPI provider candidate, after successful physical one-shot

Comet Lake QSV failed before capture; direct same-display h264_vaapi one-shot
on the actual original game allocation succeeded (4.200345 ms VPP service,
writer fence 0->1, 133583-byte key packet, one packet, current epoch).
No raw log committed. The experimental provider registers the namespaced
backend splitcast-zero.vaapi through flestr's VideoProvider registry, uses the
existing encoder worker, and shares the same NV12 pool with the capture
adapter. VaNv12Surface hides its native ID, so the external provider uses a
private typed PlatformSurface owning the existing slot and epoch. No
intermediate GPU copy or CPU plane mapping. Actual allocation byte size is
taken from the exported descriptor. A single persistent FFmpeg context uses
no B frames, one in-flight submission, verifies exact packet PTS/DTS,
checks AVBuffer reference count and synchronizes the surface before release.
If an immediate AU is unavailable, close the codec before releasing the
input, not a hidden drain/reopen on each frame. Failed sync quarantines slot.

Rate control is deliberately FIXED for this experiment: select_bitrate
declines requests below the opened rate. No claim of adaptive rate support
or readiness for WAN. Dynamic RC and genuine demand propagation are open
gates. The actual physical test runs 12 ticks, verifies fresh generations,
an intentional retained-frame reuse, two requested IDRs and pool drain.
It is not a throughput, decoded quality or gameplay acceptance test.
All post-R uncertain faults remain fail-closed; isolated game only.

After pulling, rebuild staged adapter source without discarding the verified
upstream source: cp src/lib.rs src/av_provider.rs upstream/splitcast-zero-adapter/src/
and cp Cargo.toml.in upstream/splitcast-zero-adapter/Cargo.toml; run build-pinned.sh.
The existing staging path and lock remain otherwise unchanged.

## Physical persistent provider evidence (2026-12-01 JST)

Actual neko5: direct native offer negotiated; 12/12 AUs, 11 fresh, 1
intentional repeat, two requested IDRs, 191180 coded bytes and 2/2 pool
allocations released. VPP median/max 0.849128/3.082859 ms (n=11), non-IDR
encode 2.981038/3.475651 ms (n=10), IDR encode 9.0538065/10.691721 ms (n=2).
Paired service sum median/max 3.9324905/13.774580 ms (n=12; repeat has no
VPP). Excludes demand wait, IPC overhead, transport and gameplay stress.
No decoded pixel/black-frame claim, no sustained fps claim. Raw logs and
source generation identifiers not committed.

## Managed loopback discriminator

After the usual build-pinned.sh, run the ignored test
managed_probe::isolated_vaapi_managed_probe in the isolated menu session.
It binds only ephemeral 127.0.0.1 UDP sockets, uses ephemeral peer keys,
upstream managed sender/receiver, fixed 12 Mbps encoder cap, manual 100 Mbps
pacer and 250 ms deadline, synthetic paced PCM silence, count-only compressed
receiver. No game audio, files, OBS or external network. Existing
VideoTickBudget watch triggers at most one opportunity per observed eligible
tick; this is advisory and deliberately NOT a demand reservation. Audit
counts unique sampled updates, published updates, gaps and actual admitted
AUs. The three-second test is a discriminator, not a product scheduler.
Require minimum coverage, monotonic receive timestamps, no failed encode or
audit drops, complete tick accounting, wire End and pool release; no claim
of continuous 60fps, adaptive RC or zero-black. If the rate plan does not
support the fixed encoder, report the observed coverage failure instead of
silently overriding the upstream admission. No new independent timer.

## Physical managed loopback baseline (2026-12-01 JST)

3-second Debug diagnostic: 181 retired ticks, 162 submitted/admitted/received,
10 late-wake, 8 encoder-busy, 1 unavailable, 0 budget-deferred or overruns.
171 opportunities: 164 published, 7 pool-busy, 0 no-offer/input-full.
162 unique sampled / 164 converted (98.78%); two superseded updates.
164 VPP samples: mean 3.870983, median 3.969916, nearest-rank p95 5.761496,
max 6.906348 ms. 3669746 coded bytes, 10 joins, 151 PCM blocks, monotonic
receiver PTS, wire End acknowledged/received, receiver PlayoutComplete,
both slots released. Nominal tick coverage 89.50%, no admitted AU loss.
Do not equate three-second count-only loopback with decoded or gameplay
acceptance. VPP service distribution includes import/synchronization and
was measured under a different workload than the earlier isolated test.

## Release diagnostic and experimental rate recreation

Keep the already proven fixed-rate registry as the default. The opt-in
registry_adaptive selects only actual upstream plan candidates; reuse the
current rate if it is one of those candidates, otherwise recreate the
single native codec at the selected rate. Force IDR after recreation;
never run two codec contexts simultaneously or silently use the old
higher rate. Recreate failure is terminal, not a fallback to CPU. This
is not an in-place rate change or a verified WAN adaptive policy.
isolated_vaapi_rate_probe tests 12 -> 6 -> 12 Mbps native target changes,
including retained-frame reuse and timestamp/IDR checks. Actual bitrate
convergence, recreation latency and change churn under congestion remain
unverified. Do not enable adaptive registry in production.

build-pinned.sh --release compiles the same pinned adapter in optimized mode.
ZC_MANAGED_SECONDS accepts 3..30 seconds (default 3). Per-update stdout is
off by default (ZC_MANAGED_VERBOSE=1 restores it). Diagnostic logs now
report VPP and full request p50/p95/max, budget and publication past the
upstream capture due instant, and actual gap ranges. These are observation
only, not new scheduling rules. Use matched workloads and compare debug
and release before changing capture cadence or adding an upstream hook.

## Physical Release baseline (2026-12-01 JST)

Actual neko5 optimized 10s fixed-rate loopback: 601 retired ticks, one initial
InputUnavailable, 600 submitted/admitted/received, no further gaps, no
late-wake/encoder-busy/pool-busy/overrun/budget-deferred/post-encode drop.
601 opportunities, 590 published, 589 sampled unique, one superseded and
11 retained repeats. VPP lower-median/p95/max 2.131807/4.544369/6.144744 ms,
request 2.341755/4.782176/13.263164 ms. 10 joins, 13,921,040 coded bytes,
501 PCM blocks, no audit loss or nonmonotonic PTS, complete End and both
NV12 slots released. Keep this fixed-rate Release baseline; no new scheduler,
pool expansion or recovery change. Count-only loopback, not physical
gameplay/decoded quality or WAN acceptance. Debug/Release and workload
variance are not independently controlled.

## Bounded Tailnet discriminator (experimental)

Use upstream flestr CLI for receiver and keygen, no second receiver or
bridge. build-peer-tools.sh builds only the upstream sender/receiver bins
with existing PCM support, verifies the pinned dependency graph and retests
the locked offline build. No keys are created by the build.

First pass isolated_vaapi_rate_probe in Release. Then run the explicit
isolated_vaapi_tailnet_probe test with ZC_ISOLATED_PROBE=1, ZC_MANAGED_SECONDS
(3..30), ZC_TAILNET_PEER (neko7 Tailnet IPv4), ZC_KEY_FILE (local Noise
private key, mode 0600), ZC_PEER_KEY_FILE (neko7 trusted public key).
Only the local address returned by tailscale ip -4 is bound (port 45000),
peer must be distinct and in 100.64/10 (port 45001). That range check is not
proof of direct transport; independently verify tailscale ping/status and
use only the intended peer. No public listeners, mailbox, relay service,
router/firewall changes or automatic key transfer. The test uses native rate
recreation and upstream automatic congestion/deadline controls, not the
loopback manual 100 Mbps pacer. Synthetic PCM silence, no game audio yet.
Stop if rate probe fails, any post-R uncertainty occurs, or direct peer
connectivity is not established.

On neko7, build the same revision and use the upstream receiver with explicit
--bind NEKO7_TAIL_IP:45001 --peer NEKO5_TAIL_IP:45000
--key-file LOCAL_PRIVATE --peer-key-file TRUSTED_SENDER_PUBLIC
--headless --stream-port 4570 --exit-after-stream --playout-log receiver-playout.jsonl.
Only loopback TCP 127.0.0.1:4570 serves NUT. Do not start public OBS output.
Open a local player/OBS Media Source (format nut) if visual verification is
authorized. Exchange only .pub files over existing SSH/Tailnet; never copy
or log private keys. Start receiver after the sender build and game are ready;
the upstream handshake is bounded. The sender emits VAAPI_TAILNET_SENDER_OK
only for sender coverage, End ACK and local ownership; actual receiver
playout/decoded quality is separately unobservable until receiver evidence.
This is not a production service or physical Triple-Zero acceptance.

## Upstream pin migration — 9f61540

The old validated integration baseline remains at 2ea2658 (optimized loopback)
and the last old-pin branch head at 5ad8ac8. Do not treat its physical evidence
as new-pin acceptance. The user-supplied archive has Git tar comment equal to
9f61540f41ce53fc9e4ffbd00c5ff1b069e2f9fc and SHA-256
d3ed6a12980befce82e2c38aec3b1ff25fb59a3f6aa90b694b44adf9b03e409c.
The new upstream source refactors managed sender/receiver around transport
bindings, adds WebRTC/wasm and CaptureSession/CaptureTarget/VideoCaptureSink/
ClockedAudioSink abstractions, replaces mailbox signaling with encrypted
pub-sub, and retains UDP direct peer and the existing live-slot admission.
The entire flestr-media tree and Intel platform subtree are unchanged between
the supplied snapshots. No VAAPI provider, transport selection, scheduler,
pool or recovery change is needed for this pin migration. Do not deploy
external signaling or WebRTC for the Tailnet diagnostic.

A staged old workspace must not silently satisfy the new build. Both build
scripts check the pin marker and original lock SHA before Cargo. Preparation
verifies the pristine snapshot and publishes the staged directory only after
all staging steps succeed. Preserve the previous directory (including its
build artifacts) by moving it to upstream-c9eb0fb, then prepare the new pin
using the uploaded archive or exact git fetch. No old source is deleted.
The generated directory and its retained backup are ignored by git.
Run the optimized local rate and fixed managed loopback diagnostics again
before attempting the private two-host probe. New pin compile and physical
evidence are separate gates; do not mix sender/receiver revisions.
