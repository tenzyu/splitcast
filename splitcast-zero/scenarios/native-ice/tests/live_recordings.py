"""Run with the splitcast-zero binary. Real TCP, NUT, muxers and decoders.

The synthetic receiver owns one listener and keeps one primary subscriber
throughout. Each new subscriber gets a self-contained NUT stream. The primary
must decode *every* frame and timestamp identically to uninterrupted playback.
"""
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time

FFMPEG = ["ffmpeg", "-nostdin", "-v", "error", "-xerror"]
RUN = "c" * 32


def nut(seconds, frequency):
    return subprocess.check_output(FFMPEG + [
        "-f", "lavfi", "-i", "testsrc2=size=64x64:rate=10",
        "-f", "lavfi", "-i", f"sine=frequency={frequency}:sample_rate=48000",
        "-t", str(seconds), "-c:v", "libx264", "-preset", "ultrafast",
        "-tune", "zerolatency", "-c:a", "pcm_s16le", "-f", "nut", "pipe:1"
    ], timeout=15)


def decode():
    return FFMPEG + [
        "-analyzeduration", "100000", "-probesize", "32768", "-i", "pipe:0",
        "-map", "0:v:0", "-map", "0:a:0", "-flush_packets", "1", "-f", "framehash", "pipe:1"
    ]


def hashes(payload):
    frames = subprocess.check_output(decode(), input=payload, timeout=10)
    streams = [[], []]
    for row in frames.splitlines():
        if not row.startswith(b"#"):
            stream, *_, digest = row.split(b",")
            streams[int(stream)].append(digest.strip())
    return streams


def expect(controller, status):
    expected = f"RECORDING {status}\n".encode()
    deadline = time.monotonic() + 10
    received = b""
    while not received.endswith(b"\n"):
        left = deadline - time.monotonic()
        if left <= 0 or not select.select([controller.stdout], [], [], left)[0]:
            raise TimeoutError((expected, received))
        byte = controller.stdout.read(1)
        if not byte:
            raise RuntimeError(("controller stopped", controller.poll(), received))
        received += byte
    if received != expected:
        raise AssertionError((expected, received))


def await_media(path):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        packets = subprocess.run(
            ["ffprobe", "-v", "error", "-show_entries", "packet=stream_index",
             "-of", "csv=p=0", path.with_suffix(".mkv.part")],
            capture_output=True, timeout=5,
        )
        if {b"0", b"1"}.issubset(packets.stdout.splitlines()):
            return
        time.sleep(.02)
    raise TimeoutError((path, "missing staged A/V packets"))


def exercise(controller, listener, takes, advance):
    def request(n):
        controller.stdin.write(f"{n}\n".encode())
        expect(controller, f"active={n}" if n else "idle")
        advance()

    def record(n, source, eof=False):
        request(n)
        conn, _ = listener.accept()
        with conn:
            conn.settimeout(5)
            if n == 1:
                request(n)
                if select.select([listener], [], [], 0)[0]:
                    raise AssertionError("duplicate desired state subscribed twice")
            path = takes / f"{n}.mkv"
            # Keep feeding packets while FFmpeg services its quit request.
            # Closing the writer here would turn a detach into upstream EOF.
            for offset in range(0, len(source), 8192):
                if offset == 16 * 8192:
                    advance()
                    await_media(path)
                    if path.exists():
                        raise AssertionError("published before retirement")
                    if eof:
                        controller.stdin.close()
                    else:
                        controller.stdin.write(b"0\n")
                try:
                    conn.sendall(source[offset:offset + 8192])
                except (BrokenPipeError, ConnectionResetError):
                    break
                if select.select([controller.stdout], [], [], .025)[0]:
                    break
            if eof:
                if controller.wait(timeout=10):
                    raise AssertionError("failed shutdown")
            else:
                expect(controller, "idle")
            advance()
        data = path.read_bytes()
        for actual, reference in zip(hashes(data), hashes(source)):
            if len(actual) < 3 or actual != reference[:len(actual)]:
                raise AssertionError((path, "invalid decoded A/V prefix", len(actual)))
        return data

    advance()
    first = record(1, nut(12, 440))
    request(99)
    conn, _ = listener.accept()
    with conn:
        conn.settimeout(5)
        conn.sendall(b"truncated subscription")
    expect(controller, "failed=99")
    request(0)
    # A stale receiver capability cannot authorize another subscription.
    pid = Path("receiver.pid")
    saved = pid.read_bytes()
    pid.write_text("0\n")
    controller.stdin.write(b"3\n")
    expect(controller, "failed=3")
    pid.write_bytes(saved)
    request(0)
    if select.select([listener], [], [], 0)[0]:
        raise AssertionError("stale receiver subscribed")
    record(2, nut(12, 880), eof=True)
    advance()
    if sorted(p.name for p in takes.iterdir()) != ["1.mkv", "2.mkv"]:
        raise AssertionError(list(takes.iterdir()))
    if (takes / "1.mkv").read_bytes() != first:
        raise AssertionError("prior take changed")


