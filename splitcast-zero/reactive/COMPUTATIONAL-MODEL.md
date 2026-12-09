# Computational model: generation, capability, evidence

Baseline: PR #32, commit 2c74ec699234c9a88c5a2a5df88618e1d2a6262b.
The baseline's Native Resource graph is a subject of comparison, not a premise.

## Comparative study

Source-level review (blob SHA identifies the fetched source, not its commit;
links are navigation links). This is a targeted reading of contracts and
algorithms, not a full audit of upstream repositories or execution of their
test suites.

| Source | Retained information / computation | Effects and invalidation | Boundary in Splitcast |
| --- | --- | --- | --- |
| [Xilem View](https://github.com/linebender/xilem/blob/main/xilem_core/src/view.rs), blob 5b4aa6effd16e57f34c18d0b4fce9588f3dd8566 | View values, Element, private ViewState, build/rebuild(previous)/teardown and message paths | Rebuild from changed declarative structure; message routing checks paths | Typed scoped composition is useful; synchronous teardown returning () cannot alone express a GPU reader with unknown completion. |
| [Actuate](https://github.com/matthunz/actuate/blob/main/src/lib.rs), blob bbffdaa5a00b3860263bd19ad93d4efae232b084 | Compose/Scope, signal generation and mapped reads; memo/effect dependency equality | Dependent evaluation/effects after signal changes | A component scope is not authority to release native memory or retry acquisition. |
| [Peace Item](https://github.com/azriel91/peace/blob/main/crate/cfg/src/item.rs), blob 465bfe3f168b580de110bdd5c718c7a06a555e56 | State/StateDiff, Params, Data; logical vs physical ID; try_state_current, state_goal, state_diff, state_clean | Apply check and apply; discovery can be unavailable | Unknown current state must not be identified with absence; a goal state is not an ownership certificate. |
| [kube-runtime runner](https://github.com/kube-rs/kube/blob/main/kube-runtime/src/controller/runner.rs), blob 0e884a315bece0df2d15462b4016a533313e0168 | Per-key work, pending requests while a reconcile is running | Observation-driven scheduling, requeue; error handling | Reconciliation of a failed key must respect native authorization and inter-owner protection; a generic retry is not a consent capability. |
| [Salsa](https://github.com/salsa-rs/salsa/blob/master/src/function/maybe_changed_after.rs), blob 20e054b65e26874275d99883fc2a24a07a1a0b79 | Verified/changed revisions, shallow and deep dependency checks, backdating | Revalidate on demand; unchanged value suppresses propagation | A value-equivalent query cannot establish whether a native side effect completed. |
| [Leptos reactive_graph](https://github.com/leptos-rs/leptos/blob/main/reactive_graph/src/computed/inner.rs), blob 937ecc75e61e0f4a279bfec0f47175797459f8ad | Memo state and source/subscriber sets; update_if_necessary | Only notify subscribers when computed value changes; handle concurrent invalidation | Recompute equality is distinct from physical identity and retirement evidence. |
| [GStreamer GstElement](https://github.com/GStreamer/gstreamer/blob/main/subprojects/gstreamer/gst/gstelement.c), blob 314d7353c1964edf6627cc3e6d8f66b051418489 | Current, target, next and pending state | Async state transitions and completion notifications, media scheduling outside state control | Strong evidence for temporal states; do not copy its media-specific state lattice or assume every transition can be reversed. |

## Competing models

These were evaluated independently by one reviewer, not by purported
independent workers or imported framework implementations.

* Structural typed tree (Xilem-like): good encapsulation and static dispatch.
  Counterexample: a Capture epoch is shared by video and a consumer elsewhere
  in the tree. Removing a parent component is not evidence that all native
  readers are done. A separate ownership relation is required.
* Desired Resource graph: expresses shared native ownership and affine
  dependencies. The baseline actually failed two regression tests: unrelated
  mount blocked by readiness, unrelated retirement blocked by retirement.
  Topological order is a schedule, not the state of an operation.
* Per-key observation-driven controller: excellent for drift, but two
  independently retrying keys can consume the same affine producer generation
  or rearm capture without new consent. Unknown remote completion does not
  authorize releasing the producer.
* Pure incremental query graph: excellent for unchanged derived values;
  equality of values alone is insufficient for a native release.
* Compositional transition relation: selected. Pure declarations and physical
  generations are separate; effects require local guards and native evidence.
  A finite dependency relation is derived from typed capabilities, not the
  public application abstraction. An interpreter may topologically evaluate
  these predicates; a prepared single-slot interpreter can compile them away.

A tree-only and an unrestricted controller are rejected on semantic
counterexamples, not benchmark claims. No new external runtime dependency.
We keep the existing public Resource and Component adapters where they express
the relation; migration does not mean gratuitously replacing working APIs.

## State space and composition

Let k = (application identity, stable component scope, local key).
A logical reference names k and its host type, not a physical object.
A physical generation g is allocated monotonically on successful acquisition
attempt; r is the successful in-place update revision of g.
A current observation stamp is (k,g,r). The observed input State version is
separate again. A notification is permission to observe, not a completion proof.

A pure declaration is D: k -> (host type, props, inputs).
A scoped component evaluates props and watched State into a finite declaration,
a set of temporal predicates and typed outputs. Composition is disjoint union
of namespaced declarations plus union of temporal predicates, with equal
predicate duplicates removed. Duplicate identities, wrong/missing target
types and cycles are rejected before host effects. Exported references can be
used by other scopes; the internal names are not part of the interface.
Reordering sibling evaluation at stable keys preserves identity. Moving to a
different scope is intentionally a new logical identity.

The runtime state contains D, committed native owners M, desired and mounted
ordering certificates, observation revisions, affine claims, pending work and
fault/quarantine information. Native handles are not pure State values.
The relation is finite and local; a DAG is an implementation strategy for
checking its well-founded partial orders.

Three existing input relations have distinct meanings:

* Strict Ref: borrow a published native generation; replacement or semantic
  update invalidates the dependent under the current conservative contract.
* Identity: borrow the generation; in-place producer update does not
  invalidate the dependent automatically.
* Consume: reserve a producer generation once; a fresh consumer requires a
  new producer generation. Runtime validates uniqueness before acquisition.

All three protect the producer during dependent retirement. Order-only
require_ready and require_retired predicates grant no physical access.
They constrain a transition of their target; they do not manufacture an
ownership dependency or force an otherwise retained predecessor to retire.

## Transition relation

See reactive/src/model.rs. For one logical slot:

| Phase | Owns physical generation? | Published? |
| --- | --- | --- |
| Vacant | no | no |
| Preparing | yes | no |
| Published | yes | yes |
| Retiring | yes | no |
| Uncertain | possibly, or transferred to native quarantine | no |

The interpreter selects Idle, Blocked, Acquire, AwaitReady, Update or Retire
from phase, intent (Absent, Keep, Update, Replace), ready-predecessor guard,
and released-dependent guard. Acquisition requires no existing owner in that
slot and satisfied predecessor predicates. A host returns the owner, not
proof that it is ready. Only positive readiness publishes it.
An in-place update preserves g and increments r only on successful return.
A failed update is terminal, not an assertion of rollback.

Retirement can begin when all dependent owners that protect it have supplied
retirement proof and relevant retiring predecessors have finished. Once
retirement starts, it cannot be cancelled into publication. Pending and
Unknown both prohibit publication and physical release. Only complete
retirement allows removal; an explicit compensation call may retry proof
collection if the host contract permits it. Runtime Drop intentionally does
not claim a native completion. A destructor panic protects the dependency
closure across compensation attempts.

The graph interpreter removes invalidated owners in a dependency-protected
wave, then publishes desired generations. A new desired graph does not
interleave new acquisition with an unfinished removal wave: the union of
two separately acyclic order relations need not be acyclic. Within each
wave, unrelated owners can progress despite a pending predecessor.
A blocked update of a published generation cannot supply a stale desired
revision to a newly acquiring dependent.

The retained slot interpreter is a specialization for a candidate already
prepared by the native host. Keep (no new candidate) leaves the published
frame untouched. Absent revokes it. Prepared uses the same retirement
gate before publishing the new candidate; uncertain retirement latches a
fault and transfers uncertain ownership to the native host's quarantine.
It cannot claim native fence completion and does not allocate or reconstruct
a graph per frame. This is not a generic multi-generation async handover
implementation. The graph interpreter still supports break-before-make only.

For an unchanged declaration, ready owners with no stale observations or
pending work have an empty effect set. Compare normalized topology first,
then pure declaration values; identical values need neither validation nor
commit. Props-only changes reuse the topology certificate. A readiness-only
continuation on the same declaration skips invalidation analysis. The
monotone invalidation closure has finitely many replacement upgrades; host
feedback has a bounded settle budget. Liveness requires finite desired
changes, successful host operations, and eventually arriving proof.
Pending/unknown results may prevent convergence indefinitely; this is a safe
observable outcome, not success. Native call duration is not bounded by
the generic transition relation.

## Domain reduction and ownership boundary

| Domain | Declaration / derived values | Owner and evidence | Irreducible data plane |
| --- | --- | --- | --- |
| Capture control | one-shot authority, epoch, scoped component | launcher and authorization receipt, validated source epoch | operator consent, launch/revoke IO |
| Capture lease/Wayland | authorized source and exclusive vs retained mode | protocol admission, original BO read lease; R/S and fence evidence; BLOCKED on uncertainty | Wayland dispatch, FD ownership, broker protocol, producer synchronization |
| Encoding | VA display/pool/source declarations, profile | display and two NV12 slots, reservation and read leases, GPU completion | VPP submit/sync, native frame conversion |
| Audio | device and tap, source selection | PipeWire callbacks and PCM sink ownership | clocked PCM scheduling, native data flow |
| Transport | optional peer, recording, connection intent | SSH, ICE driver and child-process join/recording evidence | network protocol and media transfer |
| Flestr adapter | audited pipeline, scoped typed dependencies and affine link input | sender, stream task, journal, media receipt | media tick, frame submission and drain |
| Local OBS | common capture component, external OBS consumer | C retained slot specialization, texture/fence retirement | render tick, EGL import and draw |
| Remote OBS | optional preflight/output component | remote process/control connection/scene/recording graph using Rust FFI | OBS callbacks, remote RPC, decode/render scheduling |
| Evidence | run identity and terminal projection | proof receipts; capture release receipt now published by capture | file writes, hash, native artifact verification |

The physical operations and protocol meanings above were inspected in the
baseline and retained, rather than relabelled as a new scheduler. The R10
broker, VPP algorithm, native frame loop, PCM callbacks, OBS C source and
Python OBS controller are unchanged by this commit. Their actual proof
contracts remain mandatory. In particular, SOURCE revocation is not an
authorization to start a new game; the one-shot authority is claimed before
launch even if launch fails. GPU completion must not be synthesized from
a timeout, process disappearance or a generic Resource phase.

## Product composition

The actual native-ice desired function calls CaptureComponent, RemoteOutput,
RemoteObs, and AuditedPipeline with their exported capabilities. Local OBS
uses the same CaptureComponent and Watch. All internal media slots and
temporal predicates are owned by those components; the scenario no longer
lists them or executes their lifecycles. The component test substitution
contract resides with the adapter. Existing startup/drain policy is retained
explicitly because evidence ordering is a real product obligation.
The same resource counts are expected: local 4, loopback 12, remote raw 14,
remote OBS 16. Reuse is intentional, not a promise to run retained and
exclusive consumers simultaneously.

## Limits and acceptance

Tests exercise actual graph code against an independent fact-based local
decision table and a bounded reference interpreter for a producer/consumer
pair plus an independent owner. They do not constitute an unbounded proof,
a verified FFI bridge, or certification of native driver behavior.
Existing affine and retained-slot sequences, mount/retire fault injection,
actual scenario compositions with substituted effects, and native C/Python
fixtures provide complementary coverage.

The model deliberately retains a terminal application fault for uncertain
startup/observation/effect failures. Independent retirement can continue,
but arbitrary independently running branches do not yet have separate
failure domains. The foreground Task API is still a synchronous event
boundary. Arbitrary overlapping graph generations, async completion tokens
for native operations, an automatic external scheduler, and full
fine-grained incremental compilation are not implemented. State versions
and Stamp reject stale observations, not arbitrary asynchronous completion
messages. Report is still shared in the media/evidence pipeline; only the
capture receipt was extracted. These are remaining acceptance gaps, not
features hidden behind renamed types.

Physical release gates: real R10 lease/fence/retained handover and
exclusive-mode verification; no capture-induced gameplay regression or
capture-miss blank; actual ICE and receiver interoperability; remote OBS
recording/output and long-run A/V and GPU measurements. Unit/mocked trace
results are not evidence of Triple-Zero on real hardware.
