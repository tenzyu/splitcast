# Capture

The Wayland proxy owns producer mediation and deferred buffer release.
The C lease broker owns capture authorization, original DMA-BUF identity,
admission, pins and release. The OBS adapter is a separate consumer.

- [Capture ownership contract](ARCHITECTURE.md)
- [Canonical C lease protocol](lease/lease_protocol.h)
- [Wayland proxy](wayland)
- [OBS adapter](../../adapters/obs)
- [osu! launcher](../../scenarios/osu-lazer)
- [Historical capture experiments](../../research/capture)

Version 0.1.3 relocates the existing implementation without changing capture
admission, completion messages, failure handling or source selection.
