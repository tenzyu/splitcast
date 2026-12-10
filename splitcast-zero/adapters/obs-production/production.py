"""An isolated, recording-only OBS consumer of the existing flestr NUT bridge.

The remote producer owns neither the game nor the receiver. It never modifies
an existing OBS profile or starts streaming. The GPU display, if requested,
must already be authorized; software/Xvfb is a distinct diagnostic backend.
"""
import base64
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import secrets
import select
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import shutil
import time

from websockets.sync.client import connect
from reactive_ffi import Graph, Host

ID = re.compile(r"[0-9a-f]{32}\Z")
LISTENER = re.compile(rb"^Local media stream listening on tcp://127\.0\.0\.1:(\d+)\r?$", re.M)
MAX_BYTES = 1536 * 1024 * 1024
W, H, FPS = 1920, 1080, 60
# Never open an external service. This is the local OBS-control connection.
LOOPBACK = "127.0.0.1"


def control():
    readable, _, _ = select.select([0], [], [], 0)
    if not readable:
        return None
    return os.read(0, 64)


def wait(label, observe, seconds, children=()):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if control() is not None:
            raise RuntimeError("production control lost during " + label)
        if any(p.poll() is not None for p in children):
            raise RuntimeError("owned child exited during " + label)
        value = observe()
        if value is not None and value is not False:
            return value
        time.sleep(.05)
    raise TimeoutError(label)


def stop_child(child):
    if child is None:
        return
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait(timeout=5)


def child_limit(parent, max_bytes=MAX_BYTES):
    # A crashed supervisor cannot leave an owned OBS/Xvfb alive.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(1, signal.SIGKILL, 0, 0, 0) != 0 or os.getppid() != parent:
        os._exit(125)
    resource.setrlimit(resource.RLIMIT_FSIZE, (max_bytes, max_bytes))


def display(directory, env, backend, log):
    if backend == "gpu":
        if not env.get("DISPLAY"):
            raise RuntimeError("GPU composition requires existing authorized DISPLAY")
        return None
    auth = directory / "xauthority"
    fields = (b"", b"", b"MIT-MAGIC-COOKIE-1", secrets.token_bytes(16))
    auth.write_bytes(struct.pack(">H", 65535) + b"".join(struct.pack(">H", len(v)) + v for v in fields))
    ready = directory / "display-number"
    parent = os.getpid()
    with ready.open("wb") as out:
        p = subprocess.Popen(["Xvfb", "-displayfd", str(out.fileno()), "-screen", "0", "1920x1080x24",
                              "-xkbdir", env["ZC_XKB_ROOT"], "-nolisten", "tcp", "-noreset", "-auth", str(auth)],
                             pass_fds=(out.fileno(),), stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                             preexec_fn=lambda: child_limit(parent))
    try:
        def number():
            value = ready.read_text()
            return value.strip() if value.endswith("\n") and value.strip().isdigit() else None
        n = wait("private Xvfb display", number, 10, (p,))
        env.update(DISPLAY=":" + n, XAUTHORITY=str(auth), LIBGL_ALWAYS_SOFTWARE="1",
                   QT_QPA_PLATFORM="xcb")
        env.pop("WAYLAND_DISPLAY", None)
        return p
    except BaseException:
        stop_child(p)
        raise