def run(binary, home, listener):
    run_dir = home / ".local/share/splitcast-zero/runs" / RUN
    receiver = run_dir / "receiver"
    receiver.mkdir(parents=True)
    os.chdir(receiver)
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    listener.settimeout(8)
    address = listener.getsockname()
    (receiver / "receiver.stderr.log").write_text(
        f"Local media stream listening on tcp://127.0.0.1:{address[1]}\n"
    )
    (receiver / "receiver.pid").write_text(f"{os.getpid()}\n")

    for run_id, guard in [(RUN, "0"), ("../" + RUN, "1")]:
        denied = subprocess.run(
            [binary, "recordings", run_id], input=b"1\n", timeout=5,
            env={**os.environ, "HOME": str(home), "ZC_ISOLATED_PROBE": guard},
            capture_output=True,
        )
        if not denied.returncode or (run_dir / "takes").exists():
            raise AssertionError("guard bypass")
    media = nut(30, 220)
    reference = subprocess.check_output(decode(), input=media, timeout=15)
    with socket.create_connection(address, timeout=5) as reader, tempfile.TemporaryFile() as frames:
        writer, _ = listener.accept()
        with writer, subprocess.Popen(decode(), stdin=reader, stdout=frames) as player:
            writer.settimeout(5)
            position = 0

            def advance():
                nonlocal position
                previous = os.fstat(frames.fileno()).st_size
                end = position + len(media) // 16
                writer.sendall(media[position:end])
                position = end
                deadline = time.monotonic() + 5
                while os.fstat(frames.fileno()).st_size <= previous:
                    if player.poll() is not None or time.monotonic() >= deadline:
                        raise AssertionError("primary decoder stalled")
                    time.sleep(.01)

            try:
                with subprocess.Popen(
                    [binary, "recordings", RUN], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                    env={**os.environ, "HOME": str(home), "ZC_ISOLATED_PROBE": "1"}, bufsize=0
                ) as controller:
                    try:
                        exercise(controller, listener, run_dir / "takes", advance)
                    finally:
                        controller.stdin.close()
                        try:
                            controller.wait(timeout=8)
                        except subprocess.TimeoutExpired:
                            controller.kill()
                writer.sendall(media[position:])
                writer.shutdown(socket.SHUT_WR)
                if player.wait(timeout=10):
                    raise AssertionError("primary failed")
                frames.seek(0)
                if frames.read() != reference:
                    raise AssertionError("primary decoded frame or timestamp mismatch")
            finally:
                if player.poll() is None:
                    player.kill()
    print("live recordings passed: primary A/V framehash, duplicate, failure, reattach, two A/V hashes")


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory() as temp, socket.socket() as listener:
        start = Path.cwd()
        try:
            run(binary, Path(temp), listener)
        finally:
            os.chdir(start)
