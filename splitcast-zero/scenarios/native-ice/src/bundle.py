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
PRODUCTION_LIMITS = {
    "production/production-receipt.json": 4096,
    "production-verification.json": 4096,
}
MAX_ARCHIVE = 100 * MIB

def scale_for(seconds):
    if not 3 <= seconds <= 3600:
        raise ValueError("invalid evidence duration")
    return (seconds + 599) // 600

def caps(seconds, production):
    scale = scale_for(seconds)
    limits = {name: cap * scale if name.endswith((".log", ".jsonl")) else cap
              for name, cap in LIMITS.items()}
    return limits | (PRODUCTION_LIMITS if production else {})

def recording_cap(seconds):
    return 3_500_000 * (seconds + 30)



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


def inspect_recording(path, run_id, scale=1):
    # The full decode is independent of receiver exit and recorder exit.
    probe = subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-show_streams",
        "-show_format", "-of", "json", str(path),
    ], timeout=180 * scale)
    info = json.loads(probe)
    decoded = subprocess.run(["ffmpeg", "-v", "info", "-xerror", "-nostdin",
                    "-nostats", "-i", str(path), "-af", "volumedetect", "-f", "null", "-"],
                   check=True, timeout=180 * scale, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    volumes = re.findall(rb"max_volume: (-?[0-9.]+) dB", decoded.stderr)
    max_volume_db = float(volumes[-1]) if volumes else None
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
                "audio_channels": audio["channels"], "audio_sample_rate": int(audio["sample_rate"]),
                "audio_max_volume_db": max_volume_db,
                "audio_signal_observed": max_volume_db is not None and max_volume_db > -80,
                "duration_seconds": float(info["format"]["duration"])}


def production_file(session, receipt, run_id, scale=1):
    if not isinstance(receipt, dict) or receipt.get("run_id") != run_id:
        raise ValueError("production receipt identity")
    rel = receipt.get("relative_path", "")
    if not isinstance(rel, str) or len(Path(rel).parts) != 2 or Path(rel).parts[0] != "production" or not rel.endswith(".mkv") or any(ord(c) < 32 for c in rel):
        raise ValueError("production recording path")
    path = session / rel
    if path.is_symlink() or path.parent.is_symlink() or not path.is_file():
        raise ValueError("missing or unowned production file")
    with path.open("rb") as f:
        size = os.fstat(f.fileno()).st_size
        if not 0 < size <= 1536 * MIB * scale:
            raise ValueError("production file exceeds bound")
        return {"run_id": run_id, "relative_path": rel, "bytes": size, "sha256": digest(f)}


def archive(run_id, root, decode, production=False, seconds=600):
    scale = scale_for(seconds)
    session = root / run_id
    if session.is_symlink() or not session.is_dir():
        raise ValueError("missing run")
    with tarfile.open(fileobj=sys.stdout.buffer, mode="w|", format=tarfile.USTAR_FORMAT) as tar:
        limits = caps(seconds, production)
        for name, cap in limits.items():
            if name in ("recording-verification.json", "production-verification.json"):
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
                if not recording.is_file() or recording.is_symlink() or recording.parent.is_symlink() or not 0 < recording.stat().st_size <= recording_cap(seconds):
                    raise ValueError("missing or oversized recording")
                check = inspect_recording(recording, run_id, scale)
            except Exception as exc:
                check["error"] = str(exc)[:1024]
        data = json.dumps(check).encode()
        entry = tarfile.TarInfo("recording-verification.json")
        entry.size = len(data)
        entry.mode = 0o600
        tar.addfile(entry, io.BytesIO(data))
        if production:
            check = {}
            try:
                receipt_path = session / "production/production-receipt.json"
                if receipt_path.is_symlink() or receipt_path.parent.is_symlink() or receipt_path.stat().st_size > 4096:
                    raise ValueError("invalid production receipt file")
                if decode:
                    check = production_file(session, json.loads(receipt_path.read_text()), run_id, scale)
            except Exception as exc:
                check["error"] = str(exc)[:1024]
            data = json.dumps(check).encode()
            entry = tarfile.TarInfo("production-verification.json")
            entry.size = len(data)
            entry.mode = 0o600
            tar.addfile(entry, io.BytesIO(data))


