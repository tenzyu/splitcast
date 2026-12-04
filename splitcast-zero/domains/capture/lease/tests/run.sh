#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
bin=$(mktemp); trap 'rm -f "$bin"' EXIT
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread lease_protocol.c tests/test_protocol.c -o "$bin"
"$bin"
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread lease_protocol.c lease_broker.c tests/test_broker.c -o "$bin"
"$bin"
