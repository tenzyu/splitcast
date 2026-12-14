# Reactive resource runtime

One domain-independent retained resource graph, with no third-party dependencies.

See [Computational model](COMPUTATIONAL-MODEL.md) for the state space,
comparative study, and exact validation boundaries.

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
        let enabled = streaming.get();
        scope.declare(enabled.then(|| desired(&config)))
    });

    app.step()?.require_stable()?;
    streaming.set(false);
    app.step()?.require_stable()?;

The sample assumes application-provided Device, Output and Config. Tuple order
does not encode execution order. Native input references define lifetime and
access; start_after and retire_after are separate ordering constraints.
Scope::require_ready and Scope::require_retired express the same temporal
predicates between exported component capabilities, without exposing slots.
A supplied ordering predecessor must be declared (Option omits absent
constraints). A startup constraint orders readiness before a new mount,
not the continued existence of an already mounted consumer. Retirement
constraints order nodes that actually retire together. Changing an ordering
policy alone does not recreate a retained host. A pending or failed
retirement blocks all successors in the actual retirement DAG, including
ownership dependencies; independent branches can shut down after a fault.

## Semantics

- Components render immutable typed declarations. Each has scoped type/key identity,
  local State, and a memoized subtree. State::get subscribes the current
  root or component automatically. Scope::read delegates to the same path.
  A read outside a declaration is a snapshot. Repeated reads are deduplicated.
  Component results consumed via Scope::component require Clone + Eq.
  Use Scope::include when only the declarations matter. Its result is (),
  and the child need not export a comparable value.
- Typed Inputs describe dependency edges and restrict Access. Ref is strict;
  Identity retains a consumer across an identity-preserving update; Consume
  reserves a single affine payload per mounted generation. A replacement
  consumer refreshes an already reserved producer; removal alone does not.
  Access::take is restricted to declared Consume edges during mount.
  A shared Transfer cannot be drained directly. Transfer::take requires
  exclusive access to a standalone value. App and Runtime expose no
  mutable owner lookup. Use props for updates and Task for foreground work.
  Callback authority is Mount, Live, or the issued Operation. Only a
  retirement ticket permits lookup of revoked bindings. Host implementations
  remain trusted to encapsulate their own interior mutability.
- Validate the entire desired graph before committing effects. Compute Keep, Update
  and Replace from previous props, input identities, and observed host health.
  Replace propagates transitively through dependents. Validated desired order
  is cached; physical bindings determine retirement order.
  Each host keeps an Rc to the declaration that mounted or last updated it.
  Physical bindings keep the exact upstream generations. Exclusive claims
  are evaluated once per declaration, before native effects. A cached
  declaration skips value comparison, while binding drift still invalidates.
  A binding always points to an older generation. Ascending generation
  order closes downstream invalidation in one pass. Reserving a consumed
  producer again can force another pass in the opposite direction.
  Settled local edits visit the indexed closure. Changes to topology still
  require global graph validation. Root reads, changed exports, nested
  composition changes and mixed physical transitions can require full passes.
- Acquisition, readiness and publication are separate. Readiness/retirement
  can be Pending (poll) or Awaiting (external Operation completion). Consumers
  bind the published physical generation. Exclusive, Retained and Parallel
  handover policies share the same transition algebra.
- Every lifecycle callback receives the actual committed Props and Inputs.
  Native hosts need not store copies of declaration references or shared
  application configuration. An update error preserves the previous committed
  declaration; compensation must account for any partial native effects.
- Task extends Resource with a foreground operation. A stable generation can be
  invoked once with run_slot/run_task, with only its declared, ready dependencies.
  No automatic retry, background scheduler or reconciliation while the task
  borrows the graph. A failed or panicking task retains the graph for shutdown.
  Access::check_dependencies observes that scope without modifying the graph;
  observed replacement during a task is terminal to that invocation.
- Retire dependents before their dependencies. Pending/error preserves the resource
  and its dependency closure. Independent branches can still shut down.
