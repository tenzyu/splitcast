# Splitcast Zero

**Current direction:** [Capture-to-encode research contract revision 2](domains/capture/RESEARCH-CONTRACT.md) refines the initial work order below. Cross-domain copy/ownership optimization is permitted as a research candidate, with existing gates unchanged.

An independent research area for eliminating unnecessary capture-host work while preserving the existing Splitcast product. Root engineering, security and physical acceptance policies apply. No workspace membership, service registration, host activation or release path is added.

## Domain boundaries

| Domain | Owns | Independent evidence |
| --- | --- | --- |
| Capture | Source identity, request admission, frame lifetime and timestamps | Fewer actual acquisition requests, fresh frames and preserved game performance |
| Encoder | Color conversion, hardware encode, rate control and bitstream | Matched acquisition input, resource interference, quality, cadence and bitrate |
| Transport | Encoded units, private delivery, bounded age and recovery | Loss/jitter tests, age bounds, authentication and cleanup |

These are responsibility and verification boundaries, not mandatory processes or crates. The current capture tool also encodes. Keep the existing DMA-BUF path intact until an actual consumer requires another boundary. Avoid introducing a common frame ABI, bus, daemon, trait hierarchy or custom FEC in advance.

Capture admission must not be driven by unbounded downstream requests. No domain may accumulate stale work to conceal overload. Record timestamps with their clock domain; cross-host subtraction requires calibrated correspondence.

## Work order

1. Capture: nonblocking deadline admission on the local output-only diagnostic path.
2. Capture: selected game toplevel, DMA-BUF, source-loss and privacy tests.
3. Encoder: compare existing encoding/conversion mechanisms at the accepted acquisition cadence. Isolate encoder resource interference.
4. Transport: evaluate existing flestr implementation as a candidate. Pin its source, inspect its ownership and FEC semantics, then measure private delivery. No transport adoption yet.
5. Composition and product integration require separate acceptance and authorization.

Begin with [Capture](domains/capture/README.md). Existing R01/R04, gameplay/input/audio non-regression, Stop, source privacy and production gates remain open. A successful domain experiment is not a product acceptance.

Develop is the integration branch. Use domain/capture, and later domain/encoder or domain/transport from an appropriate develop revision. Preserve history; do not merge diagnostic-only work into production. Store only reviewable source, reproducible procedures and sanitized evidence here. Never commit raw captures, secrets, personal machine aliases or private telemetry.