def verify(path, run_id, production=False, seconds=600):
    scale = scale_for(seconds)
    report = {"run_id": run_id, "receiver_playout": False,
              "recording_verified": False, "files": {}, "errors": []}
    last = None
    invalid = set()
    rows = {"video_frames": 0, "video_gaps": 0, "audit_dropped": 0}
    receipt = recording_check = production_receipt = production_check = None
    limits = caps(seconds, production)
    if path.stat().st_size > MAX_ARCHIVE * scale:
        raise ValueError("archive exceeds limit")
    with tarfile.open(path, "r:") as tar:
        for item in tar:
            name = item.name
            if name not in limits or not item.isfile() or name in report["files"] or item.size > limits[name]:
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
                    elif name == "production/production-receipt.json":
                        production_receipt = json.load(stream)
                    elif name == "production-verification.json":
                        production_check = json.load(stream)
            except Exception as exc:
                invalid.add(name)
                report["errors"].append(f"{name}: {exc}")
    missing = set(limits) - set(report["files"])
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
        and isinstance(receipt.get("bytes"), int) and 0 < receipt["bytes"] <= recording_cap(seconds)
        and isinstance(receipt.get("sha256"), str) and re.fullmatch(r"[0-9a-f]{64}", receipt["sha256"])
        and receipt["sha256"] == recording_check.get("sha256")
        and recording_check.get("decoded") is True
        and recording_check.get("video_codec") == "h264"
        and recording_check.get("video_frames", 0) > 0
        and recording_check.get("audio_frames", 0) > 0
        and recording_check.get("audio_channels") == 2
        and recording_check.get("audio_sample_rate") == 48000
    )
    report["audio_signal_observed"] = bool(report["recording_verified"] and recording_check.get("audio_signal_observed"))
    if production:
        report["production"] = production_receipt
        report["production_verified"] = bool(
            not invalid.intersection(PRODUCTION_LIMITS)
            and isinstance(production_receipt, dict) and isinstance(production_check, dict)
            and production_receipt.get("schema") == 1
            and production_receipt.get("scope") == "obs-composition"
            and production_receipt.get("decoded") is True
            and production_receipt.get("run_id") == run_id == production_check.get("run_id")
            and production_receipt.get("width") == 1920 and production_receipt.get("height") == 1080
            and production_receipt.get("fps") == 60 and production_receipt.get("audio_channels") == 2
            and production_receipt.get("frames", 0) >= 60
            and production_receipt.get("relative_path") == production_check.get("relative_path")
            and production_receipt.get("bytes") == production_check.get("bytes")
            and isinstance(production_receipt.get("bytes"), int) and 0 < production_receipt["bytes"] <= 1536 * MIB * scale
            and isinstance(production_receipt.get("sha256"), str)
            and re.fullmatch(r"[0-9a-f]{64}", production_receipt["sha256"])
            and production_receipt["sha256"] == production_check.get("sha256")
        )
    return report


if __name__ == "__main__":
    mode, run_id, arg, scope = sys.argv[1:5]
    seconds = int(sys.argv[5]) if len(sys.argv) == 6 else 600
    scale_for(seconds)
    if scope not in ("raw", "production"):
        raise SystemExit("invalid evidence scope")
    production = scope == "production"
    if not re.fullmatch(r"[0-9a-f]{32}", run_id):
        raise SystemExit("invalid run identity")
    if mode == "archive":
        archive(run_id, Path.home() / ".local/share/splitcast-zero/runs", arg == "decode", production, seconds)
    elif mode == "verify":
        print(json.dumps(verify(Path(arg), run_id, production, seconds), separators=(",", ":")))
    else:
        raise SystemExit("invalid bundle operation")
