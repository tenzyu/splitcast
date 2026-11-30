#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
plugin=${XDG_CONFIG_HOME:-$HOME/.config}/obs-studio/plugins/splitcast-zero-obs
[[ -s build/splitcast-zero-obs.so && -x target/release/zc-obs-proxy ]] || { echo 'run build.sh first' >&2; exit 2; }
[[ ! -e "$plugin" ]] || { echo "Refusing to overwrite $plugin; uninstall own trial first" >&2; exit 2; }
mkdir -p "$plugin/bin/64bit" "$plugin/data"
install -m 755 build/splitcast-zero-obs.so "$plugin/bin/64bit/"
echo "Installed trial module: $plugin. Restart OBS manually."