def profile(directory, recording, port, password, backend):
    studio = directory / "config/obs-studio"
    profile_dir = studio / "basic/profiles/SplitcastZero"
    scenes = studio / "basic/scenes"
    plugin = studio / "plugin_config/obs-websocket"
    for p in (profile_dir, scenes, plugin):
        p.mkdir(parents=True)
    (plugin / "config.json").write_text(json.dumps({
        "server_enabled": True, "server_port": port, "auth_required": True,
        "server_password": password, "first_load": False,
    }))
    (studio / "user.ini").write_text(
        "[Basic]\nProfile=SplitcastZero\nProfileDir=SplitcastZero\nSceneCollection=SplitcastZero\n"
        "SceneCollectionFile=SplitcastZero\n[General]\nFirstRun=true\n")
    # No desktop/aux audio devices or service credentials.
    (scenes / "SplitcastZero.json").write_text(json.dumps({
        "name": "SplitcastZero", "current_scene": "SplitcastZero",
        "current_program_scene": "SplitcastZero",
        "scene_order": [{"name": "SplitcastZero"}], "groups": [], "transitions": [],
        "sources": [{"name": "SplitcastZero", "id": "scene", "versioned_id": "scene",
                     "settings": {"items": []}, "mixers": 0}],
    }))
    encoder = "obs_nvenc_h264_tex" if backend == "gpu" else "obs_x264"
    (profile_dir / "basic.ini").write_text(
        f"[General]\nName=SplitcastZero\n[Video]\nBaseCX={W}\nBaseCY={H}\nOutputCX={W}\nOutputCY={H}\n"
        f"FPSType=0\nFPSCommon={FPS}\nColorFormat=NV12\nColorSpace=709\nColorRange=Partial\n"
        f"[Output]\nMode=Advanced\nReconnect=false\n[AdvOut]\nEncoder={encoder}\nRecType=Standard\n"
        f"RecFilePath={recording}\nRecFormat2=mkv\nRecEncoder={encoder}\n"
        "TrackIndex=1\nRecTracks=1\nRescale=false\nTrack1Bitrate=160\n"
        "[Audio]\nSampleRate=48000\nChannelSetup=Stereo\n")
    settings = {"rate_control": "CBR", "bitrate": 6000, "keyint_sec": 2}
    if backend == "software":
        settings["preset"] = "veryfast"
    (profile_dir / "recordEncoder.json").write_text(json.dumps(settings))
    return encoder


def owned_listener(pid, port):
    """Do not authenticate against an unrelated listener that won a port race."""
    try:
        inodes = {os.readlink(fd)[8:-1] for fd in Path(f"/proc/{pid}/fd").iterdir()
                  if fd.is_symlink() and os.readlink(fd).startswith("socket:[")}
        found = False
        for name in ("tcp", "tcp6"):
            for line in Path(f"/proc/{pid}/net/{name}").read_text().splitlines()[1:]:
                f = line.split()
                if f[3] != "0A" or f[9] not in inodes:
                    continue
                address, p = f[1].split(":")
                if int(p, 16) == port:
                    if name != "tcp" or address != "0100007F":
                        raise RuntimeError("OBS control listener is not IPv4 loopback")
                    found = True
        return found
    except FileNotFoundError:
        return False


class Obs:
    def __init__(self, port, password):
        self.ws = connect(f"ws://{LOOPBACK}:{port}", open_timeout=2, close_timeout=1,
                          max_size=1024 * 1024, proxy=None)
        self.sequence = 0
        try:
            hello = self.receive(0)
            auth = hello["authentication"]
            secret = base64.b64encode(hashlib.sha256((password + auth["salt"]).encode()).digest())
            response = base64.b64encode(hashlib.sha256(secret + auth["challenge"].encode()).digest()).decode()
            self.send(1, {"rpcVersion": 1, "authentication": response, "eventSubscriptions": 0})
            self.receive(2)
        except BaseException:
            self.ws.close()
            raise

    def send(self, op, data):
        self.ws.send(json.dumps({"op": op, "d": data}))

    def receive(self, op):
        message = json.loads(self.ws.recv(timeout=5))
        if message.get("op") != op:
            raise RuntimeError("unexpected OBS websocket message")
        return message["d"]

    def call(self, kind, **params):
        self.sequence += 1
        key = str(self.sequence)
        self.send(6, {"requestType": kind, "requestId": key, "requestData": params})
        data = self.receive(7)
        if data["requestId"] != key or data["requestType"] != kind or not data["requestStatus"]["result"]:
            raise RuntimeError(f"OBS rejected {kind}: {data.get('requestStatus')}")
        return data.get("responseData", {})

    def close(self):
        self.ws.close()


def listener(session):
    path = session / "receiver/receiver.stderr.log"
    if not path.is_file():
        return None
    with path.open("rb") as f:
        match = LISTENER.search(f.read(65536))
    return int(match.group(1)) if match and 0 < int(match.group(1)) <= 65535 else None


def attach(obs, port, backend):
    obs.call("CreateInput", sceneName="SplitcastZero", inputName="GameFeed",
             inputKind="ffmpeg_source", sceneItemEnabled=True, inputSettings={
                 "is_local_file": False, "input": f"tcp://{LOOPBACK}:{port}", "input_format": "nut",
                 "buffering_mb": 1, "hw_decode": backend == "gpu", "restart_on_activate": False,
                 "close_when_inactive": False, "clear_on_media_end": False,
             })
    item = obs.call("GetSceneItemId", sceneName="SplitcastZero", sourceName="GameFeed")["sceneItemId"]
    obs.call("SetSceneItemTransform", sceneName="SplitcastZero", sceneItemId=item, sceneItemTransform={
        "positionX": 0.0, "positionY": 0.0, "alignment": 5, "boundsType": "OBS_BOUNDS_SCALE_INNER",
        "boundsAlignment": 0, "boundsWidth": float(W), "boundsHeight": float(H),
    })
    obs.call("SetInputAudioMonitorType", inputName="GameFeed", monitorType="OBS_MONITORING_TYPE_NONE")
    obs.call("SetCurrentProgramScene", sceneName="SplitcastZero")


