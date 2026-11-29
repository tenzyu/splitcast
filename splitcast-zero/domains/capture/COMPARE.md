# Compare admission policies

Read RESEARCH-CONTRACT.md first. The original acquisition.rs and patch are unchanged. Both derivations now select one clock source before invoking the shared package-common.nix, so the upstream postPatch runs once and only the selected file is copied. B built and ran on the operator's host at c194719. See [diagnostic and baseline correction](EVIDENCE-20261129-START-TO-START.md). Formal physical acceptance remains open. The first B build at ace8b71 failed in postPatch because cp inherited read-only store file permissions and the second cp attempted to overwrite it. A local non-root shell fixture reproduced the double-copy failure and verified that a single selected-source copy succeeds. The operator's subsequent successful execution establishes a usable B binary after the fix; pure unit-test results were not supplied. The variant has no global slot counter, so skipped_slots=0 means not applicable. The same ext-only backend restriction, Stop behavior, timestamp issue and output-only privacy limitation apply.

From this directory in an isolated worktree:

```sh
nix shell github:NixOS/nixpkgs/e21fec321d73511849707a7585e4ea155ee4bf40#rustc -c sh -c 'set -eu; t=$(mktemp -d); trap "rm -rf \"$t\"" EXIT; rustc --edition=2024 --test tests-start-to-start.rs -o "$t/tests"; "$t/tests"'
nix build --impure --file package-start-to-start.nix --out-link result-start-to-start
./result-start-to-start/bin/wl-screenrec --help
```

Use the existing RUNBOOK.md command, replacing only the executable with "$PWD/result-start-to-start/bin/wl-screenrec". Do not use auto. Keep baseline result separate, do not modify the active system. Initial null-sink diagnostics do not establish decoded output or timestamp acceptance. Stop with Ctrl-C. The next investigation is timestamp semantics. Defer encoder ablation unless a contemporary matched OFF comparison establishes residual interference. No new broad physical run is required yet. Record exact output paths, experiment conditions and measured counters. Do not combine a pacing change with a timestamp fix in the A/B comparison.

Rollback: retain baseline and remove the new result symlink if desired. No product/host changes.
