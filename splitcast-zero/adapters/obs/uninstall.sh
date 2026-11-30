#!/usr/bin/env bash
set -euo pipefail
plugin=${XDG_CONFIG_HOME:-$HOME/.config}/obs-studio/plugins/splitcast-zero-obs
[[ -f "$plugin/bin/64bit/splitcast-zero-obs.so" ]] || exit 0
rm -- "$plugin/bin/64bit/splitcast-zero-obs.so"
rmdir -- "$plugin/bin/64bit" "$plugin/bin" "$plugin/data" "$plugin" || true
