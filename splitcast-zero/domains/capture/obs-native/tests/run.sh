#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
bin=$(mktemp);trap 'rm -f "$bin"' EXIT
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread transport.c tests/test_transport.c -o "$bin"
"$bin"
for f in host-build.sh build.sh install.sh uninstall.sh launch.sh; do bash -n "$f"; done
