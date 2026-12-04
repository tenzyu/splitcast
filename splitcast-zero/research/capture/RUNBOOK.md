# Local capture candidate

This candidate changes only the pinned wl-screenrec 0.3.2 source. It keeps the existing workspace and host configuration untouched. The outer mio poll loop admits copies only when the existing state owns an Allocd frame. A protocol frame can be allocated immediately after completion, but the actual capture request, RGB allocation and mapping are deferred. No additional Rust dependency, thread or unsafe code. The opt-in path fails closed on source stop, output removal and copy failure; format changes and upstream flush behavior are not yet accepted. No independent timer callbacks are installed. Logical cessation does not prove physical resource release.

The clock allows one admission per absolute slot and discards earlier expired slots. A late admission can be close to the next slot; this is not a strict minimum inter-request interval. Counters describe request calls and processed ready/failed callbacks, not GPU completion or decoded-frame count. Stop or renegotiation can leave unmatched work.

## Build and pure tests

From repository root:

```sh
cd splitcast-zero/domains/capture
nix shell github:NixOS/nixpkgs/e21fec321d73511849707a7585e4ea155ee4bf40#rustc -c sh -c 'set -eu; t=$(mktemp -d); trap "rm -rf \"$t\"" EXIT; rustc --edition=2024 --test tests.rs -o "$t/tests"; "$t/tests"'
nix build --impure --file package.nix --out-link result
./result/bin/wl-screenrec --help
```

Authoring checks: every patch anchor uniquely matched the source at 73b589070f03b47d144ad16de5b65c611d037cea, and generated hunk reconstruction matched the intended replacements. No Rust compiler or Nix was available in the authoring container; actual patch application, compilation and physical execution are OPEN.

## Diagnostic only (operator)

Use the existing authorized Jay protocol access; no new permission. Output capture only, to a null sink. Keep the game focused and use matched OFF/ON/OFF runs (180 s each after warmup, repeat). Stop with Ctrl-C. Do not trace all protocol messages during performance measurements.

```sh
jay run-privileged "$PWD/result/bin/wl-screenrec" \
  --capture-backend ext-image-copy-capture --acquisition-fps 60 \
  --codec avc --low-power on --encode-pixfmt nv12 --gop-size 120 \
  --ffmpeg-encoder-options 'rc_mode=CQP,qp=23,bf=0' \
  --ffmpeg-muxer null -f /dev/null
```

Omit --max-fps initially to avoid its encoder lookahead and double temporal selection. Independently test a private local MKV if authorized, inspect decoded cadence, distinct content and PTS gaps; no raw captures in Git. Record the acquisition_summary line, elapsed active window, exact package identity and gameplay/thermal/audio evidence. A null sink alone cannot establish cadence. Stop and unlink the local result to roll back. The physical gates in README.md remain open. No game-only source yet; never deploy or use this output path as a product fallback.
