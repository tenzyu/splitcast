# Computational model: generation, capability, evidence

Baseline for the generation migration: PR #32, commit 6f894e926429c146ac1eb6a2a586c0636c53b3ba. Earlier comparative study retained below.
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

A logical key k = (application, stable component scope, local name) indexes
a declaration, not a handle. Every acquisition attempt receives a never
reused physical generation g. A successful in-place update increments r.
A current observation stamp is (k,g,r), whereas a native operation ticket
is (application,g,serial,kind). These identities are not interchangeable.

D maps logical keys to pure host type, props and typed input declarations.
Composition is the disjoint union of scoped declarations and temporal
predicates. Duplicate identities, cycles, wrong/missing input types and
duplicate exclusive claims are rejected before native effects. Equal pure
values do not reconstruct the graph. Reordering siblings preserves identity.

The actual registry consists of owners M[g], primary publication indices
P[k], and preparing candidate indices C[k]. A physical binding (consumer g,
producer g') is fixed at acquisition, not resolved via P during cleanup.
Every binding points to an earlier acquisition. Thus physical binding
reachability is a well-founded partial order independent of component
containment. At most two callable generations of one logical key coexist.
A non-callable unknown-ownership tombstone also prevents acquiring another
generation of that logical key; it is not reusable capacity.

## Contract changes since 1d1e7a1

| Input | Pins owner | Pins revision | Host borrow through Access | Payload claim |
| --- | --- | --- | --- | --- |
| Ref | yes | yes | yes | no |
| Watch | yes | yes | no | no |
| Identity | yes | no | yes | no |
| Consume | yes | no | yes | mount only, affine producer |

Access checks the actual binding even if props carry the same reference.
Grants combine when a host has several inputs for one producer. The App
owner remains trusted. Temporal order provides no access. Stream watches
audio, output, recording and link while borrowing only its working inputs.
An in-place change requires the acceptance predicate and writer in the
same Update value. Equality, input identity and publication are checked
first. A failed writer still requires physical compensation.

For each physical producer, count incoming bindings by revision sensitivity,
including duplicates. Acquisition links them once and terminal removal
unlinks them once. Callback extraction, revocation and pending completion
preserve them. A destructor panic transfers protection to the fault record.
Debug builds compare both counts with an independent scan before draining.
Fault masks may contain tombstones, so shutdown enumerates actual owners.
A fresh mount prefix inherits acyclicity from graph validation. Mixed epochs
still check prospective cycles. Temporal predecessors are indexed by key
across generations and delay selected successors while pending in this wave.

Both foreground products use one acquisition and shutdown policy. Only a
successful task return consumes the single-use DrainPermit. Loss can forbid
sealing while permitting independent cleanup. Fatal failure aborts the drain.
Optional output failures remain local. Editing diagnostic receipts cannot
authorize a drain. Native callbacks, scheduling and physical release proofs
remain host responsibilities.

ExclusiveKey identifies a native
exclusion class independent of logical key; live owners and unknown claims
both block another acquisition in that class. It is local to an App, not a
system-wide lock or a replacement for the R10 broker.

## Transition relation

The shared phase algebra in model.rs is:

| Phase | Physical ownership | New publication |
| --- | --- | --- |
| Vacant | none | no |
| Preparing | acquired owner | no |
| Prepared | readiness proven | permitted by handover guard |
| Published | acquired owner | yes |
| Revoked | acquired owner | no |
| Retiring | acquired owner | no |
| Uncertain | retained/quarantined or unknown effect | no |

An acquisition requires available declared capabilities, a free exclusive
claim, and an unconsumed affine payload. Preparation is not publication.
Publication requires positive readiness evidence and a handover guard.
Exclusive requires predecessor release before acquisition. Retained permits
preparation while the predecessor is held but publication only after
certified predecessor release. Parallel additionally requires a native
contract that the generations and their failures are independent; publication
can switch while old readers drain. Default is Exclusive. The generic
runtime cannot discover GPU independence from a logical key.

A publication switch revokes the old generation; it is not a physical
release. Revocation invalidates consumers through their actual binding
closure. Retirement is allowed only after all owners that bind that
generation have certified retirement and applicable order-only predicates
are satisfied. It may use the exact old native handle for cleanup, never
as authority to submit new media. Preparation cancellation never restores
publication. Unknown retirement never permits release; explicit shutdown
may collect another certificate under the native host's contract.

The local OBS Retained<T> commit primitive uses the same phase and
publication guard specialized for a host-prepared candidate and synchronous
retirement. No allocation or generic graph traversal is performed per
render. Its native quarantine callback remains necessary. This is not
a proof of arbitrary interleaving equivalence between every specialization
and the general interpreter.

Pending means the host supports polling an outstanding operation. Awaiting
means a host will supply an external completion; the reconciler does not
reissue it. An Operation ticket binds the app, physical generation, serial
and kind (readiness or retirement). Completion matches the outstanding
external ticket exactly. Old-generation retirement evidence is useful even
after a new generation is published. Duplicate, foreign, wrong-kind and
stale tickets do not mutate ownership. Cancelled readiness still requires
evidence before retirement; completion cannot resurrect that generation.
Mount and update are still synchronous calls; the actual device/worker
hosts currently poll readiness, rather than using an event-driven executor.

Native failures are indexed by physical generation. A single fault ledger
records the failing generation, whether it blocks new intent, whether ownership
is unknown, exclusive claims, and unresolved producer protection obligations.
A rejected mount explicitly attests that no unowned effect remains. Other mount
errors or panics create unknown-ownership tombstones. Update/readiness/retirement
failures retain their returned owner in Uncertain.

ObservationFailed revokes publication but preserves ownership. A declaration
that remains present (even with different props or a parallel successor)
cannot silently clear that fault. Withdrawal authorizes the first retirement
under the usual reader, protection and temporal constraints. Only certified
release can remove the physical owner. If that attempt fails, Uncertain
forbids implicit retries. Shutdown still requests explicit cleanup. This
distinction permits an optional branch to be withdrawn and later reacquired
without resetting a healthy sibling. The generations test compares all
4,096 length-six histories over absence, two values and injected observation
failure against an independent membership interpreter with synchronous
retirement. Pending and failed retirement have separate evidence tests.

A failed overlapping
nonparallel candidate without disjointness proof revokes and protects its
predecessor until certified candidate retirement. An unknown-owner tombstone
cannot supply that certificate. The admission mask is the forward closure
of unavailable producer capabilities through their physical bindings, computed
in acquisition order. It is not the reverse protection closure used to
prevent unsafe release. A fault of a disjoint old generation cannot veto
publication or new consumers of its successor. Historical faults remain
inspectable by generation while unresolved. Aggregate flush still reports
outstanding faults; the foreground product policy can choose to stop.

A new desired topology can coexist with an old draining topology. A mixed
physical retirement cycle is checked before acquisition; no invalid order
is executed. The bounded reconcile budget is not a bounded native operation
duration. Under stable intent, finite successful effects, acyclic compatible
physical orders, available capabilities and eventual completion evidence,
the effect set becomes empty. Identical declarations and readiness-only
continuations avoid graph validation/reconstruction. Uncertain ownership,
missing evidence or conflicting capability requirements can block
convergence indefinitely. This is not successful retirement.

## Domain reduction and ownership boundary

| Domain | Actual use of the common model |
| --- | --- |
| Capture control | Authorization has an ExclusiveKey; Revocation remains one-shot. AuthorizedEpoch exports the process group only with a current authorized epoch. Local and remote scenarios compose the same capture component. |
| Capture lease / Wayland | R10 broker remains the native owner and proof boundary. Its retained/exclusive protocol, DMA-BUF FD and fence semantics are unchanged. |
| Encoding | VA display, VPP pool and source retain typed physical bindings. No unproven overlapping encoder is enabled. |
| Audio | AudioDevice now requires AuthorizedEpoch, rather than the launcher plus an order-only edge. AudioTap consumes the sender's actual affine PCM producer. |
| Transport / Flestr | Link's driver and keys and sender's PCM input are affine transfers. Native sender owns the worker before startup receipt. Unconsumed PCM input is dropped before worker join. |
| Local OBS | Allocation-free retained slot continues to use the same phase algebra. Native rendering/fence callbacks unchanged. |
| Remote OBS | Rust FFI installs the compensation owner before invoking Python mount effects. Partially initialized Directory, Display, Process and Connection can retire without assuming successful mount. |
| Evidence | Scenario checks retirement_certified, which includes unknown ownership, not only a count of returned handles. |

The adapter's former 24 explicit lifecycle predicates were audited.
The first migration removed three using real epoch bindings and transitivity.
The resumed migration (base 5949497) removes five additional order-only
predicates and makes one conditional. These reductions do not replace an
order predicate with an equivalent fake resource.

| Constraint (target after predecessor) | Classification / rationale |
| --- | --- |
| ready display after journal | product policy: evidence available before GPU initialization |
| ready auth after display | product policy: preflight before capture consent is spent |
| ready pool after device | product policy: audio selection before GPU conversion allocation |
| ready link after source | product policy: local media readiness before remote connection |
| retired journal after auth | evidence sealing policy: record capture release |
| retired source after link | conservative media drain order across remote and local paths |
| ready peer after journal | product evidence policy |
| ready display after peer | product remote preflight policy |
| ready display after preflight | product OBS preflight policy |
| ready recorder after link | transport schedules startup and checks a single-use nominated receiver claim |
| retired recorder after link | transport schedules finalization and verifies a receipt for that receiver |
| retired source after recorder | conservative evidence/decoder drain order |
| ready production after recorder | optional output preparation policy |
| ready sender after production | product OBS setup policy |
| retired production after journal | terminal media receipt policy |

Removed predicates and ownership witnesses:

| Removed retirement predecessor | Witness |
| --- | --- |
| authorization before display | source and pool own display; authorization has no VA borrow |
| source before audio device | AudioTap owns the serial binding; source does not |
| journal before peer | terminal EvidencePeer separately holds the SSH endpoint |
| display before peer | no physical binding between local VA display and peer configuration |
| peer before run | actual journal, receiver and recorder bindings protect the run; peer has no run binding |

There are 13 explicit predicates in AuditedPipeline and two in
RemoteOutput. Sender now watches the required recorder before it consumes
the link. The recorder starts and finishes after the receiver. An ordinary
borrow would invert the required retirement direction. Transport checks
the claim and completion against the same physical ReceiverSession. A
replacement, nonzero exit or abort cannot certify the old recording. The startup/evidence constraints and media drain obligations
in the table are deliberately retained where no local capability proves
them redundant. The scenario checks actual protection and independent
retirement under injected authorization failure. The reduction is not a
proof that every remaining constraint is necessary.

## Validation and remaining acceptance gaps

The regression suite includes actual graph integration tests, a separate
bounded reference graph evaluator, exhaustive affine and retained-slot
sequences, failure injection and generation-ticket tests. The resumed
candidate adds a TLC model and independent finite trace refinement test;
see [model verification](../verification/model/README.md).
The actual one-shot pipeline still uses the shared Report for media receipts.
Recorder acquisition returns an owner before waiting for readiness. For the
remote receiver, recorder and OBS, unconfirmed retirement now returns an
error after requesting abort rather than certifying release from a local SSH
exit or an absent flush receipt. There is not yet a positive remote abort
receipt protocol. In such cases compensation may remain blocked until
process exit. Some native hosts continue to use their existing cleanup
contracts. The common model supports physical overlap when the
host opts in; it is not a claim that every native adapter can hand over
live generations. No new executor or worker was introduced.

Physical release gates: actual R10 retained/exclusive exclusion and GPU
completion, Gameplay Failure Isolation, Triple-Zero, ICE interoperability,
remote OBS recording/remote ownership evidence, long-run A/V and GPU
measurements. Performance noninferiority must be measured separately
from the semantic checks. No real capture authorization or release is
performed by the sandbox validation.

### Sandbox candidate checks

Against baseline 6f894e9, the final software suite passed 27 checks (all
applicable check commands): 99 Rust release tests, five ignored physical
or networking tests, debug runtime/scenario tests, C broker and OBS mock
tests, Python and CLI checks. The runtime has 57 tests, including 12 new
generation regression tests. The reference graph sequences, affine
transitions, and retained-slot sequences remain part of those tests.
The UDP capability probe returned EPERM in that historical environment.
The resumed environment supports private UDP/TCP; its ICE test still
requires upstream AF_NETLINK interface enumeration (see model verification).

See [benchmark measurements](../verification/benchmarks/generations.tsv).
The candidate preserves allocation-free readiness polling and the
identical-declaration allocation count, but costs more for some lookup,
observation, and update workloads. Performance noninferiority has not
been established. This is a draft review candidate, not adoption or
release approval. The Nix build matrix is separate from these checks.

## Indexed reconciliation after 7499521

The public declaration language is unchanged. The adapter defines one
DrivePorts value for source, epoch and journal. SenderInputs adds a transfer
claim and StreamInputs derives the corresponding watch from SenderPorts.
The native and test bindings use the same shapes. This avoids the eight
independently supplied Stream type parameters of the flat alias prototype.
SourceInputs stays a simple alias because it has no second projection.

Graph comparison merges ordered keys. It retains additions, removals and
changed contracts. For a settled snapshot, every previously bound reader
whose input disappeared has itself disappeared or changed its binding.
Both cases are seeds. Follow desired edges from producer to reader, and
also from affine consumer to producer since a consumed payload cannot be
reissued. This is a conservative closure. The physical pass still distinguishes
revision changes from identity changes. Temporal predicates grant no access
and contribute no propagation edges.

The rank and adjacency index is now built during topology validation.
This pays the index cost even at one-shot startup and avoids charging the
first localized update for a pass over unrelated nodes.
Affected keys run in validated order for preparation and acquisition. The
old generations run in acquisition order for propagation, including removed
keys. A candidate transition can change publication immediately, so further
planning uses all owners. Pending work, faults, stale observations and full
startup or withdrawal bypass the sparse shortcut. Both paths use the same
transition functions and physical evidence checks.

This reduces physical comparisons and effect planning. Flat render and
ordered graph comparison still visit unchanged declarations, structural
edits still validate the whole topology, and final status can scan the
registry. Index storage costs O(V + E) when used. No scheduler is added.

The differential test compares full and indexed generation/revision traces
on all 4096 length-three words over two value bits, a dependency selector
and an optional leaf. The independent graph, affine and external-completion
oracles remain separate. The incremental test counts equality calls on 64
unchanged declarations. The former traversal made 128 on insertion, the
indexed traversal makes 64 including the pure declaration comparison.


## Control plane changes from 43e46f1

| Work item | Implementation | Falsification test |
| --- | --- | --- |
| Dependency tracking | State reads install scoped weak subscriptions with unwind restoration | subscriptions.rs switches sources, removes a reader, nests apps and retries rejected renders |
| Progress and failure | Outcome reports a progress witness and the complete fault list | driver.rs rejects one branch while an independent branch becomes ready |
| Driver | step, drive and close use one transition kernel | external completion yields, automatic drain never repeats uncertain release |
| Incrementality | A write queues actual readers, equal exported values cut propagation | compare 1,024 five-snapshot histories with fresh values, check 4,096 discarded outputs |
| Native contracts | ReceiverSession claim, successful finish receipt and sender watch | transport tests reject reuse, wrong run, abort and unsuccessful exit |
| Programming model | One tracked read path and one foreground driver for both scenarios | native-ice session failure matrix and packaged live_recordings.py |

The declaration collector is scoped to the current synchronous Rust thread.
The application already owns non-Send state. Each successful evaluation
replaces its subscriptions. A rejected evaluation keeps the committed
cache and requeues its work. Component props and consumed exports must
have sound equality. External mutable state without a tracked read cannot
invalidate a pure computation. Do not place native effects in render.

An isolated batch of leaf readers can run without invoking the root.
If multiple readers change and one exports a consumed non-unit result,
replay the parent first. One result can control the presence or props
of another child. Visiting subscribers in key order could run a removed
child with invalid inputs.
Patch changed specs into the desired graph and the cached ancestors.
Topology edits stage a graph copy for validation before publication.
A changed consumed result, a change to temporal predicates or local state
membership, or an invalidated parent uses the transactional root path.
Only the affected cached paths are invalidated. An arbitrary root closure
can still enumerate every child. Scope::component conservatively treats
its returned value as observed even if the caller discards it. Use include
to omit that value dependency. These bounds do not apply to arbitrary
user computation, global health polling or physical drain waves.

The foreground driver has no authority over media scheduling. A synchronous
Task still borrows the graph until it returns. Driver retries do not create
a time limit on native operations. A successful capture shutdown still
requires ownership evidence independently of the returned progress.
