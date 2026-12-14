# Generational reconciliation: finite verification

Resume base: 59494971d2a621d33962c80966523dee78619ad2.
The model and refinement tests are verification artifacts, not a second runtime.

## State and refinement mapping

| TLA+ quantity/action | Runtime witness |
| --- | --- |
| physical identity, phase | Registry.owners, Mounted.phase |
| Publish / Revoke | primary index, publish and revoke_invalid |
| Deps / Protected | acquisition-time bindings, drain eligibility and unresolved fault holds |
| UnknownAcquire / holds | non-callable generation-indexed fault tombstone |
| Ready / Retire / Replay | exact operation completion; cancelled and stale tickets cannot authorize a new generation |
| Shutdown | explicit compensation, not automatic retries |

The independent oracle in reactive/tests/refinement.rs defines the expected
two-generation facts without importing Phase, reconcile, or the registry.
It exhausts 3 x 7^4 = 7,203 completion/cancellation traces, comparing owner
counts, acquisition/release, publication, accepted completions, faults and an
independent resource. Additional tests cover actual old-reader bindings,
exclusive capacity, transitive unavailability, and unknown acquisition/drop.
The three new counterexamples (old synchronous retirement failure, old async
retirement failure, transitive mask) failed on the resume base before fixes.

## Run

Use the realized zero-encoding toolchain. From the repository root:

    cargo test --release --locked --offline --manifest-path splitcast-zero/reactive/Cargo.toml
    cargo test --locked --offline --manifest-path splitcast-zero/reactive/Cargo.toml
    cd splitcast-zero/verification/model
    for mode in Exclusive Retained Parallel; do
      JAVA_TOOL_OPTIONS=-Xmx1g tlc -workers 2 -config "$mode.cfg" Generations.tla
    done

On a sandbox worker submit the TLC commands together in a private loopback job (Java
RMI requires TCP bind). Put TLC metadata outside the source tree if desired.
TLC 1.7.4 checked finite reachability and both temporal properties,
with weak fairness of advancement and retained revocation. Conditional
drain requires a shutdown request and no faults. Conditional publication
requires stable replacement intent and no faults. Unknown completion is
not assumed to finish.

| Mode | Generated | Distinct | Result |
| --- | ---: | ---: | --- |
| Exclusive | 11466 | 956 | PASS |
| Retained | 32500 | 2644 | PASS |
| Parallel | 50017 | 3986 | PASS |

All three final runs had zero states left on queue and no errors.
There are five physical identities: two producer generations, one reader per
producer, and an independent resource. No unbounded generation creation,
arbitrary graph topology, native GPU semantics, actual scheduling deadlines,
or ticket serial space is modeled. The Rust trace oracle covers a restricted
two-owner subset and is not a machine-checked refinement proof of all Rust.
The runtime's actual ticket tests also check application, generation, serial
and operation kind.

## Actual communication results

The pinned Flestr 750a70f receiver package builds. Managed sender/receiver
retirement after affine Driver transfer succeeds in the private UDP profile.
The corrected FFmpeg recorder test uses the actual TCP stream, MKV stream
copy, full decode, SHA-256 and archive verification (7 tests, no skips).
The upstream ICE CLI interop test fails before nomination: the pinned
flestr-net bind_candidates calls if_addrs::get_if_addrs even for explicit
binds, and the profile rejects AF_NETLINK (EAFNOSUPPORT, OS error 97).
Interface inspection via /proc/net/dev confirms the private loopback
namespace, but cannot replace upstream's required interface-index lookup.
Neither the pinned dependency nor the sandbox syscall policy is modified
to manufacture a pass. Full ICE, remote abort receipts, real Capture and GPU
fences, Gameplay Failure Isolation and Triple-Zero remain separate gates.
