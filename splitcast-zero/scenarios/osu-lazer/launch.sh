#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
[[ -n "${WAYLAND_DISPLAY:-}" && -n "${XDG_RUNTIME_DIR:-}" ]] || { echo 'BLOCKED: native Wayland session required'; exit 2; }
command -v osu-lazer >/dev/null
proxy=${ZC_OBS_PROXY:-../../domains/capture/wayland/target/release/zc-obs-proxy}
[[ -x "$proxy" ]] || { echo 'build domains/capture/wayland or supply ZC_OBS_PROXY'; exit 2; }
# Inherited hook or capture environment could accidentally enable Phase4ms too.
if [[ -n "${LD_PRELOAD:-}" || -n "${OBS_VKCAPTURE:-}" || -n "${OBS_VKCAPTURE_GL_FPS:-}" || -n "${OBS_VKCAPTURE_GL_SYNC:-}" ]]; then echo 'BLOCKED: unset capture injection environment (preserve other known-good game settings)' >&2; exit 2; fi
umask 077
dir=$XDG_RUNTIME_DIR/splitcast-zero-obs
case ${1:-} in
  arm) [[ -d "$dir" && -S "$dir/socket" && ! -L "$dir" && ! -e "$dir/BLOCKED" ]] || { echo "Trial unavailable or blocked; restart osu! via trial" >&2; exit 2; }; touch "$dir/ARM"; exit;;
  stop) [[ -d "$dir" && ! -L "$dir" ]] && rm -f -- "$dir/ARM"; exit 0;;
  ''|session|auto) ;;
  *) echo 'usage: launch.sh [auto|session|arm|stop]'; exit 2;;
esac
mode=${1:-}
if [[ "$mode" == session && ! -t 0 ]]; then echo 'session requires a terminal' >&2; exit 2; fi
mkdir -m 700 -- "$dir" || { echo "Existing trial runtime directory: $dir; stop previous trial or inspect stale directory" >&2; exit 2; }
work=$(mktemp -d /tmp/splitcast-zero-obs.XXXXXX)
cleanup(){ rm -f -- "$dir/ARM" "$dir/SOURCE" "$dir/socket" "$dir/BLOCKED"; rmdir -- "$dir" || true; }
trap cleanup EXIT
# Disarm on interrupt, do not kill the game or synthesize releases.
trap 'rm -f -- "$dir/ARM"; interrupted=1; echo "Disarmed; close osu! normally." >&2' INT TERM
printf 'Evidence: %s\n' "$work"
interrupted=0
if [[ "$mode" == auto ]]; then
    # Choosing the capture launcher is the explicit authorization.
    export ZC_AUTO_ARM=1
    touch "$dir/ARM"
    printf 'Capture authorized until osu! exits; waiting for an eligible buffer\n'
elif [[ "$mode" == session ]]; then
    unset ZC_AUTO_ARM
    printf 'Start fullscreen osu! replay, then return here and press Enter to arm.\n'
else
    unset ZC_AUTO_ARM
    printf 'After fullscreen local replay starts, run: bash %q arm\nStop: bash %q stop\n' "$PWD/launch.sh" "$PWD/launch.sh"
fi
set +e
if [[ "$mode" == session || "$mode" == auto ]]; then
    "$proxy" "$dir/socket" "$dir/ARM" "osu!" bash "$PWD/producer.sh" >"$work/proxy.log" 2>&1 &
else
    "$proxy" "$dir/socket" "$dir/ARM" "osu!" bash "$PWD/producer.sh" > >(tee "$work/proxy.log") 2>&1 &
fi
pid=$!
if [[ "$mode" == session ]]; then
    while kill -0 "$pid" 2>/dev/null && [[ $interrupted == 0 && ! -e "$dir/BLOCKED" ]]; do
        if read -r -t 1; then
            if [[ -S "$dir/socket" && ! -e "$dir/BLOCKED" ]]; then
                touch "$dir/ARM"
                printf 'Armed. Press Enter again to disarm, or close osu! normally.\n'
                while kill -0 "$pid" 2>/dev/null && [[ $interrupted == 0 && -e "$dir/ARM" ]]; do
                    if read -r -t 1; then rm -f -- "$dir/ARM"; break; fi
                done
                rm -f -- "$dir/ARM"
                printf 'Disarmed. Close osu! normally.\n'
                break
            fi
            printf 'Not ready; press Enter again when fullscreen osu! is ready.\n'
        fi
    done
fi
while :; do wait "$pid"; rc=$?; if kill -0 "$pid" 2>/dev/null; then continue; fi; break; done
exit "$rc"
