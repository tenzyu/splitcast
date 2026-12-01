"""Archive only this run's bounded evidence; validate before declaring completion.

Invoked after acquisition and child cleanup, never on the media hot path.
The recording is decoded on the receiver, not on the gameplay host.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile

MIB = 1024 * 1024
LIMITS = {
    "receiver/receiver.log": 48 * MIB,
    "receiver/receiver.stderr.log": 8 * MIB,
    "receiver/receiver-playout.jsonl": 32 * MIB,
    "recorder/recorder.stderr.log": 8 * MIB,
    "recorder/recorder-receipt.json": 4096,
    "recording-verification.json": 1024 * 1024,
}
MAX_ARCHIVE = 100 * MIB
MAX_RECORDING = 3 * 1024 * MIB


def digest(stream):
    hash_ = hashlib.sha256()
    while chunk := stream.read(MIB):
        hash_.update(chunk)
    return hash_.hexdigest()


def read_rows(stream):
    while line := stream.readline(1024 * 1024 + 1):
        if len(line) > 1024 * 1024 or not line.endswith(b"\n"):
            raise ValueError("torn or oversized evidence row")
        row = json.loads(line)
        if not isinstance(row, dict):
            raise ValueError("non-object evidence row")
        yield row


def inspect_recording(path, run_id):
    # The full decode is independent of receiver exit and recorder exit.
    probe = subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-show_streams",
        "-show_format", "-of", "json", str(path),
    ], timeout=180)
    info = json.loads(probe)
    subprocess.run(["ffmpeg", "-v", "error", "-xerror", "-nostdin",
                    "-i", str(path), "-f", "null", "-"],
                   check=True, timeout=180, stdout=subprocess.DEVNULL)
    video = next(s for s in info["streams"] if s["codec_type"] == "video")
    audio = next(s for s in info["streams"] if s["codec_type"] == "audio")
    with path.open("rb") as f:
        return {"decoded": True, "run_id": run_id, "relative_path": "recorder/recording.mkv",
                "bytes": os.fstat(f.fileno()).st_size, "sha256": digest(f),
                "video_codec": video["codec_name"], "video_frames": int(video["nb_read_frames"]),
                "video_format": {name: video.get(name) for name in (
                    "width", "height", "profile", "pix_fmt", "has_b_frames",
                    "color_range", "color_space", "color_transfer",
                    "color_primaries", "chroma_location")},
                "audio_codec": audio["codec_name"], "audio_frames": int(audio["nb_read_frames"]),
                "duration_seconds": float(info["format"]["duration"])}


def archive(run_id, root, decode):
    session = root / run_id
    if session.is_symlink() or not session.is_dir():
        raise ValueError("missing run")
    with tarfile.open(fileobj=sys.stdout.buffer, mode="w|", format=tarfile.USTAR_FORMAT) as tar:
        for name, cap in LIMITS.items():
            if name == "recording-verification.json":
                continue
            path = session / name
            if not path.is_file() or path.is_symlink() or path.parent.is_symlink():
                continue
            with path.open("rb") as f:
                stat = os.fstat(f.fileno())
                if stat.st_size > cap:
                    continue  # missing member will be reported incomplete
                entry = tarfile.TarInfo(name)
                entry.size = stat.st_size
                entry.mode = 0o600
                tar.addfile(entry, f)
        check = {"decoded": False}
        if decode:
            try:
                recording = session / "recorder/recording.mkv"
                if not recording.is_file() or recording.is_symlink() or recording.parent.is_symlink() or not 0 < recording.stat().st_size <= MAX_RECORDING:
                    raise ValueError("missing or oversized recording")
                check = inspect_recording(recording, run_id)
            except Exception as exc:
                check["error"] = str(exc)[:1024]
        data = json.dumps(check).encode()
        entry = tarfile.TarInfo("recording-verification.json")
        entry.size = len(data)
        entry.mode = 0o600
        tar.addfile(entry, io.BytesIO(data))


def verify(path, run_id):
    report = {"run_id": run_id, "receiver_playout": False,
              "recording_verified": False, "files": {}, "errors": []}
    last = None
    invalid = set()
    rows = {"video_frames": 0, "video_gaps": 0, "audit_dropped": 0}
    receipt = recording_check = None
    if path.stat().st_size > MAX_ARCHIVE:
        raise ValueError("archive exceeds limit")
    with tarfile.open(path, "r:") as tar:
        for item in tar:
            name = item.name
            if name not in LIMITS or not item.isfile() or name in report["files"] or item.size > LIMITS[name]:
                raise ValueError(f"invalid archive member {name!r}")
            with tar.extractfile(item) as stream:
                report["files"][name] = {"bytes": item.size, "sha256": digest(stream)}
            try:
                with tar.extractfile(item) as stream:
                    if name == "receiver/receiver.log":
                        for row in read_rows(stream):
                            if "session" in row:
                                last = row
                    elif name == "receiver/receiver-playout.jsonl":
                        for row in read_rows(stream):
                            if row.get("kind") == "audit_dropped":
                                rows["audit_dropped"] += int(row["count"])
                            if row.get("stream", "").lower() == "video":
                                if row.get("kind") == "frame":
                                    rows["video_frames"] += 1
                                elif row.get("kind") == "gap":
                                    rows["video_gaps"] += 1
                    elif name == "recorder/recorder-receipt.json":
                        receipt = json.load(stream)
                    elif name == "recording-verification.json":
                        recording_check = json.load(stream)
            except Exception as exc:
                invalid.add(name)
                report["errors"].append(f"{name}: {exc}")
    missing = set(LIMITS) - set(report["files"])
    report["errors"].extend(f"missing {name}" for name in sorted(missing))
    invalid |= missing
    report["playout_counts"] = rows
    session = (last or {}).get("session", {})
    report["receiver_terminal"] = session
    report["receiver_playout"] = (
        not invalid.intersection({"receiver/receiver.log", "receiver/receiver-playout.jsonl"}) and session.get("stream") == "Ended"
        and session.get("issues") == {"start_rejection": None, "end_rejection": None}
        and rows["video_frames"] > 0 and rows["audit_dropped"] == 0
    )
    report["recording"] = recording_check
    report["recording_verified"] = bool(
        not invalid.intersection({"recorder/recorder-receipt.json", "recording-verification.json"})
        and isinstance(receipt, dict) and isinstance(recording_check, dict)
        and receipt.get("schema") == 1 and receipt.get("scope") == "recorder-file"
        and receipt.get("run_id") == run_id and receipt.get("exit_code") == 0
        and recording_check.get("run_id") == run_id
        and recording_check.get("relative_path") == "recorder/recording.mkv"
        and receipt.get("bytes") == recording_check.get("bytes")
        and isinstance(receipt.get("bytes"), int) and 0 < receipt["bytes"] <= MAX_RECORDING
        and isinstance(receipt.get("sha256"), str) and re.fullmatch(r"[0-9a-f]{64}", receipt["sha256"])
        and receipt["sha256"] == recording_check.get("sha256")
        and recording_check.get("decoded") is True
        and recording_check.get("video_codec") == "h264"
        and recording_check.get("video_frames", 0) > 0
        and recording_check.get("audio_frames", 0) > 0
    )
    return report


if __name__ == "__main__":
    mode, run_id, arg = sys.argv[1:4]
    if not re.fullmatch(r"[0-9a-f]{32}", run_id):
        raise SystemExit("invalid run identity")
    if mode == "archive":
        archive(run_id, Path.home() / ".local/share/splitcast-zero/runs", arg == "decode")
    elif mode == "verify":
        print(json.dumps(verify(Path(arg), run_id), separators=(",", ":")))
    else:
        raise SystemExit("invalid bundle operation")
