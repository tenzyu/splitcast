# Splitcast Zero foreground session

Run on the capture host with OBS and any previous capture-enabled osu! closed.
Use matching pinned flestr receiver on neko7 and the existing authenticated
Tailnet SSH / Noise configuration. No service activation or public listener.

    nix build --max-jobs 0 .#splitcast-zero --out-link result-zero
    ZC_ISOLATED_PROBE=1 LIBVA_DRIVER_NAME=iHD ./result-zero/bin/splitcast-zero run --diagnostic --seconds 35

This is one isolated session: launch the game, wait for the R10 epoch, connect
Native ICE, start the owned remote recorder, acquire on upstream video budget,
drain, release capture authorization, decode the recording on the receiver,
collect and verify bounded evidence. Start a fullscreen local replay/menu when
the game opens. The CLI exits without killing the game; close osu! normally.
Ctrl+C requests cooperative stop. A terminated CLI closes the capture control
pipe; the producer remains independent. A second launch does not take over.

Required existing environment:
- ZC_SIGNAL_PEER: Tailnet IPv4, SSH only
- ZC_SIGNAL_SSH_HOST: trusted SSH config alias
- ZC_ICE_BIND / ZC_PEER_ICE_BIND: explicit RFC1918 binds
- ZC_STUN: non-Tailnet IPv4:port
- ZC_PEER_RECEIVER: absolute path of the pinned receiver executable on neko7
- ZC_KEY_FILE / ZC_PEER_KEY_FILE: local private / peer public Noise keys

Remote keys remain in ~/.local/share/splitcast-zero/{local.key,peer.pub}.
The Nix package supplies a pinned remote tool PATH (python3, ffmpeg, ffprobe).
Build the package on the receiver or make that closure available there; an
explicit ZC_REMOTE_TOOL_PATH can select an already installed runtime.
The CLI checks remote tools, receiver and key files before launching osu!.
No additional recorder command or fixed stream port is necessary.

Use --loopback for an isolated sender/receiver diagnostic without WAN or recording.
The explicit finite 3–180 s horizon sizes evidence and child lifetime; it is not
an indefinite-production acceptance claim. Use a 35 s run for the first 30 s
steady recording acceptance. A 180 s run supports sustained testing; physical
performance, gameplay isolation and repeated acceptance still require evidence.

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
