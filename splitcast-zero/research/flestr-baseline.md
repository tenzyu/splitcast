# flestr adapter — historical evidence

For current commands and input contract, see [Native ICE integration](../scenarios/native-ice/README.md). Commands below describe prior revisions.

Independent experimental Rust crate using Cargo Git dependencies. The upstream
revision is declared in Cargo.toml; Cargo.lock is the resolved dependency graph.
Do not stage or modify the upstream workspace. The old staging implementation
and physical evidence are retained in [commit 9dee2d5](https://github.com/tenzyu/splitcast/tree/9dee2d572b85ba41d1f90dcfff7ff34d4df7c758/splitcast-zero/domains/encoding/flestr-adapter)
and [PR #31](https://github.com/tenzyu/splitcast/pull/31).

From the Splitcast checkout root:

    nix develop .#zero-encoding -c cargo fetch --locked --manifest-path splitcast-zero/domains/encoding/flestr-adapter/Cargo.toml
    nix develop .#zero-encoding -c cargo test --release --locked --offline --manifest-path splitcast-zero/domains/encoding/flestr-adapter/Cargo.toml

If the upstream Git server needs the system Git client, set
CARGO_NET_GIT_FETCH_WITH_CLI=true for Cargo. Existing upstream/ and
upstream-c9eb0fb/ directories are ignored, unused, and can be kept for rollback.

## Hardware diagnostics

Use a disposable authorized osu-lazer-capture menu session on the capture host, OBS closed.
No sudo, no NixOS activation, no ordinary gameplay. Post-R uncertainty can
terminate the game/capture; stop after a fault, do not blindly retry.
Run the isolated rate and 10-second fixed-rate managed loopback probes:

    nix develop .#zero-encoding -c env LIBVA_DRIVER_NAME=iHD LIBVA_DRIVERS_PATH=/run/opengl-driver/lib/dri ZC_ISOLATED_PROBE=1 ZC_MANAGED_SECONDS=10 cargo test --release --locked --offline --manifest-path splitcast-zero/domains/encoding/flestr-adapter/Cargo.toml isolated_vaapi_rate_probe -- --ignored --nocapture
    nix develop .#zero-encoding -c env LIBVA_DRIVER_NAME=iHD LIBVA_DRIVERS_PATH=/run/opengl-driver/lib/dri ZC_ISOLATED_PROBE=1 ZC_MANAGED_SECONDS=10 cargo test --release --locked --offline --manifest-path splitcast-zero/domains/encoding/flestr-adapter/Cargo.toml isolated_vaapi_managed_probe -- --ignored --nocapture

Historical physical baseline (old revision c9eb0fb, adapter 2ea2658):
600/601 retired ticks, only initial unavailable, 600/600 admitted/received,
11 retained repeats, 0 late-wake/encoder-busy/pool-busy/overrun,
both NV12 slots released. New-pin physical acceptance remains open.
No claim of decoded image/black-frame or sustained gameplay acceptance.

## Peer tools

Use the root flake's pinned upstream CLI package, not Cargo installation on
the capture path. On the operator's receiver host checkout, build `nix build .#flestr`
and use its absolute `result/bin/flestr-receiver` path as
`ZC_PEER_RECEIVER` on the capture host (resolve the symlink on the receiver host). Do not mix pins.
Exchange only Noise public keys over the existing authenticated Tailnet.
Never log private keys. Local NUT consumer only; no public output.

The ignored isolated_vaapi_ice_probe replaces static Tailnet media.
It starts the existing receiver CLI over an authenticated SSH connection
to the receiver host, forwards only encrypted stdio signaling envelopes, and waits for
remote drain. SSH control EOF stops only the session-owned receiver; a bounded diagnostic supervisor prevents an indefinite orphan. It uses the same local Noise keys and the receiver's existing
local.key / peer.pub in ~/.local/share/splitcast-zero.
ZC_SIGNAL_PEER is the receiver's Tailnet IPv4 (SSH only).
ZC_ICE_BIND and ZC_PEER_ICE_BIND are explicit RFC1918 host IPv4 addresses,
not Tailnet addresses. ZC_STUN is an explicitly selected non-Tailnet IPv4:port.
Both peers use upstream ICE and ephemeral UDP sockets; no public listener,
permanent firewall opening, relay, or static Tailnet media fallback is added.
Native ICE needs a viable direct UDP mapping; failure is not a reason to
bypass the firewall. The authorized peer's transient NAT mapping is used.
Use existing host keys, never disable SSH host verification.
Receiver logs and playout evidence are stored on the receiver host; attach a single NUT
consumer on 127.0.0.1:4570 before media arrives. No game audio yet.
Initial nomination is checked; subsequent physical-route acceptance needs
packet capture. No receiver playout claim from sender End ACK alone.

## Design boundaries

Preserve R10 original RGB DMA-BUF lease and negotiated synchronous VPP completion, native
same-display VPP/VAAPI, two reusable NV12 slots, existing flestr cadence,
admission, feedback and transport. VideoTickBudget is advisory, not an
irrevocable reservation. Negotiate the explicit VAAPI provider with the upstream VideoMode::with_provider API; fixed-rate remains the loopback default;
adaptive recreation is opt-in, not verified in-place rate control. No
duplicate scheduler or transport. Revocation terminates the experimental
session; receiver epoch barrier and automatic recovery remain open.
No changes to stable or nixfiles activation.

## Nix packages / distributed builds

The standalone Cargo manifests and locks remain authoritative for Rust.
The root flake exposes `flestr` (upstream peer CLI) and
`zero-encoding-probes` (the existing compiled test harness). The latter
does not perform hardware tests inside the build; only normal unit tests
run there. Build with the configured Nix remote builder on the capture host:

    nix build --max-jobs 0 --no-link .#flestr .#zero-encoding-probes
    nix run .#flestr -- --help
    ZC_ISOLATED_PROBE=1 ZC_MANAGED_SECONDS=10 LIBVA_DRIVER_NAME=iHD nix run .#zero-encoding-probes -- isolated_vaapi_managed_probe --ignored --nocapture

The same `flestr` package runs on the receiver host; no Cargo install, extra staging
workspace, host activation or system service. Use the existing Tailnet
and authenticated peer instructions. Do not run hardware tests in Nix
builds or with ordinary gameplay. Physical acceptance of this revision remains an operator-run gate.


Native VPP requires the matching zero-capture-launcher and negotiated synchronous completion from the candidate revision. Do not use the installed stable capture launcher for this probe. No driver patch or synthetic fence. Consumer failure quarantines at most one original RGB BO and stops capture; physical gameplay survival and safe retirement remain open.
