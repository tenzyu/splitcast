# Native ICE integration

Owns managed sender orchestration and the end-to-end test. It connects
Capture Lease, native Encoding/Flestr provider and Media Transport. It owns no
producer buffer, GPU synchronization primitive or alternate transport.

Build matching candidate packages on the source host:

    nix build --max-jobs 0 .#zero-capture-launcher --out-link result-capture
    nix build --max-jobs 0 .#zero-native-ice-probes --out-link result-ice
    ./result-capture/bin/osu-lazer-capture

Use the pinned `flestr` CLI on the receiver host. Keep OBS closed on the
source; use an isolated replay/menu session. Exchange only Noise public keys.
The sender requires:
- ZC_SIGNAL_PEER: authenticated Tailnet IPv4 for SSH only.
- ZC_SIGNAL_SSH_HOST: existing trusted SSH configuration alias for that receiver; the Tailnet IP remains the explicit HostName override.
- ZC_ICE_BIND and ZC_PEER_ICE_BIND: explicit RFC1918 IPv4 addresses.
- ZC_STUN: explicitly chosen non-Tailnet IPv4:port.
- ZC_PEER_RECEIVER: absolute path of pinned flestr-receiver on receiver host.
- ZC_KEY_FILE and ZC_PEER_KEY_FILE: private/public Noise key files.

The receiver reads local.key and peer.pub from ~/.local/share/splitcast-zero.
Use the existing trusted SSH host keys. The foreground diagnostic starts one
stream-copy recorder on the receiver host (requires python3 and ffmpeg in PATH).
The pinned receiver chooses an ephemeral loopback NUT port. No public listener, persistent activation or
ordinary gameplay.

    ZC_ISOLATED_PROBE=1 LIBVA_DRIVER_NAME=iHD ./result-ice/bin/splitcast-zero run --diagnostic --seconds 30

The foreground CLI requests a cooperative sender stop on Ctrl+C or SIGTERM.
It does not launch or terminate the game. It owns the remote diagnostic recorder.
The game must already be running in its own process group with an authorized
R10 capture epoch. Keep the existing 3–35 s diagnostic policy until sustained
operation is independently verified.

The sender announces a random run ID and evidence directory. Receiver logs
are now under `~/.local/share/splitcast-zero/runs/<run-id>/receiver/` on the
receiver host; the same ID is used as the ICE signaling room. Existing keys
remain in `~/.local/share/splitcast-zero/`. The foreground remote CLI selects an ephemeral loopback output port and verifies
that the owned ffmpeg process has an established TCP connection before sender
startup. The recorder writes its MKV, log and scoped receipt under
runs/<run-id>/recorder/. The legacy ignored hardware test still uses 4570
with a manually attached consumer. Do not reuse a run directory or collect
stale root-level receiver logs.

The sender writes `session-status.json` beside its journal. Its diagnostic
result is not a whole-session receipt. Receiver process exit, receiver
playout, recorder flush and sender observation are separate obligations.
Unknown obligations remain open even when a sender diagnostic passes.

`isolated_vaapi_managed_probe` is the independent managed loopback scenario
with no WAN. The old `zero-encoding-probes` package/binary aliases the Native
ICE scenario for existing operator scripts; use the explicit new names.

Acceptance requires a 30 s clean decoded recording, synchronized VPP >0,
released NV12 pool 2/2, authenticated receiver drain and no quarantine.
Collect actual receiver logs and recording; End ACK is not playout evidence.
Verify bounded quarantine and gameplay forward progress in software first.
Physical fault injection needs separate explicit authorization. Triple-Zero, physical failure isolation and BO
reclamation remain open. [Prior adapter evidence](../../research/flestr-baseline.md).
