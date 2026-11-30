set -euo pipefail
umask 077
cd "$HOME/.local/share/splitcast-zero"
room=$1 peer=$2 stun=$3
receiver_bin=${4:-"$HOME/.local/share/cargo/bin/flestr-receiver"}
port=${5:-4570}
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
"$receiver_bin" --transport udp --signaling stdio --headless --signal-room "$room" --bind "$peer:0" "${stun_args[@]}" --key-file local.key --peer-key-file peer.pub --stream-port "$port" --miss-policy gap-pass --exit-after-stream --playout-log receiver-playout.jsonl <"$work/in" >"$work/out" 2>receiver.stderr.log 3<&- &
receiver=$!
awk '/"envelope":/ {print; fflush(); next} {print >> "receiver.log"; fflush("receiver.log")}' <"$work/out" 3<&- &
logger=$!
# The CLI only reads stdio during signaling. This forwarder owns SSH stdin
# until the session ends, making EOF observable even after ICE nomination.
cat <&3 >"$work/in" 3<&- &
control=$!
exec 3<&-
# Bound this isolated diagnostic even if a dead network leaves TCP half-open.
sleep 180 &
timer=$!

status=0
ended=
wait -n -p ended "$receiver" "$control" "$logger" "$timer" || status=$?
if [[ "${ended:-}" == "$receiver" ]]; then
    receiver=
    # Receiver finished independently; drain its output before reporting exit.
    stop "$control"; control=
    wait "$logger" || { log_status=$?; logger=; exit "$log_status"; }
    logger=
    exit "$status"
fi
if [[ "${ended:-}" == "$logger" && "$status" == 0 ]]; then
    logger=
    # stdout EOF can be observed before Bash reaps the normal receiver exit.
    for ((i=0; i<20; i++)); do
        running "$receiver" || break
        sleep 0.1
    done
    if ! running "$receiver"; then
        wait "$receiver" || status=$?
        receiver=
        exit "$status"
    fi
fi
echo "ZC_REMOTE_ABORT control_or_output_lost_or_deadline" >&2
exit 1
