# Model validation

Baseline: 2c74ec699234c9a88c5a2a5df88618e1d2a6262b.
All commands ran in the isolated development sandbox. No real capture
session, remote OBS output or production host was started.

The two regression counterexamples in reactive/tests/model.rs failed against
the baseline before implementation. Both pass against this candidate.

The phase/effect decision table has 80 cases; the retirement table checks
12 outcome cases. A separate fact-based graph interpreter compares 4,096
three-action sequences (12,288 steps) against actual App mount/retire traces,
owner counts and pending status. This is bounded testing, not an unbounded
proof. Existing retained and affine sequence tests are also retained.

Actual native-ice composition tests substitute native effects, not the
runtime. They retain the same expected counts (4 local, 12 loopback,
14 remote, 16 remote with OBS), check the same startup/drain partial orders,
and inject a failure at each of the 16 remote-OBS mounts and retirements.
No-op and keyed sibling reordering preserve native stamps; red/green
evaluation skips validation and commit for equal declarations.

Rust release tests across the listed crates: 87 passed,
0 failed, 5 ignored (not counted as passing).
C and Python harnesses also exercise the OBS adapter with mocked graphics,
foreign host graph, process receipts, capture broker and verifier.

```tsv
boundary	0
diff	0
runtime-release	0
scenario-release	0
evidence	0
control	0
audio	0
production-rust	0
lease	0
wayland	0
encoding	0
vpp-build	0
transport	0
flestr	0
c-broker	0
obs-mock	0
ffi	0
production-graph	0
osu-launcher	0
verifier	0
native-python	0
cli-build	0
cli-guard	0
runtime-debug	0
scenario-debug	0
lifecycle-demo	0
python-syntax	0
shell-syntax	0
udp-capability	1
managed-loopback	BLOCKED_UDP
upstream-interop	BLOCKED_UDP
```

UDP capability probe failed with EPERM. Managed loopback and upstream ICE
interoperability were not run. The real FFmpeg NUT TCP loopback test was
also skipped (EPERM); the other 15 native Python tests passed. No sandbox
restriction was bypassed.

See [benchmark protocol and results](benchmarks/README.md). Allocation
counts and no-op validation/commit counters are direct evidence; timing
samples under concurrent build load are noisy, including pinned samples.
The OBS hot-path samples disagree in direction, so physical performance
non-regression is not established.

The [model specification](../reactive/COMPUTATIONAL-MODEL.md) lists
remaining semantic gaps and physical release gates. This does not approve
a release. ## Nix builds

All seven candidate build jobs completed with exit code 0. The code tree
was unchanged during the builds; this subsequent change is documentation
only, outside the Nix source filesets.

| Installable | Sandbox job | Output |
| --- | --- | --- |
| `.#splitcast-zero` | `64d4d2004b644ea69788654c252dbabf` | `/nix/store/f8sbhwxis2na5f2nxprfb56ppda2wcgq-splitcast-zero-native-ice-probes-0.1.0` |
| `.#zero-obs-plugin` | `4c1bf3ffef2c4b548c9219493a5a7c5b` | `/nix/store/aixy7r5g36n6ll40m3jd7cvhp8avp402-splitcast-zero-obs-0.1.4` |
| `.#zero-production` | `4493c21ea2ae44b88e6d782c749ed4ac` | `/nix/store/r6wvzypgs3kfmyx7mhwvj0nl27fcxir1-splitcast-zero-production` |
| `.#checks.x86_64-linux.zero-capture` | `00a709d1ab1f4d4585b6018a852637da` | `/nix/store/y24s95x53b1sp8ppbwg64gxl2cbdvri5-splitcast-zero-capture-check-0.1.4` |
| `.#zero-vpp-probe` | `30c1f08d3c6d469cab55e152c9d0b385` | `/nix/store/a5i1pqy27f44b4bq465xjsy7qhqwhrm1-splitcast-zero-encoding-0.1.0` |
| `.#zero-encoder-probes` | `358ccd7d336e4a6db8ae2eddb0f312a1` | `/nix/store/b948di2q72s05a0xcvnj2x5y2lf1xbxg-splitcast-zero-encoder-probes-0.1.0` |
| `.#zero-transport-probes` | `e651e8e4f3dc41b0b0202c3a817d383d` | `/nix/store/qglfzg7jn35l981lw1v9izmq4l280i9x-splitcast-zero-transport-probes-0.1.0` |
