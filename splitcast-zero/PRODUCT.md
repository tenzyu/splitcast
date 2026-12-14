# Splitcast Zero product candidate

## Scope

One foreground, explicitly authorized R10 session. Diagnostic (3–600 s) and
product (3–3600 s) are profiles of the same declarative resource graph and
native media loop. This is not a daemon, unrestricted background service,
or permission to take over an existing game. A new invocation after the
previous capture-enabled game has exited receives a new run identity and
authorization. SOURCE revocation, unproven GPU completion, or unconfirmed
worker join terminates the session; no synthetic completion, same-run
reconnection, automatic rearm, or relaunch of the user's game.

Product candidate entry point (on the authorized capture host only):

    ZC_ISOLATED_PROBE=1 LIBVA_DRIVER_NAME=iHD splitcast-zero run --product --seconds 3600

The explicit isolation gate remains until physical release acceptance.
For remote OBS, preinstall the matching zero-production package (contract v3)
on the receiver, for both profiles. Older contracts lack the reconciled graph.
For an externally owned local OBS, select --local-obs instead. This mode
owns capture authorization only; it never starts OBS or mutates a scene/output.
The installed matching plugin uses the retained commit primitive for its texture.
No other network service or host activation is introduced.

## One runtime, one ownership model

The independent reactive crate implements typed component/state/resource
declarations. Ref means a strict dependency; Identity<R> is an opt-in to
preserving a consumer across an identity-preserving update; Consume<R>
reserves an affine producer generation. Access::take is available only
during mount and only for declared Consume edges. A retained producer may
remain after its consumer drains; a new consumer of an already reserved
generation requires replacement of that producer and affected dependents.
Duplicate consumers fail validation before effects. Native Link provides
the actual Flestr Driver; immutable validated peer configurations are not
linear resources. The actual R10 product is one-shot, so the generic
recreation mechanism is not authorization to reopen its ICE run identity.

Generation order determines the default drain order. Explicit temporal
predicates additionally require a physical retirement DAG. Desired topology
is revalidated on topology changes. A mounted generation retains its
accepted declaration through failed updates and pending retirement. Shared immutable keys eliminate per-clone path allocations.
No dynamic graph reconstruction is executed per video tick. The local OBS
adapter uses the allocation-free retained commit primitive on replacement or
revocation; repeated draws borrow the committed texture.

Readiness retains pending native owners. A resolved Flestr CloseReceipt,
including an error result, certifies join and socket release at the pinned
upstream revision. A timeout does not. Source retirement additionally
requires no native slot readers, no uncertain slot and no poisoned VPP.
The runtime faults and retains unresolved dependency closures. Emergency
authorization revocation remains independent of native destruction. The
foreground process exits promptly on quarantined closures without attempting
remote evidence collection while their control pipes remain live.

The session's desired graph is a pure Rust value in
scenarios/native-ice/src/session/desired.rs. Symbolic slots, optional
nodes, and ordering constraints are resolved into the same runtime graph.
Native ownership, startup readiness ordering and retirement ordering are
distinct; the old application-level Progress flags and lifetimes function
are removed. With synchronous mock hosts, every profile starts with one
evaluation and retires with one additional evaluation, including OBS.
Both graphs are validated before any host effect. On failed retirement,
the actual acquired dependency closure and ordered successors remain
retained until safe cleanup or process exit.

The application selects loopback or remote recording with optional OBS.
RemoteObs requires a peer and returns preflight and production together.
AuditedPipeline derives mode from the remote declaration. RemoteOutput
binds the link and required recorder to the same peer and run. Only a
nominated receiver grants one recorder claim. The recorder retains the
specific session receipt, with no ability to stop the receiver. Both
start and finish follow the receiver, so transport owns these two temporal
predicates. Only successful process finish certifies exit, independent
of recorder flush or remote playout. Sender watches recorder health before
claiming the driver. A temporal predicate grants no access.

Audio child reap and PCM worker join are required on both graceful and
abort paths. The journal closes admission before awaiting its writer.
Both hosts retain join handles on deadline failure. A late join allows
cleanup without retroactive journal success. The five-second worker
budgets apply per attempt. File sync, process scheduling and thread
destructors remain outside any hard real-time guarantee.

### Resource boundaries

The old global Facts context and runtime/hosts.rs are removed. Immutable config
is projected to individual resource props, and every native lifecycle callback
receives the runtime-owned committed inputs. A native owner stores only its
physical state. RunDirectory is distinct from JournalWriter, so the receiver
and recording declare the run identity explicitly rather than looking it up
through mutable session state. RemotePeer is absent in loopback; optional OBS
preflight is owned by recording, not transport.