- Use App::step for event-loop integration. Outcome provides progress and
  outstanding faults together. Poll means another native poll can help.
  Awaiting requires an external completion, Blocked requires another decision
  or evidence and Recompute means a callback invalidated the declaration.
  Idle alone says nothing about success. Use require_stable for an all-required
  product. An invalid declaration or internal error fails the step itself.
- App::drive(interval, retries) and close(interval, retries) borrow the caller
  for bounded work. A budget limits attempts, not host callback duration.
  Completion delivery does not grant permission to retry an uncertain release.
  Legacy flush/set/dispatch/settle/poll/shutdown aggregate errors and cannot
  report simultaneous progress. They share the same transition functions.
- Host change classification and render are pure contracts, not an I/O sandbox.
  Props must be immutable snapshots or explicit State/identity handles.
- An irreversible effect is not a database transaction. Error::rejected certifies
  a clean acquisition rejection; other mount failures conservatively retain
  protection and exclusive claims. Faults are indexed by physical generation; a disjoint historical fault
  cannot veto a successor. An admission mask propagates through bound
  generations independently of the reverse retirement protection relation.
  Independent resources may continue, while flush reports unresolved failures.
  Explicit shutdown is compensation, not rollback. Uncertified owners are
  quarantined on Drop; retirement_certified includes unknown ownership.
- Native retirement Ready certifies host destruction only, not successful media.
  Physical proofs remain the responsibility of the host. Data-plane loops bypass
  reconciliation and retain their existing scheduling authorities.

## Implementation layout

- resource.rs: typed host contract, identity, ownership, scoped access.
- graph.rs: immutable declarations and validation of mount/retirement DAGs.
- reconcile.rs: actual mounted graph, diff/commit, task and compensation.
- app.rs: reactive state, component scope, application event boundary.
- desired.rs: ordinary Rust declaration values and their lowering.
- lib.rs: public exports and error type. No domain code.

## Splitcast integration

The native-ice application lives in session/. Its desired graph comprises the run
directory, journal writer, optional remote peer and OBS preflight, VA display,
capture authorization, epoch, audio-device discovery, video source, media link,
optional raw recording and OBS production, managed sender, audio tap and stream
task. Loopback does not instantiate a remote peer. The foreground runner invokes
only the stream task, and never assembles a second graph of host handles.
Periodic health checks use Resource::observe through the task's declared inputs;
the per-tick source revocation check and Flestr budget admission remain native.
Its one-shot R10 intent changes from live to absent. Independent startup
and retirement DAG constraints preserve the receiver/recorder/authorization/
journal/production protocols without caller-maintained progress flags. GPU uncertainty quarantines
the Source's ownership closure, while capture authorization is independently
revoked. Native lease protocol, encoder ABI and media hot path are not replaced.
An epoch loss is terminal for this isolated session, not permission to restart.

Tests use the same composition with mock Resource implementations for all modes,
partial startup failures, and pending readiness/retirement. Actual file descriptor
and socket ownership checks do not need a GPU. The real managed-worker handshake is opt-in under the private loopback
profile. The upstream ICE CLI also requires interface enumeration; UDP
send/receive capability alone does not certify that path.

Commands from splitcast-zero:

    cargo test --locked --offline --manifest-path reactive/Cargo.toml
    cargo test --locked --offline --manifest-path scenarios/native-ice/Cargo.toml

Physical capture/remote ICE/OBS acceptance requires separately authorized hardware
and network testing. Both profiles retain the isolation guard. See
../PRODUCT.md for supported bounds, proof separation and release gates.

## Native retained commit and foreign hosts

Retained<T> is the single-slot commit specialization for prepared replacements:
Keep retains the generation, Absent retires it, and Prepared first retires the
previous generation before exposing the candidate. Candidate preparation happens
before commit; the host's consuming retirement callback must quarantine on
uncertainty. A failed retirement faults the slot and suppresses the candidate.
The primitive does not allocate or schedule. The local OBS C adapter uses it
without reconstructing a graph at render cadence.

reactive/ffi exposes the same App/Resource graph to foreign host callbacks.
It is synchronous, thread-affine and one-shot; dependencies and cycles are
validated by the Rust runtime. Callback failures are terminal until shutdown.
The Python binding is a foreign host interface, not another reconciler.
