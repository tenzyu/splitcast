# Reactive resource runtime

One domain-independent retained resource graph, with no third-party dependencies.

## Desired state as ordinary Rust values

A Slot is a typed identity, not a host handle. A Node is a pure description;
tuples and Option compose descriptions without a JSX dialect, proc macro,
secondary interpreter or domain-specific scheduler.

    const DEVICE: Slot<Device> = Slot::new("device");
    const OUTPUT: Slot<Output> = Slot::new("output");

    fn desired(config: &Config) -> impl Desired {
        (
            DEVICE.with(&config.device, ()),
            OUTPUT.with(&config.output, DEVICE),
        )
    }

    let mut app = App::new(|scope| {
        let enabled = scope.read(&streaming);
        scope.declare(enabled.then(|| desired(&config)))
    });

    app.settle(32)?;
    app.set(&streaming, false)?;

The sample assumes application-provided Device, Output and Config. Tuple order
does not encode execution order. Native input references define lifetime and
access; start_after and retire_after are separate ordering constraints.
A supplied ordering predecessor must be declared (Option omits absent
constraints). A startup constraint orders readiness before a new mount,
not the continued existence of an already mounted consumer. Retirement
constraints order nodes that actually retire together. Changing an ordering
policy alone does not recreate a retained host. A pending or failed
retirement blocks all successors in the actual retirement DAG, including
ownership dependencies; independent branches can shut down after a fault.

## Semantics

- Components render immutable typed declarations. Each has scoped type/key identity,
  local State, and a memoized subtree invalidated by props or observed state versions.
- Typed Inputs describe dependency edges and restrict Access. Ref is strict;
  Identity retains a consumer across an identity-preserving update; Consume
  reserves a single affine payload per mounted generation. A replacement
  consumer refreshes an already reserved producer; removal alone does not.
  Access::take is restricted to declared Consume edges during mount.
- Validate the entire desired graph before committing effects. Compute Keep, Update
  and Replace from previous props, input identities, and observed host health.
  Replace propagates transitively through dependents. Validated desired order
  is cached; mounted order follows actual topological insertion and retirement.
  Immutable shared keys avoid allocating on clone.
- Mount dependencies before consumers. Readiness can be Pending; a partial mount is
  retained and no consumer starts before it is Ready.
- Retire dependents before their dependencies. Pending/error preserves the resource
  and its dependency closure. Independent branches can still shut down.
- Host observations can update State. settle() iterates to a bounded fixed point
  and yields on Pending; set/dispatch/poll call settle. Poll is driven by the
  caller's event loop, not a hidden thread or a per-frame timer.
- Host change classification and render are pure contracts, not an I/O sandbox.
  Props must be immutable snapshots or explicit State/identity handles.
- An irreversible effect is not a database transaction. Partial mount cleanup is
  the host's responsibility; failure faults the runtime. Explicit shutdown is
  compensation, not rollback. Uncertified live resources are quarantined on Drop.
- Native retirement Ready certifies host destruction only, not successful media.
  Physical proofs remain the responsibility of the host. Data-plane loops bypass
  reconciliation and retain their existing scheduling authorities.

## Splitcast integration

The actual native-ice CLI now renders a graph over Journal, Peer, VA display,
Capture authorization, Epoch, audio-device discovery, VAAPI Source, ICE or
loopback Link, Recorder, optional Production, managed Sender and Audio Tap.
Its one-shot R10 intent changes from live to absent. Independent startup
and retirement DAG constraints preserve the receiver/recorder/authorization/
journal/production protocols without caller-maintained progress flags. GPU uncertainty quarantines
the Source's ownership closure, while capture authorization is independently
revoked. Native lease protocol, encoder ABI and media hot path are not replaced.
An epoch loss is terminal for this isolated session, not permission to restart.

Tests use the same composition with mock Resource implementations for all modes,
partial startup failures, and pending readiness/retirement. Actual file descriptor
and socket ownership checks do not need a GPU. The real loopback handshake is
opt-in because the current sandbox forbids UDP sendto (EPERM).

Commands from splitcast-zero:

    cargo test --locked --offline --manifest-path reactive/Cargo.toml
    cargo test --locked --offline --manifest-path scenarios/native-ice/Cargo.toml
    cargo run --locked --offline --manifest-path reactive/Cargo.toml --example lifecycle

Physical capture/remote ICE/OBS acceptance requires separately authorized hardware
and network testing. Both profiles retain the isolation guard. See
../PRODUCT.md for supported bounds, proof separation and release gates.