def seal(path, run_id, directory, backend, encoder, stats, active_seconds, scale=1):
    if path.parent.resolve() != directory.resolve() or path.is_symlink() or not path.is_file():
        raise RuntimeError("unexpected OBS recording path")
    size = path.stat().st_size
    if not 0 < size <= MAX_BYTES * scale:
        raise RuntimeError("OBS recording byte limit")
    info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-show_streams",
                                               "-show_format", "-of", "json", str(path)], timeout=20))
    v = next(s for s in info["streams"] if s["codec_type"] == "video")
    a = next(s for s in info["streams"] if s["codec_type"] == "audio")
    p = subprocess.run(["ffmpeg", "-v", "info", "-xerror", "-nostdin", "-nostats", "-progress", "pipe:1",
                        "-i", str(path), "-af", "volumedetect", "-f", "null", "-"], capture_output=True, timeout=180 * scale, check=True)
    volumes = re.findall(rb"max_volume: (-?[0-9.]+) dB", p.stderr)
    max_volume = float(volumes[-1]) if volumes else None
    frames = [int(x) for x in re.findall(rb"^frame=\s*(\d+)$", p.stdout, re.M)]
    if not frames or frames[-1] < 60 or (v["width"], v["height"], v["codec_name"]) != (W, H, "h264") or v["r_frame_rate"] != "60/1":
        raise RuntimeError("composition decode/layout mismatch")
    if (a["codec_name"], a["sample_rate"], a["channels"]) != ("aac", "48000", 2):
        raise RuntimeError("composition audio format mismatch")
    total = stats["renderTotalFrames"]
    skipped = stats["renderSkippedFrames"]
    output_total = stats["outputTotalFrames"]
    output_skipped = stats["outputSkippedFrames"]
    if not (total > 0 and output_total > 0 and 0 <= skipped <= total and 0 <= output_skipped <= output_total):
        raise RuntimeError("invalid OBS frame accounting")
    with path.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
        os.fsync(f.fileno())
    receipt = {"schema": 1, "scope": "obs-composition", "run_id": run_id,
               "relative_path": "production/" + path.name, "bytes": size, "sha256": digest,
               "backend": backend, "encoder": encoder, "decoded": True, "frames": frames[-1],
               "width": W, "height": H, "fps": FPS, "audio_channels": 2,
               "audio_max_volume_db": max_volume, "audio_signal_observed": max_volume is not None and max_volume > -80,
               "active_seconds": active_seconds, "render_total": total, "render_skipped": skipped,
               "output_total": output_total, "output_skipped": output_skipped,
               "render_lag_ratio": skipped / total, "output_lag_ratio": output_skipped / output_total}
    receipt["performance_gate"] = (receipt["render_lag_ratio"] <= .01 and
                                   receipt["output_lag_ratio"] <= .01 and active_seconds >= 180)
    pending = directory / "production-receipt.json.partial"
    with pending.open("x") as f:
        json.dump(receipt, f, separators=(",", ":"))
        f.flush()
        os.fsync(f.fileno())
    pending.rename(directory / "production-receipt.json")
    fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    return receipt


class Bridge(Host):
    def __init__(self, session):
        self.session = session

    def mount(self):
        self.port = wait("receiver local bridge", lambda: listener(self.session), 60)


class Directory(Host):
    def __init__(self, session):
        self.path = session / "production"
        self.private = None
        self.log = None

    def mount(self, _bridge):
        self.path.mkdir(mode=0o700)
        self.private = Path(tempfile.mkdtemp(prefix="obs-", dir=self.path))
        try:
            self.log = (self.path / "obs.log").open("xb")
        except BaseException:
            shutil.rmtree(self.private)
            self.private = None
            raise

    def retire(self, _bridge):
        if self.log is not None:
            self.log.close()
            self.log = None
        if self.private is not None:
            shutil.rmtree(self.private)
            self.private = None
        return True


