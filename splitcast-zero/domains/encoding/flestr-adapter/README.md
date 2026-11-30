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
