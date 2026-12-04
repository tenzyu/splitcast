# Splitcast Zero 0.1.4 — independent capture update

This update extracts capture behavior from Draft #31 after the separate
0.1.3 source reorganization. It contains the capture lease protocol/broker,
Wayland producer boundary and existing OBS adapter. Encoding, flestr,
media transport and managed recording/session integration remain in Draft.

## Changes

- Consumer completion failures stop capture and quarantine the original
  allocation instead of immediately terminating the proxy. ARM/SOURCE are
  revoked, BLOCKED prevents rearm and no release is fabricated.
- Optional synchronous completion is negotiated explicitly. It admits one
  exclusive original RGB lease; legacy flag-zero OBS clients retain their
  fenced completion and two-pin behavior.
- The independent Rust lease API tracks source epochs and separates offers,
  begun reads and explicit completion. Its metadata-only probe and tests
  build without encoding or flestr.
- The proxy takes an app ID and producer command. The osu! scenario now
  owns the existing game/Mesa policy in producer.sh. Installed launcher
  entry points and graphics settings are preserved.

The direct proxy CLI is now:

~~~text
zc-obs-proxy private-socket arm-file app-id producer [args...]
~~~

The existing osu-lazer-capture desktop entry supplies those arguments.
Nix consumers retain their existing overlay names; zero-capture-lease is
also available as a standalone flake output. Proxy, plugin, launcher and
lease package versions are 0.1.4.

## Verification provenance

On 2026-12-04 JST, the operator explicitly reported that the capture
changes had also been verified on real hardware and authorized promotion.
This records operator-reported verification. No raw log, source-specific
measurement table or new numerical result was supplied in that confirmation.
Historical R10/encoding measurements are not relabeled as this release's
measurements.

The release workflow runs native broker/protocol and OBS regressions,
Rust lease and Wayland tests, launcher and evidence-tool tests, and exact
Nix package builds. These software results are recorded separately from
the operator's hardware report.

Quarantine preserves safety by retaining an allocation without completion
proof. It is not a universal guarantee about every GPU failure or pool
configuration. Capture requires a new game session after quarantine.
Producer protocol violations and deferred-release notification failure
retain their existing safety stops.

## Source and rollback

Capture implementation: 200682b4d507be1f3c79989081786ae3608eb5ff, including
the failure-isolation change at 5456af28b9250c45909213d38dab99a20f41f779.
Producer separation and pre-managed launcher:
9491937a920256352e6bb9ad764f09766eb2faa9.

This release performs no host activation, recording or streaming.
Roll back proxy, plugin and launcher together to the immutable 0.1.3
release if needed. Managed launch/control-pipe behavior, tracing changes
and unfinished flestr integration are not included.
