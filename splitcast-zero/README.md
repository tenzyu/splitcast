# Splitcast Zero

The stable capture release provides the osu! capture launcher, Wayland
proxy and OBS source. R10 remains the selected capture baseline.

## Source ownership

| Owner | Responsibility |
| --- | --- |
| domains/capture/lease | C lease protocol/broker and independent Rust lease client |
| domains/capture/wayland | Wayland mediation, producer lifetime and deferred release |
| adapters/obs | OBS import, cache, rendering and final read fence |
| scenarios/osu-lazer | Capture launcher and game policy |
| verification | Capture diagnostics and regression tests |
| research/capture | Historical experiments and evidence |

The OBS adapter and Wayland proxy share the canonical C protocol. Capture
lease IPC is local AF_UNIX/SCM_RIGHTS control; it is not media transport.
Historical experiments are not runtime dependencies.

[Release notes](RELEASE.md) describe the current update.
[Capture contract](domains/capture/ARCHITECTURE.md) defines the ownership
invariants. [Verification](verification/README.md) lists the software checks.
The [R10 evidence](research/capture/r10/README.md) remains historical:
it does not prove physical acceptance of a later release.

Consumer overlay names and the desktop entry remain unchanged in 0.1.4.
The capture update adds consumer-failure containment, optional synchronous
completion, a Rust lease client and explicit producer ownership. Direct
proxy callers must supply an app ID and producer command; the installed
launcher supplies the same osu! policy. Encoding and flestr integration
remain separate development work. Normal osu! is unchanged; there is no automatic recording,
streaming, public listener, service activation or fallback.
