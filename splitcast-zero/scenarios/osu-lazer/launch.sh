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
  ''|session|auto|managed) ;;
  *) echo 'usage: launch.sh [auto|session|managed|arm|stop]'; exit 2;;
esac
mode=${1:-}
if [[ "$mode" == session && ! -t 0 ]]; then echo 'session requires a terminal' >&2; exit 2; fi
if [[ "$mode" == managed ]]; then
    # A separate session owns this control pipe; the game must not inherit it.
    work=${ZC_LAUNCH_EVIDENCE:?managed launch requires a run evidence directory}
    [[ -d "$work" && ! -L "$work" ]] || exit 2
    trap '' HUP
    exec 3<&0
else
    work=$(mktemp -d /tmp/splitcast-zero-obs.XXXXXX)
fi
mkdir -m 700 -- "$dir" || { echo "Existing trial runtime directory: $dir; stop previous trial or inspect stale directory" >&2; exit 2; }
control=
cleanup(){
    if [[ -n "$control" ]]; then
        for job in $(jobs -pr); do
            if [[ "$job" == "$control" ]]; then kill "$control" 2>/dev/null || :; fi
        done
        wait "$control" 2>/dev/null || :
    fi
    rm -f -- "$dir/ARM" "$dir/SOURCE" "$dir/socket" "$dir/BLOCKED"; rmdir -- "$dir" || true; }
trap cleanup EXIT
# Disarm on interrupt, do not kill the game or synthesize releases.
trap 'rm -f -- "$dir/ARM"; interrupted=1; echo "Disarmed; close osu! normally." >&2' INT TERM
printf 'Evidence: %s\n' "$work"
interrupted=0
if [[ "$mode" == auto || "$mode" == managed ]]; then
    # Choosing the capture launcher is the explicit authorization.
    export ZC_AUTO_ARM=1
    if [[ "$mode" == managed ]]; then stat -c "%d:%i" "$dir" > "$work/authorization-owned"; fi
    touch "$dir/ARM"
    printf 'Capture authorized; waiting for an eligible buffer\n'
elif [[ "$mode" == session ]]; then
    unset ZC_AUTO_ARM
    printf 'Start fullscreen osu! replay, then return here and press Enter to arm.\n'
else
    unset ZC_AUTO_ARM
    printf 'After fullscreen local replay starts, run: bash %q arm\nStop: bash %q stop\n' "$PWD/launch.sh" "$PWD/launch.sh"
fi
set +e
if [[ "$mode" == managed ]]; then
    "$proxy" "$dir/socket" "$dir/ARM" "osu!" bash "$PWD/producer.sh" </dev/null 3<&- >"$work/proxy.log" 2>&1 &
elif [[ "$mode" == session || "$mode" == auto ]]; then
    "$proxy" "$dir/socket" "$dir/ARM" "osu!" bash "$PWD/producer.sh" >"$work/proxy.log" 2>&1 &
else
    "$proxy" "$dir/socket" "$dir/ARM" "osu!" bash "$PWD/producer.sh" > >(tee "$work/proxy.log") 2>&1 &
fi
pid=$!
if [[ "$mode" == managed ]]; then
    # No kill or wait on the game when the session owner closes the pipe.
    # A killed CLI also closes the pipe; the remaining game is independent.
    (
        IFS= read -r -u 3 _ || :
        rm -f -- "$dir/ARM"
        : > "$work/authorization-released"
    ) 3<&3 &
    control=$!
    exec 3<&-
fi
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
