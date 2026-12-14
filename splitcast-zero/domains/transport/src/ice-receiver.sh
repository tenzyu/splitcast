set -euo pipefail
umask 077
data="$HOME/.local/share/splitcast-zero"
cd "$data"
room=$1 peer=$2 stun=$3
[[ "$room" =~ ^[0-9a-f]{32}$ ]] || { echo "invalid run identity" >&2; exit 2; }
mkdir -p -- "$data/runs"
# A repeated identity must never truncate the earlier run.
mkdir -- "$data/runs/$room"
mkdir -- "$data/runs/$room/receiver"
cd "$data/runs/$room/receiver"
printf 'ZC_REMOTE_RUN_ID %s\n' "$room" >&2
receiver_bin=${4:-"$HOME/.local/share/cargo/bin/flestr-receiver"}
port=${5:-4570}
lifetime=${6:-180}
[[ "$lifetime" =~ ^[1-9][0-9]{1,3}$ ]] && (( lifetime >= 90 && lifetime <= 3780 )) || exit 2
# The 600 s diagnostic retains its original cap. Longer sessions have an
# explicit finite proportional cap; overflow still terminates the child.
scale=$(( (lifetime + 689) / 690 ))
ulimit -f $((65536 * scale))
stun_args=()
if [[ -n "$stun" ]]; then stun_args=(--stun "$stun"); fi
work=$(mktemp -d)
receiver= control= logger= timer=

# Only live jobs started by this invocation may be signaled.
running() {
    local job
    for job in $(jobs -pr); do
        [[ "$job" == "$1" ]] && return 0
    done
    return 1
}
stop() {
    local pid=$1
    [[ -n "$pid" ]] || return 0
    if running "$pid"; then
        kill -TERM "$pid" 2>/dev/null || :
        for ((i=0; i<20; i++)); do
            running "$pid" || break
            sleep 0.1
        done
        if running "$pid"; then kill -KILL "$pid" 2>/dev/null || :; fi
    fi
    wait "$pid" 2>/dev/null || :
}
cleanup() {
    trap - EXIT
    rm -f -- receiver.pid
    stop "$control"
    stop "$receiver"
    stop "$logger"
    stop "$timer"
    rm -rf -- "$work"
    echo "ZC_REMOTE_TEARDOWN children_reaped=true" >&2
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
mkfifo "$work/in" "$work/out"
: > receiver.log
exec 3<&0
"$receiver_bin" --transport udp --signaling stdio --headless --signal-room "$room" --bind "$peer:0" "${stun_args[@]}" --key-file "$data/local.key" --peer-key-file "$data/peer.pub" --stream-port "$port" --miss-policy gap-pass --exit-after-stream --playout-log receiver-playout.jsonl <"$work/in" >"$work/out" 2>receiver.stderr.log 3<&- &
receiver=$!
printf '%s\n' "$receiver" >receiver.pid
# A signaling reply must reach the peer while stdout is still open.
# Some awk implementations buffer FIFO input even with fflush() on output.
# Keep telemetry on its own descriptor and never write envelopes to disk.
route_output() {
    local line
    while IFS= read -r line || [[ -n "$line" ]]; do
        case "$line" in
            *'"envelope":'*) printf '%s\n' "$line" ;;
            *) printf '%s\n' "$line" >&4 ;;
        esac
    done
}
route_output <"$work/out" 3<&- 4>>receiver.log &
logger=$!
# The CLI only reads stdio during signaling. This forwarder owns SSH stdin
# until the session ends, making EOF observable even after ICE nomination.
forward_control() {
    local line
    while IFS= read -r line; do
        printf '%s\n' "$line"
    done
}
forward_control <&3 >"$work/in" 3<&- &
control=$!
exec 3<&-
# Bound this isolated diagnostic even if a dead network leaves TCP half-open.
sleep "$lifetime" &
timer=$!

# Receiver stdout EOF is not a completion receipt: the CLI can still be
# flushing media/audit or joining workers. Keep control and the bounded
# lifetime timer active while waiting for the actual process exit.
while :; do
    if ! running "$receiver"; then
        status=0
        wait "$receiver" || status=$?
        ended=$receiver
    else
        status=0
        ended=
        active=("$receiver" "$control" "$timer")
        [[ -z "$logger" ]] || active+=("$logger")
        wait -n -p ended "${active[@]}" || status=$?
        # A child can exit between jobs -pr and wait -n.
        if [[ -z "${ended:-}" && "$status" == 127 ]] && ! running "$receiver"; then
            status=0
            wait "$receiver" || status=$?
            ended=$receiver
        fi
    fi
    if [[ "${ended:-}" == "$receiver" ]]; then
        echo "ZC_REMOTE_EVENT receiver_exit status=$status" >&2
        receiver=
        stop "$control"; control=
        if [[ -n "$logger" ]]; then
            wait "$logger" || { log_status=$?; logger=; exit "$log_status"; }
            logger=
        fi
        exit "$status"
    fi
    if [[ -n "$logger" && "${ended:-}" == "$logger" && "$status" == 0 ]]; then
        logger=
        echo "ZC_REMOTE_EVENT stdout_eof awaiting_receiver_exit" >&2
        continue
    fi
    reason=unknown
    if [[ "${ended:-}" == "$control" ]]; then reason=control_lost
    elif [[ -n "$logger" && "${ended:-}" == "$logger" ]]; then reason=logger_failed
    elif [[ "${ended:-}" == "$timer" ]]; then reason=deadline
    fi
    echo "ZC_REMOTE_ABORT reason=$reason child_status=$status" >&2
    exit 1
done