class Display(Host):
    def __init__(self, backend):
        self.backend = backend
        self.child = None

    def mount(self, directory):
        self.env = os.environ.copy()
        self.env["XDG_CONFIG_HOME"] = str(directory.private / "config")
        self.env["QT_QPA_PLATFORM"] = "xcb"
        self.env["PULSE_SERVER"] = "unix:" + str(directory.private / "no-pulse")
        self.env.pop("WAYLAND_DISPLAY", None)
        self.child = display(directory.private, self.env, self.backend, directory.log)

    def observe(self, _directory):
        if self.child is not None and self.child.poll() is not None:
            raise RuntimeError("owned display exited")

    def retire(self, _directory):
        stop_child(self.child)
        return True


class Profile(Host):
    def __init__(self, backend):
        self.backend = backend

    def mount(self, directory, _display):
        with socket.socket() as s:
            s.bind((LOOPBACK, 0))
            self.port = s.getsockname()[1]
        self.password = secrets.token_hex(32)
        self.encoder = profile(directory.private, directory.path, self.port, self.password, self.backend)


class Process(Host):
    def __init__(self, scale):
        self.scale = scale
        self.child = None

    def mount(self, directory, display_owner, _profile):
        parent = os.getpid()
        self.child = subprocess.Popen(["obs", "--multi", "--disable-shutdown-check", "--profile", "SplitcastZero",
                                      "--collection", "SplitcastZero"], env=display_owner.env, stdin=subprocess.DEVNULL,
                                     stdout=directory.log, stderr=directory.log,
                                     preexec_fn=lambda: child_limit(parent, MAX_BYTES * self.scale))

    def observe(self, *_):
        if self.child.poll() is not None:
            raise RuntimeError("owned OBS exited")

    def retire(self, *_):
        stop_child(self.child)
        return True


class Connection(Host):
    def __init__(self):
        self.failure = None
        self.obs = None

    def mount(self, process, profile_owner):
        wait("owned OBS loopback listener", lambda: owned_listener(process.child.pid, profile_owner.port), 30, (process.child,))
        self.obs = Obs(profile_owner.port, profile_owner.password)

    def ready(self, process, _profile):
        obs = self.obs
        wait("owned OBS scene", lambda: "SplitcastZero" in
             [s["sceneName"] for s in obs.call("GetSceneList")["scenes"]], 15, (process.child,))
        obs.call("GetVersion")
        if any(obs.call("GetSpecialInputs").values()) or obs.call("GetInputList")["inputs"]:
            raise RuntimeError("unexpected ambient desktop or microphone source")
        if obs.call("GetStreamStatus")["outputActive"]:
            raise RuntimeError("unexpected streaming output")
        video = obs.call("GetVideoSettings")
        if (video["outputWidth"], video["outputHeight"], video["fpsNumerator"], video["fpsDenominator"]) != (W,H,FPS,1):
            raise RuntimeError("OBS video settings mismatch")
        return True

    def retire(self, *_):
        try:
            if self.obs is not None:
                self.obs.close()
        except Exception as error:
            # The owned OBS process is the containment boundary. A failed
            # control connection cannot keep it alive; no success receipt.
            self.failure = error
        return True


class Scene(Host):
    def __init__(self, backend):
        self.backend = backend

    def mount(self, bridge, connection, _process):
        attach(connection.obs, bridge.port, self.backend)

    def ready(self, _bridge, connection, process):
        obs = connection.obs
        def geometry():
            item = obs.call("GetSceneItemId", sceneName="SplitcastZero", sourceName="GameFeed")["sceneItemId"]
            t = obs.call("GetSceneItemTransform", sceneName="SplitcastZero", sceneItemId=item)["sceneItemTransform"]
            return t if t.get("sourceWidth", 0) > 0 and t.get("sourceHeight", 0) else None
        wait("live game source geometry", geometry, 30, (process.child,))
        return True


