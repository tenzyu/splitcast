# Splitcast Zero

Independent domain and integration PoC for future Splitcast. R10 is the
operator-selected capture baseline; this candidate is not a production release.
No service registration, nixfiles activation, public listener or fallback.

## Ownership and entry points

| Owner | Contract | Independent build/test |
| --- | --- | --- |
| domains/capture/lease | DMA-BUF identity, admission, lease IPC, authorization, pin and release | `nix build .#zero-capture-lease`; `bash splitcast-zero/domains/capture/lease/tests/run.sh` |
| domains/capture/wayland | Wayland mediation, producer lifetime, deferred release | `nix build .#zero-capture-proxy` |
| domains/encoding | native VAAPI VPP, GPU completion, one-shot encoder probe | `nix build .#zero-vpp-probe` |
| domains/transport | Native ICE, authenticated SSH signaling, receiver lifecycle | `nix build .#zero-transport-probes` |
| adapters/obs | OBS import/cache/render and final read fence | `nix build .#zero-obs-plugin` |
| adapters/flestr | same-display VAAPI/QSV provider and bounded NV12 pool | `nix build .#zero-encoder-probes` |
| scenarios/osu-lazer | game selection, launch, authorization and diagnostic environment | `nix build .#zero-capture-launcher` |
| scenarios/native-ice | managed sender, end-to-end gates | `nix build .#zero-native-ice-probes` |
| verification | dependency rules and diagnostic evidence joins | `python3 splitcast-zero/verification/check-boundaries.py` |
| research | historical experiments and evidence; never a runtime dependency | [capture evidence](research/capture/README.md) |

Capture Lease IPC is local AF_UNIX/SCM_RIGHTS control, not Media Transport.
The C wire ABI has one source in capture/lease. Its Rust client is independent
of VAAPI and OBS. Encoding and OBS are separate lease consumers. Native ICE
does not require OBS. The Flestr adapter uses the upstream provider and sender
interfaces; the native-ice scenario alone assembles the independent components.
Transport uses upstream flestr-net/core without a GPU backend.

Retain R10 original BOs, Triple-Zero and Gameplay Failure Isolation.
[Capture contract](domains/capture/ARCHITECTURE.md) defines the ownership and
quarantine invariants. [Native ICE procedure](scenarios/native-ice/README.md)
defines end-to-end acceptance. No claim of physical acceptance from builds
or mocks; physical forward progress under quarantine and safe BO reclamation
remain open. No raw captures or private keys in the repository.

The selected R10 baseline recorded 193.92 s, 0 near-black frames out of 11,633,
and 2 OBS rendering/encoding lagged or skipped frames each on stock Mesa.
See the historical [capture evidence](research/capture/r10/README.md) and
[release status](RELEASE.md). Phase4ms remains archived, not a fallback.