The foreground Stream task declares the dependencies it borrows. It runs once
per committed generation through the same runtime, with periodic scoped host
observations at the existing 250 ms control cadence. A task failure or observed
replacement is terminal and preserves the acquired graph for compensation.
The per-tick epoch check, capture lease, Flestr tick budget, VPP and encoder
data path remain native; reconciliation is not performed per video frame.

The scenario contains product configuration, graph composition, the foreground
entry point and terminal acceptance policy, not domain-native resource owners.
Capture control, audio, encoding, transport and evidence belong to independent
domain crates. Flestr-specific sender, receiver and media loop belong to its
adapter. Audio exposes a clocked PCM sink contract without depending on Flestr.
The VPP context and two-slot pool are one encoding resource; its reservation
and read leases retain native ownership without reallocating frames.

Both local and remote session graphs use capture/control's common declaration.
The local OBS graphics thread holds the retained commit primitive through a
small C ABI. The receiver-local OBS process uses the same Rust graph via a
bounded synchronous FFI binding: display, configuration, process, control
connection, scene and recording are dependency nodes. Python callbacks perform
native operations, not graph scheduling. Ambiguous StartRecord completion is
compensated; a receipt requires completed retirement. These are separate runtime
instances, not a distributed consensus or automatic cross-host restart system.
The external OBS application and game retain their own authority.

Config and receipt aggregation are separate. The receipt ledger is
shared observational data, not a second scheduler. Emergency authorization
revocation and the terminal SSH evidence endpoint are explicitly separate
capabilities; neither owns a live GPU or media worker.

## Capacity and evidence

| Scope | Diagnostic maximum | Product maximum |
| --- | ---: | ---: |
| Active horizon | 600 s | 3600 s |
| Sender journal records | 295200 | 3616 |
| Sender journal line cap | 1024 B | 1024 B |
| Sender raw-recording byte budget | 2205000000 B | 12705000000 B |
| Receiver child lifetime | 690 s | 3780 s |
| Collected remote archive ceiling | 100 MiB | 600 MiB |
| Optional OBS file cap | 1536 MiB | 9216 MiB |

These are capacity limits, not measured use. Receiver log limits, archive
limits, flush deadlines and decode deadlines scale in 600-second buckets.
The sender retains the 1024-entry outstanding audit bound, native provider
limits and two-slot NV12 pool. Product observes the same submission/retirement
correspondence and completion obligations but persists only one cumulative
summary/s plus a final drained sample. No native per-frame timing audit is
installed in product. The journal validates the record profile and requires a
terminal summary before issuing an observer receipt. Product receipts have
diagnostic_complete=false, product_pass is separate from diagnostic_pass,
and physical_acceptance remains unverified. Detailed diagnostics remain
the source of per-frame physical evidence; summary data cannot prove
P1–P6 or Triple-Zero.

## Release gates

Software candidate: run the dependency checker, all independent Rust crates,
native C and mock OBS suites, Python fixtures, actual CLI guard checks,
and package builds. Run the real managed Flestr loopback handshake and
upstream CLI interop in a loopback-enabled test environment; a permission
denial is not a passing result. The capture-only release's existing safety
contract is unchanged and must not be replaced by this integration candidate.

Physical acceptance (separate authorized operator run on matching hardware):
- R10 original BO / no capture-only copy; no gameplay regression in paired
  capture-off/on/off measurements; no miss blank after first valid acquisition
  within the same authorized source epoch. Check existing R10/R6/R8 gates.
- Source loss, consumer kill, invalid/late completion: no fabricated release,
  no automatic rearm, no game/display lifetime shortening, and measure real
  gameplay progress with a quarantined BO.
- Native ICE and real game audio; receiver drain and raw recording decode/hash;
  content freshness, physical A/V sync and event-to-return latency.
- OBS software and authorized GPU backend: existing >=180 s and <=1% render
  and output lag gates, independent recording proof.
- 3600 s product endurance: bounded memory/FD/BO/queue/disk growth and proper
  child cleanup; Ctrl+C, failure, repeated fresh invocation after game close.
- Paired baseline vs candidate physical performance on the capture machine;
  mock control-plane measurements do not establish this.

Do not promote the stable ref or remove isolation guards before acceptance.
The existing versioned release-branch pipeline is authoritative. No release
version or capture-only stable package is changed by this candidate.
