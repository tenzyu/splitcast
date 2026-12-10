"""Exercise the actual recorder supervisor, without physical capture."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[3] / "domains/transport/src/components/record-receiver.py"
spec = importlib.util.spec_from_file_location("record_receiver", SCRIPT)
recorder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(recorder)


class RecorderTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.root = self.home / ".local/share/splitcast-zero/runs"
        self.run_id = "a" * 32
        self.session = self.root / self.run_id
        (self.session / "receiver").mkdir(parents=True)
        self.announce(4570)

    def announce(self, port):
        (self.session / "receiver/receiver.stderr.log").write_text(
            f"Local media stream listening on tcp://127.0.0.1:{port}\n"
        )

    def fake(self, code):
        path = self.home / "ffmpeg"
        path.write_text(
            "#!" + sys.executable + "\nimport sys,time,pathlib,resource\n"
            "time.sleep(.2)\n" + code + "\n"
        )
        path.chmod(0o700)
        return str(path)

    def run_fake(self, code):
        with patch.object(recorder, "check_control"), patch.object(
            recorder, "tcp_connected", return_value=True
        ):
            return recorder.run(self.run_id, 3, self.root, self.fake(code), 128*1024*1024)

    def test_real_child_receipt(self):
        receipt = self.run_fake(
            'assert resource.getrlimit(resource.RLIMIT_FSIZE)==(134217728,134217728); '
            'pathlib.Path(sys.argv[-1]).write_bytes(b"fake recording")'
        )
        self.assertEqual(receipt["sha256"], hashlib.sha256(b"fake recording").hexdigest())
        self.assertEqual(json.loads((self.session / "recorder/recorder-receipt.json").read_text()), receipt)

    def test_nonzero_no_receipt(self):
        with self.assertRaisesRegex(RuntimeError, "recorder failed"):
            self.run_fake('pathlib.Path(sys.argv[-1]).write_bytes(b"partial"); sys.exit(23)')
        self.assertFalse((self.session / "recorder/recorder-receipt.json").exists())
        self.assertEqual((self.session / "recorder/recording.mkv").read_bytes(), b"partial")

    def test_missing_output_no_receipt(self):
        with self.assertRaises(FileNotFoundError):
            self.run_fake("pass")
        self.assertFalse((self.session / "recorder/recorder-receipt.json").exists())

    def test_control_lost_no_receipt(self):
        path = self.fake('pathlib.Path(sys.argv[-1]).write_bytes(b"partial"); time.sleep(60)')
        with patch.object(recorder, "check_control", side_effect=[None, None, RuntimeError("control lost")]), patch.object(
            recorder, "tcp_connected", return_value=True
        ):
            with self.assertRaisesRegex(RuntimeError, "control lost"):
                recorder.run(self.run_id, 3, self.root, path, 128*1024*1024)
        self.assertFalse((self.session / "recorder/recorder-receipt.json").exists())

    def test_socket_authority(self):
        proc = self.home / "proc"
        base = proc / "99"
        (base / "fd").mkdir(parents=True)
        (base / "net").mkdir()
        (base / "fd/5").symlink_to("socket:[12345]")
        table = base / "net/tcp"
        table.write_text("header\n 0: 0100007F:8888 0100007F:11DA 01 0 0 0 0 0 54321\n")
        self.assertFalse(recorder.tcp_connected(99, 4570, proc))
        table.write_text("header\n 0: 0100007F:8888 0100007F:11DA 01 0 0 0 0 0 12345\n")
        self.assertTrue(recorder.tcp_connected(99, 4570, proc))
        self.assertFalse(recorder.tcp_connected(99, 4571, proc))

    def test_duplicate_directory_reject(self):
        (self.session / "recorder").mkdir()
        with self.assertRaises(FileExistsError):
            recorder.run(self.run_id, 3, self.root, self.fake("pass"), 128*1024*1024)

    def test_real_ffmpeg_nut_stream_copy(self):
        required = os.environ.get("ZC_REQUIRE_RECORDER_TCP") == "1"
        ffmpeg = shutil.which("ffmpeg")
        ffprobe = shutil.which("ffprobe")
        if not ffmpeg or not ffprobe:
            if required:
                self.fail("ffmpeg and ffprobe required")
            self.skipTest("ffmpeg/ffprobe unavailable")
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
            try:
                listener.bind(("127.0.0.1", 0))
                listener.listen(1)
            except OSError as error:
                if required:
                    raise
                self.skipTest(f"loopback unavailable: {error}")
            listener.settimeout(10)
            self.announce(listener.getsockname()[1])
            nut = subprocess.check_output([
                ffmpeg, "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "testsrc2=size=64x64:rate=10",
                "-f", "lavfi", "-i", "aevalsrc=0.2*sin(2*PI*440*t)|0.2*sin(2*PI*660*t):s=48000",
                "-t", "1", "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency",
                "-c:a", "pcm_s16le", "-f", "nut", "pipe:1"
            ], timeout=15)
            with subprocess.Popen(
                [sys.executable, "-u", str(SCRIPT), self.run_id, "3", str(128*1024*1024)],
                env={**os.environ, "HOME": str(self.home)},
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            ) as child:
                try:
                    conn, _ = listener.accept()
                    with conn:
                        conn.settimeout(10)
                        readable, _, _ = select.select([child.stdout], [], [], 10)
                        self.assertTrue(readable, "no recorder readiness")
                        self.assertEqual(child.stdout.readline().decode().strip(),
                                         f"ZC_RECORDER_READY {self.run_id}")
                        conn.sendall(nut)
                        conn.shutdown(socket.SHUT_WR)
                    # Keep stdin open until recorder exits; EOF means abort.
                    child.wait(timeout=15)
                    rest = child.stdout.read().decode()
                    error = child.stderr.read().decode()
                    self.assertEqual(child.returncode, 0, error)
                    self.assertIn(f"ZC_RECORDER_FLUSHED {self.run_id}", rest)
                finally:
                    if child.poll() is None:
                        child.stdin.close()
                        try:
                            child.wait(timeout=5)
                        except subprocess.TimeoutExpired:
                            child.kill()
                            child.wait(timeout=5)
            output = self.session / "recorder/recording.mkv"
            receipt = json.loads((self.session / "recorder/recorder-receipt.json").read_text())
            self.assertEqual(receipt["sha256"], hashlib.sha256(output.read_bytes()).hexdigest())
            streams = json.loads(subprocess.check_output([
                ffprobe, "-v", "error", "-show_streams", "-of", "json", str(output)
            ], timeout=10))["streams"]
            self.assertEqual({s["codec_type"] for s in streams}, {"video", "audio"})
            subprocess.run([ffmpeg, "-v", "error", "-xerror", "-i", str(output),
                            "-f", "null", "-"], check=True, timeout=10)
            # Real ffmpeg output, actual independent decode and hash on the
            # receiver, archive transfer format and local verifier. Receiver
            # terminal/playout rows here are fixtures, not native ICE evidence.
            (self.session / "receiver/receiver.log").write_text(json.dumps({"session": {
                "stream": "Ended", "issues": {"start_rejection": None, "end_rejection": None}
            }})+"\n")
            (self.session / "receiver/receiver-playout.jsonl").write_text('{"stream":"Video","kind":"frame"}\n')
            bundle = Path(__file__).resolve().parents[1] / "src" / "bundle.py"
            archive = self.home / "remote.tar"
            with archive.open("wb") as f:
                subprocess.run([sys.executable, str(bundle), "archive", self.run_id, "decode", "raw"],
                               env={**os.environ, "HOME": str(self.home)}, stdout=f, check=True, timeout=30)
            report = json.loads(subprocess.check_output(
                [sys.executable, str(bundle), "verify", self.run_id, str(archive), "raw"], timeout=10))
            self.assertTrue(report["receiver_playout"], report)
            self.assertTrue(report["recording_verified"], report)
            self.assertEqual(report["recording"]["video_frames"], 10)
            self.assertTrue(report["audio_signal_observed"], report)
            self.assertEqual(report["recording"]["audio_channels"], 2)
            self.assertNotIn("recorder/recording.mkv", report["files"])



if __name__ == "__main__":
    unittest.main()
