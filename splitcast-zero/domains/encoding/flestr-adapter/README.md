# flestr adapter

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

Use a disposable authorized osu-lazer-capture menu session on neko5, OBS closed.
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

Use upstream Cargo installation, no generated workspace or wrapper build:

    nix develop .#zero-encoding -c cargo install --git https://git.yuki.rs/yuki/flestr.git --rev 9f61540f41ce53fc9e4ffbd00c5ff1b069e2f9fc --locked --no-default-features --bin flestr-sender --bin flestr-receiver --root "$HOME/.local/share/splitcast-flestr" flestr-cli

Do not mix sender/receiver pins. Exchange only Noise public keys over the
existing authenticated Tailnet. Never log private keys. Use explicit local
Tailnet IPv4 bind :45001 on receiver and peer neko5 Tailnet IPv4 :45000;
check direct connectivity independently. Receiver options: --headless,
--stream-port 4570, --exit-after-stream, --playout-log receiver-playout.jsonl,
--bind, --peer, --key-file, --peer-key-file. Local NUT consumer only; no
public output. Verify the upstream CLI help for the exact pin.

The ignored isolated_vaapi_tailnet_probe requires Release, ZC_ISOLATED_PROBE=1,
ZC_MANAGED_SECONDS (3..30), ZC_TAILNET_PEER (neko7 Tailnet IPv4),
ZC_KEY_FILE (local Noise private key, mode 0600), and ZC_PEER_KEY_FILE
(trusted receiver public key). It binds the actual local Tailscale IP
and uses upstream automatic pacing/deadline plus experimental rate
recreation. Run only after local rate and managed probes pass.
No public bind, external signaling, WebRTC or game audio yet.
Sender End ACK is not proof of remote playout. Receiver evidence is required.

## Design boundaries

Preserve R10 original RGB DMA-BUF lease and real completion fence, native
same-display VPP/VAAPI, two reusable NV12 slots, existing flestr cadence,
admission, feedback and transport. VideoTickBudget is advisory, not an
irrevocable reservation. Keep the fixed-rate proven registry as default;
adaptive recreation is opt-in, not verified in-place rate control. No
duplicate scheduler or transport. Revocation terminates the experimental
session; receiver epoch barrier and automatic recovery remain open.
No changes to stable or nixfiles activation.

## Nix packages / distributed builds

The standalone Cargo manifests and locks remain authoritative for Rust.
The root flake exposes `flestr` (upstream peer CLI) and
`zero-encoding-probes` (the existing compiled test harness). The latter
does not perform hardware tests inside the build; only normal unit tests
run there. Build with the configured Nix remote builder on neko5:

    nix build --max-jobs 0 --no-link .#flestr .#zero-encoding-probes
    nix run .#flestr -- --help
    ZC_ISOLATED_PROBE=1 ZC_MANAGED_SECONDS=10 LIBVA_DRIVER_NAME=iHD nix run .#zero-encoding-probes -- isolated_vaapi_managed_probe --ignored --nocapture

The same `flestr` package runs on neko7; no Cargo install, extra staging
workspace, host activation or system service. Use the existing Tailnet
and authenticated peer instructions. Do not run hardware tests in Nix
builds or with ordinary gameplay. Initial Nix dependency hash and full
build validation are pending; do not substitute fake hashes or bypass
sandboxing for a deployed package. This is a package-only migration.
