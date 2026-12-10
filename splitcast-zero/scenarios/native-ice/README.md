# Splitcast Zero foreground session

See [product candidate](../../PRODUCT.md) for the additional bounded product profile and release gates. The commands below are detailed diagnostic runs.

Run on the capture host with OBS and any previous capture-enabled osu! closed.
Use matching pinned flestr receiver on the production host and the existing authenticated
Tailnet SSH / Noise configuration. No service activation or public listener.

    nix build --max-jobs 0 .#splitcast-zero --out-link result-zero
    ZC_ISOLATED_PROBE=1 LIBVA_DRIVER_NAME=iHD ./result-zero/bin/splitcast-zero run --diagnostic --seconds 600

This is one isolated session: launch the game, wait for the R10 epoch, connect
Native ICE, start the owned remote recorder, acquire on upstream video budget,
drain, release capture authorization, decode the recording on the receiver,
collect and verify bounded evidence. Start a fullscreen local replay/menu when
the game opens. The CLI exits without killing the game; close osu! normally.
Ctrl+C requests cooperative stop. A terminated CLI closes the capture control
pipe; the producer remains independent. A second launch does not take over.

The package resolves the trusted SSH alias production-host through SSH
configuration and accepts only a Tailnet IPv4. If your existing trusted SSH
configuration uses another alias, set ZC_SIGNAL_SSH_HOST to that alias before
running the command; it overrides the default. Native ICE uses the IPv4 routes to the
selected STUN endpoint (stun.l.google.com:19302 by default). Both binds
must be RFC1918. The existing Noise files default to
~/.local/share/splitcast-zero/{local.key,peer.pub} on both hosts.
The remote receiver must be installed at the pin-derived path
~/.local/share/splitcast-zero/flestr-<revision>/bin/flestr-receiver.
No alternate revision is selected.

Overrides for an existing different configuration: ZC_SIGNAL_SSH_HOST,
ZC_SIGNAL_PEER, ZC_ICE_BIND, ZC_PEER_ICE_BIND, ZC_STUN,
ZC_PEER_RECEIVER (absolute path), ZC_KEY_FILE, ZC_PEER_KEY_FILE,
and ZC_REMOTE_TOOL_PATH. The Nix package supplies a pinned remote tool
PATH (python3, ffmpeg, ffprobe). Route, identity, receiver and tool preflight
run before launching osu!; no keys are generated or logged.
No additional recorder command or fixed stream port is necessary.

Game audio is the unique osu! PipeWire playback stream belonging to the
owned launch process group. The tap does not move the stream, change the
default sink, capture desktop audio or capture the microphone. The 48 kHz,
stereo S16LE input is clocked by flestr ASRC using callback-arrival
observations (not hardware timestamps). Startup and capture failure are
explicit; no PacedSilence fallback. The raw receipt records stereo format,
decoded audio and signal evidence separately from physical A/V sync.

For live remote OBS composition (receiver contract v3 required for both profiles), install the receiver-only package once on the production host:

    mkdir -p ~/.local/share/splitcast-zero
    nix build .#zero-production --out-link ~/.local/share/splitcast-zero/production

Then on the capture host use `run --diagnostic --seconds 600 --production software`.
This launches an isolated authenticated loopback OBS session on the production host with
its own Xvfb display, 1920x1080/60 canvas, H.264 6 Mbps, AAC stereo 48 kHz,
BT.709 Limited, no desktop or microphone source and no external stream.
Raw recording remains independent. Composition starts when the live game
source has geometry and does not block the sender. A production receipt
contains actual recording hash, decoded frames, render and output lag
ratios; a composition failure does not invalidate raw receiver evidence.

The software backend is a diagnostic, not GPU acceptance. For a pre-existing
authorized receiver-local X11 display, select `--production gpu` and set
ZC_PRODUCTION_DISPLAY=:N (and optionally receiver-local absolute
ZC_PRODUCTION_XAUTHORITY). This selects OBS NVENC and hardware decoding,
with no automatic software fallback, no host display installation and no
public listeners. Do not activate a new Xorg server on the VM as a workaround.
A physical composition performance pass requires >=180 s of recording and
<=1% render and output lag. Actual A/V sync and source fidelity remain
separate tests. The output is under the same receiver run's production/
directory. A short run without sufficient OBS startup time is incomplete.

Use --loopback for an isolated sender/receiver diagnostic without WAN or recording.
The explicit finite 3–600 s horizon sizes evidence and child lifetime; it is not
an indefinite-production acceptance claim. Use 600 s for selection, warmup and
a complete play; Ctrl+C stops cooperatively earlier. For a 600 s run the
sender journal permits 295,200 records, the recorder 2,205,000,000 bytes,
and the collected archive 100 MiB. The runtime does not infer a gameplay
measurement window from the recording start.

The H.264 encoder uses the upstream bitrate target with explicit CBR and
a one-second CPB, following the rate-control contract of the R10 OBS reference.
Do not bypass native congestion/admission control, add B-frame reordering,
or alter the measured BT.709 Limited color pipeline to compensate for
coded-rate collapse. Visual parity requires a physical paired comparison.

Sender: ZC_EVIDENCE_ROOT or ~/.local/state/splitcast-zero/runs/<run-id>/
  capture/launcher.log, capture/proxy.log
  sender/events.jsonl, sender/journal-receipt.json, sender/session-status.json
  remote-evidence.tar, remote-evidence.json
Receiver: ~/.local/share/splitcast-zero/runs/<run-id>/
  receiver/receiver.log, receiver/receiver.stderr.log, receiver/receiver-playout.jsonl
  recorder/recording.mkv, recorder/recorder-receipt.json, recorder/recorder.stderr.log

The recording remains on the receiver. Decode and digest verification occur
there; only the bounded metadata and logs cross SSH after capture disarm.
CLI zero exit requires every applicable session obligation. It does not certify
P1–P6, changed image content, Triple-Zero or physical latency. Inspect the
actual recording and correlate journal/receiver evidence for those gates.

## Local OBS (isolated authorization)

With the matching local capture plugin installed in an independently managed OBS,
select its private capture source and run the explicitly authorized local mode:

    ZC_ISOLATED_PROBE=1 splitcast-zero run --product --seconds 3600 --local-obs

This starts the isolated capture-enabled game, observes the common SOURCE epoch,
and retires capture authorization on stop. It does not launch OBS, modify its
scene or start an output. Its receipt verifies authorization release, not OBS
output or physical acceptance. Local and remote modes are mutually exclusive.