class Recording(Host):
    def __init__(self, run_id, backend, scale):
        self.run_id, self.backend, self.scale = run_id, backend, scale
        self.graceful = False
        self.receipt = None
        self.failure = None
        self.started = None

    def ready(self, _scene, connection, _directory, _profile):
        # Mount publishes an owner before an RPC that may have committed
        # despite a lost acknowledgment. Retirement can always attempt stop.
        obs = connection.obs
        obs.call("StartRecord")
        if not obs.call("GetRecordStatus")["outputActive"]:
            raise RuntimeError("OBS recording not active")
        self.before = obs.call("GetStats")
        self.started = time.monotonic()
        return True

    def observe(self, _scene, connection, _directory, _profile):
        if not connection.obs.call("GetRecordStatus")["outputActive"]:
            raise RuntimeError("OBS recording stopped before sender seal")

    def retire(self, _scene, connection, directory, profile_owner):
        obs = connection.obs
        try:
            if self.graceful and self.started is not None:
                drain_deadline = time.monotonic() + 2
                while time.monotonic() < drain_deadline:
                    state = obs.call("GetMediaInputStatus", inputName="GameFeed")["mediaState"]
                    if state in ("OBS_MEDIA_STATE_ENDED", "OBS_MEDIA_STATE_STOPPED"):
                        break
                    time.sleep(.05)
                after = obs.call("GetStats")
                elapsed = time.monotonic() - self.started
                path = Path(obs.call("StopRecord")["outputPath"])
                if obs.call("GetRecordStatus")["outputActive"]:
                    raise RuntimeError("OBS recording remains active")
                counts = {name: after[name] - self.before[name] for name in
                          ("renderTotalFrames", "renderSkippedFrames", "outputTotalFrames", "outputSkippedFrames")}
                self.receipt = seal(path, self.run_id, directory.path, self.backend,
                                    profile_owner.encoder, counts, elapsed, self.scale)
        except Exception as error:
            self.failure = error
        finally:
            try:
                if obs.call("GetRecordStatus")["outputActive"]:
                    obs.call("StopRecord")
            except Exception as error:
                self.failure = self.failure or error
        # The recording command has no independent native lifetime after
        # this wrapper retires. Process retirement is the containment proof.
        # A missing flush receipt is never treated as success.
        return True


def desired(session, run_id, seconds, backend):
    """Pure host declarations; the Rust graph derives mount/retire order."""
    scale = (seconds + 599) // 600
    bridge = Bridge(session)
    directory = Directory(session)
    display_owner = Display(backend)
    profile_owner = Profile(backend)
    process = Process(scale)
    connection = Connection()
    scene = Scene(backend)
    recording = Recording(run_id, backend, scale)
    return (
        (bridge, ()),
        (directory, (bridge,)),
        (display_owner, (directory,)),
        (profile_owner, (directory, display_owner)),
        (process, (directory, display_owner, profile_owner)),
        (connection, (process, profile_owner)),
        (scene, (bridge, connection, process)),
        (recording, (scene, connection, directory, profile_owner)),
    ), recording, connection


def run(run_id, seconds, backend):
    if not ID.fullmatch(run_id) or not 3 <= seconds <= 3600 or backend not in ("software", "gpu"):
        raise ValueError("invalid production session")
    session = Path.home() / ".local/share/splitcast-zero/runs" / run_id
    nodes, recording, connection = desired(session, run_id, seconds, backend)
    graph = Graph(nodes)
    try:
        if not graph.start():
            raise RuntimeError("unexpected pending production startup")
        print(f"ZC_PRODUCTION_READY {run_id}", flush=True)
        while True:
            command = control()
            if command is not None:
                if command != b"STOP\n":
                    raise RuntimeError("production control lost")
                break
            if not graph.observe():
                raise RuntimeError("unexpected pending production observation")
            if time.monotonic() - recording.started >= seconds + 90:
                raise TimeoutError("production lifetime")
            time.sleep(.25)
        recording.graceful = True
    finally:
        try:
            if not graph.shutdown() or graph.mounted:
                raise RuntimeError("production retirement unconfirmed")
        finally:
            graph.close()
    if recording.failure is not None:
        raise RuntimeError("OBS recording retirement failed") from recording.failure
    if connection.failure is not None:
        raise RuntimeError("OBS control retirement failed") from connection.failure
    receipt = recording.receipt
    if receipt is None:
        raise RuntimeError("OBS recording receipt absent")
    print(f"ZC_PRODUCTION_FLUSHED {run_id} {receipt['bytes']} {receipt['sha256']}", flush=True)


def interrupted(signum, _frame):
    raise InterruptedError(f"production interrupted: {signum}")


if __name__ == "__main__":
    os.umask(0o077)
    for sig in (signal.SIGINT, signal.SIGHUP, signal.SIGTERM):
        signal.signal(sig, interrupted)
    if sys.argv[1:] == ["--contract"]:
        print("splitcast-zero-obs-production-v3")
    else:
        run(sys.argv[1], int(sys.argv[2]), sys.argv[3])
