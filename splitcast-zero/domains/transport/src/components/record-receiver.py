"""Own one stream-copy recorder on the authenticated receiver host.

No media protocol, listener, or network fallback. A receipt covers this
recorder's file and exit only, not receiver playout or physical acceptance.
"""
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import select
import shutil
import signal
import subprocess
import sys
import time

MAX_BYTES = 13 * 1024 * 1024 * 1024
READY_SECONDS = 8
RUN_ID = re.compile(r"[0-9a-f]{32}\Z")
LISTENER = re.compile(rb"^Local media stream listening on tcp://127\.0\.0\.1:(\d+)\r?$", re.M)


def listener_port(path):
    with path.open("rb") as stream:
        found = LISTENER.search(stream.read(65536))
    if found:
        port = int(found.group(1))
        if 0 < port <= 65535:
            return port
    raise ValueError("missing receiver loopback listener announcement")


def tcp_connected(pid, port, proc=Path("/proc")):
    """Prove the owned recorder, not an unrelated client, connected."""
    try:
        inodes = set()
        for fd in (proc / str(pid) / "fd").iterdir():
            try:
                target = os.readlink(fd)
            except FileNotFoundError:
                continue
            if target.startswith("socket:[") and target.endswith("]"):
                inodes.add(target[8:-1])
        remote = f"0100007F:{port:04X}"
        with (proc / str(pid) / "net/tcp").open() as table:
            next(table, None)
            for line in table:
                fields = line.split()
                if len(fields) > 9 and fields[2] == remote and fields[3] == "01" and fields[9] in inodes:
                    return True
    except FileNotFoundError:
        return False
    return False


def check_control():
    readable, _, _ = select.select([0], [], [], 0)
    if readable:
        # Control carries no messages. EOF or unexpected bytes revokes the
        # recorder session, without signalling the game or receiver.
        os.read(0, 1)
        raise RuntimeError("recorder control lost")


def prepare_child(max_bytes, parent_pid):
    resource.setrlimit(resource.RLIMIT_FSIZE, (max_bytes, max_bytes))
    # Linux: terminate the owned ffmpeg even if its supervisor is SIGKILLed.
    # Check the fork-to-prctl race before exec.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(1, signal.SIGKILL, 0, 0, 0) != 0 or os.getppid() != parent_pid:
        os._exit(125)


def interrupted(signum, _frame):
    raise InterruptedError(f"recorder interrupted: signal {signum}")


def seal(run_id, directory, max_bytes):
    recording = directory / "recording.mkv"
    digest = hashlib.sha256()
    with recording.open("rb") as stream:
        size = os.fstat(stream.fileno()).st_size
        if not 0 < size <= max_bytes:
            raise ValueError("recording missing, empty or oversized")
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
        os.fsync(stream.fileno())
    value = {"schema": 1, "scope": "recorder-file", "run_id": run_id,
             "exit_code": 0, "bytes": size, "sha256": digest.hexdigest()}
    pending = directory / "recorder-receipt.tmp"
    with pending.open("x") as stream:
        json.dump(value, stream, separators=(",", ":"))
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())
    final = directory / "recorder-receipt.json"
    os.replace(pending, final)
    try:
        fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    except OSError:
        final.unlink(missing_ok=True)
        raise
    return value


def run(run_id, seconds, root, ffmpeg, max_bytes):
    # Defense in depth: the sender supplies its stricter bitrate-derived cap.
    if not RUN_ID.fullmatch(run_id) or not 3 <= seconds <= 3600:
        raise ValueError("invalid recorder identity or duration")
    cap = min(MAX_BYTES, 3 * 1024 * 1024 * 1024 * ((seconds + 599) // 600))
    if not 1 <= max_bytes <= cap:
        raise ValueError("invalid recorder identity, duration or byte bound")
    session = root / run_id
    port = listener_port(session / "receiver/receiver.stderr.log")
    directory = session / "recorder"
    directory.mkdir(mode=0o700)  # never reuse an old directory
    child = None
    started = time.monotonic()
    try:
        check_control()
        parent_pid = os.getpid()
        with (directory / "recorder.stderr.log").open("xb") as log:
            child = subprocess.Popen([
                ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "warning",
                "-xerror", "-i", f"tcp://127.0.0.1:{port}",
                "-map", "0:v:0", "-map", "0:a:0", "-c", "copy",
                "-f", "matroska", "-n", str(directory / "recording.mkv"),
            ], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log,
                preexec_fn=lambda: prepare_child(max_bytes, parent_pid), start_new_session=True)
            while True:
                check_control()
                if child.poll() is not None:
                    raise RuntimeError(f"recorder exited before readiness: {child.returncode}")
                if tcp_connected(child.pid, port):
                    break
                if time.monotonic() - started >= READY_SECONDS:
                    raise TimeoutError("recorder TCP readiness deadline")
                time.sleep(.025)
            print(f"ZC_RECORDER_READY {run_id}", flush=True)
            while child.poll() is None:
                check_control()
                if time.monotonic() - started >= seconds + 45:
                    raise TimeoutError("recorder session deadline")
                time.sleep(.05)
            if child.returncode != 0:
                raise RuntimeError(f"recorder failed: {child.returncode}")
        receipt = seal(run_id, directory, max_bytes)
        print(f"ZC_RECORDER_FLUSHED {run_id} {receipt['bytes']} {receipt['sha256']}", flush=True)
        return receipt
    finally:
        if child is not None and child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=2)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=2)


if __name__ == "__main__":
    os.umask(0o077)
    for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, interrupted)
    executable = shutil.which("ffmpeg")
    if not executable:
        raise SystemExit("ffmpeg missing on receiver")
    run(sys.argv[1], int(sys.argv[2]), Path.home() / ".local/share/splitcast-zero/runs", executable, int(sys.argv[3]))
