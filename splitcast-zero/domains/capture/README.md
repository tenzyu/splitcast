# Capture

The lease owner provides the canonical C wire protocol, broker pin state,
and an independent Rust consumer API. The Wayland owner mediates the
producer connection, source selection and deferred releases. OBS remains
an independent consumer.

## Independent entry points

~~~sh
bash splitcast-zero/domains/capture/lease/tests/run.sh
cargo test --locked --offline --manifest-path splitcast-zero/domains/capture/lease/Cargo.toml
nix build .#zero-capture-lease .#zero-capture-proxy
~~~

The lease probe requests metadata and cancels without reading pixels. Run
it only in an intentionally authorized capture session. It neither launches
a game nor starts an encoder or network connection.

The proxy now accepts an explicit app ID and producer command:

~~~text
zc-obs-proxy private-socket arm-file app-id producer [args...]
~~~

The [osu! scenario](../../scenarios/osu-lazer/README.md) supplies the existing
osu! selection and Mesa policy. The installed capture launcher retains its
normal, stop and diagnostic entry points.

## Completion and failure behavior

Legacy wire-v3 OBS clients retain their final-fence protocol and two-pin
capacity. A client may explicitly negotiate synchronous completion; an old
broker rejects that capability before granting an FD. A synchronous lease
is exclusive and holds at most one original RGB allocation.

Before R, cancellation proves that no read started. After R, a legacy
client must provide a genuine completed read fence. A negotiated synchronous
client may send S only after all GPU reads have completed. This is a trusted
same-UID cooperative assertion, not a cryptographic proof. The Rust API
marks both completion methods unsafe and documents their obligations.

An invalid, missing or timed-out completion quarantines the original pin,
revokes ARM/SOURCE, creates BLOCKED and stops further capture admission.
It does not fabricate a release or immediately terminate the proxy. The
game must exit before capture can restart. Producer ownership violations
and deferred-release notification faults remain separate safety stops.

See the [ownership contract](ARCHITECTURE.md) for exact invariants.
The operator reported real-machine verification and approved promotion
on 2026-12-04 JST. No raw metrics or logs were supplied with that report;
software checks and historical measurements retain their separate scope.

Encoding, transport and flestr integration are not dependencies of this
capture release.
