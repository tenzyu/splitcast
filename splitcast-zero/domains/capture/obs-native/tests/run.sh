#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
bin=$(mktemp);trap 'rm -f "$bin"' EXIT
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread transport.c tests/test_transport.c -o "$bin"
"$bin"
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread transport.c lease_broker.c tests/test_broker.c -o "$bin"
"$bin"
cc -std=c11 -O2 -Wall -Wextra -Werror obs/import_cache.c tests/test_cache.c -o "$bin"
"$bin"
cc -std=c11 -O2 -Wall -Wextra -Werror -Itests/stubs obs/import_cache.c tests/test_source.c -o "$bin"
"$bin"
for f in host-build.sh build.sh install.sh uninstall.sh launch.sh; do bash -n "$f"; done
