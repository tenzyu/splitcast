# Splitcast Zero

The integration candidate uses one [declarative resource runtime](reactive/README.md). See [product candidate](PRODUCT.md) for the product profile and outstanding release gates. Capture-only stable remains independent.

Capture v0.1.4 is the base of this branch. Structure and capture changes are
released separately; this Draft contains the remaining Flestr integration.
The operator confirmed real-device capture verification and authorized capture
promotion on 2026-12-04. That confirmation does not establish end-to-end
Flestr, Native ICE, game audio or production OBS acceptance.

## Ownership

| Owner | Responsibility | Build |
| --- | --- | --- |
| domains/capture/lease | Local DMA-BUF lease IPC, authorization, pin and release | `nix build .#zero-capture-lease` |
| domains/capture/wayland | Producer lifetime, Wayland mediation, deferred release | `nix build .#zero-capture-proxy` |
| adapters/obs | Capture-side OBS import, render and final read fence | `nix build .#zero-obs-plugin` |
| scenarios/osu-lazer | Game selection and capture authorization | `nix build .#zero-capture-launcher` |
| domains/encoding | Native VAAPI VPP and encoder probes | `nix build .#zero-vpp-probe` |
| adapters/flestr | Upstream native provider, same-display surfaces and bounded NV12 pool | `nix build .#zero-encoder-probes` |
| domains/transport | Native ICE, authenticated SSH signaling and receiver lifetime | `nix build .#zero-transport-probes` |
| scenarios/native-ice | Foreground sender, scoped game audio, recorder and evidence | `nix build .#splitcast-zero` |
| adapters/obs-production | Receiver-local OBS composition and recording | `nix build .#zero-production` |

The first four owners belong to the capture release. The remaining owners
are the integration Draft. Capture Lease IPC is local AF_UNIX/SCM_RIGHTS
control. Encoding and OBS consume its leases independently. Transport uses
upstream flestr-net/core without a GPU backend; only the native-ice scenario
assembles the sender, audio, recorder and production consumer.

The Draft extends the capture launcher with `--managed`. Its control pipe
and ownership receipts allow the foreground session to disarm capture without
killing the game. The ordinary capture desktop entry retains its behavior.
Capture proxy, lease crate, OBS plugin and launcher keep version 0.1.4.

## Current integration state

The integration implementation is retained from
[`200682b4`](https://github.com/tenzyu/splitcast/commit/200682b4d507be1f3c79989081786ae3608eb5ff).
The [preserved PR record](https://github.com/tenzyu/splitcast/blob/61207608cf10c97cade16e8236fb994898246151/splitcast-zero/research/pr31-pre-extraction-20261204.md) retains
the original source-bound measurements and decisions. The original mixed
head is also retained on [the backup branch](https://github.com/tenzyu/splitcast/tree/archive/zero-mixed-draft-20261204).

Its manifests pin Flestr to
`750a70f1dc05d91aab5fa3fe7367466112914851`. Historical tests at earlier
revisions remain in [encoding evidence](research/encoding-baseline.md) and
[Flestr evidence](research/flestr-baseline.md); they are not acceptance of
this complete source revision.

Follow the [foreground session procedure](scenarios/native-ice/README.md)
for isolated execution and the [capture ownership contract](domains/capture/ARCHITECTURE.md)
for source lifetime and failure containment. Combined recording and clean
decode, native ICE receiver teardown, scoped game audio, physical A/V sync,
production OBS lag and gameplay/Triple-Zero measurements remain integration
acceptance work. A successful build is not a physical result.

[Software verification](verification/README.md) covers dependency direction,
upstream pin consistency, independent components and applicable lifecycle
tests. [Release notes](RELEASE.md) describe the capture baseline. Research
stays outside runtime dependencies. No service or host activation is part of
this Draft. Keep raw recordings and private keys outside the repository.
