# Pinned flestr integration (experimental)

This is a compile target and a same-display integration library, not a streaming CLI.
No external source is redistributed here. Pin: c9eb0bfb68148d38ad9128bde56774533eb7f67e.
Stage a verified user archive or fetch that exact public revision. No credentials
are sent. The staged source and generated lock are ignored; the adapter is copied into
the disposable upstream workspace and the original upstream lock seeds Cargo resolution and verify-lock.py rejects dependency drift.
A checked-in adapter lock is deferred until actual pinned-source build evidence.

From this directory, when Rust and the libva/libdrm headers are available:

    bash prepare-upstream.sh /absolute/path/to/flestr-pinned.tar.gz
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
