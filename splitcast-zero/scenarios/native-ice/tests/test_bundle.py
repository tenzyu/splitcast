"""Independent terminal proofs and real archive parser behavior."""
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "src/bundle.py"
spec = importlib.util.spec_from_file_location("bundle", SCRIPT)
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


class BundleTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "remote.tar"
        self.id = "a" * 32
        digest = hashlib.sha256(b"recording").hexdigest()
        self.files = {
            "receiver/receiver.log": json.dumps({"session": {"stream": "Ended", "issues": {
                "start_rejection": None, "end_rejection": None}}}).encode()+b"\n",
            "receiver/receiver-playout.jsonl": b'{"stream":"Video","kind":"frame"}\n',
            "receiver/receiver.stderr.log": b"",
            "recorder/recorder.stderr.log": b"",
            "recorder/recorder-receipt.json": json.dumps({"schema": 1, "scope": "recorder-file",
                "run_id": self.id, "bytes": 9, "sha256": digest, "exit_code": 0}).encode(),
            "recording-verification.json": json.dumps({"decoded": True, "run_id": self.id,
                "relative_path": "recorder/recording.mkv", "bytes": 9, "sha256": digest,
                "video_codec": "h264", "video_frames": 1, "audio_frames": 1,
                "audio_channels": 2, "audio_sample_rate": 48000, "audio_signal_observed": True,
                "duration_seconds": 1}).encode(),
        }

    def verify(self, duplicate=False, production=False):
        with tarfile.open(self.path, "w") as tar:
            for name, value in self.files.items():
                item = tarfile.TarInfo(name)
                item.size = len(value)
                tar.addfile(item, io.BytesIO(value))
                if duplicate and name == "receiver/receiver.log":
                    tar.addfile(item, io.BytesIO(value))
        return bundle.verify(self.path, self.id, production)

    def test_independent_complete_proofs(self):
        report = self.verify()
        self.assertTrue(report["receiver_playout"])
        self.assertTrue(report["recording_verified"])
        self.assertFalse(report["errors"])

    def test_torn_playout_does_not_erase_recording_proof(self):
        self.files["receiver/receiver-playout.jsonl"] += b'{"kind":'
        report = self.verify()
        self.assertFalse(report["receiver_playout"])
        self.assertTrue(report["recording_verified"])

    def test_wrong_recording_hash_does_not_erase_playout(self):
        check = json.loads(self.files["recording-verification.json"])
        check["sha256"] = "b" * 64
        self.files["recording-verification.json"] = json.dumps(check).encode()
        report = self.verify()
        self.assertTrue(report["receiver_playout"])
        self.assertFalse(report["recording_verified"])

    def test_missing_terminal_is_not_playout(self):
        self.files["receiver/receiver.log"] = b'{"session":{"stream":"Draining"}}\n'
        self.assertFalse(self.verify()["receiver_playout"])

    def test_stale_run_id_is_not_recording(self):
        receipt = json.loads(self.files["recorder/recorder-receipt.json"])
        receipt["run_id"] = "b"*32
        self.files["recorder/recorder-receipt.json"] = json.dumps(receipt).encode()
        self.assertFalse(self.verify()["recording_verified"])

    def test_production_receipt_independent_from_raw(self):
        report = self.verify(production=True)
        self.assertTrue(report["recording_verified"])
        self.assertFalse(report["production_verified"])
        receipt = {"schema": 1, "scope": "obs-composition", "run_id": self.id, "decoded": True,
                   "width": 1920, "height": 1080, "fps": 60, "audio_channels": 2, "frames": 180,
                   "relative_path": "production/out.mkv", "bytes": 9, "sha256": "a" * 64}
        self.files["production/production-receipt.json"] = json.dumps(receipt).encode()
        self.files["production-verification.json"] = json.dumps({k: receipt[k] for k in
            ("run_id", "relative_path", "bytes", "sha256")}).encode()
        self.assertTrue(self.verify(production=True)["production_verified"])
        receipt["sha256"] = "b" * 64
        self.files["production/production-receipt.json"] = json.dumps(receipt).encode()
        report = self.verify(production=True)
        self.assertFalse(report["production_verified"])
        self.assertTrue(report["recording_verified"])

    def test_production_path_cannot_escape_run(self):
        for path in ("../out.mkv", "production/../out.mkv", "/production/out.mkv", "production/dir/out.mkv"):
            with self.assertRaises(ValueError):
                bundle.production_file(self.path.parent, {"run_id": self.id, "relative_path": path}, self.id)

    def test_duplicate_members_rejected(self):
        with self.assertRaises(ValueError):
            self.verify(duplicate=True)


if __name__ == "__main__":
    unittest.main()


class ProductBoundsTests(unittest.TestCase):
    def test_duration_and_evidence_caps(self):
        self.assertEqual(bundle.scale_for(600), 1)
        self.assertEqual(bundle.scale_for(601), 2)
        self.assertEqual(bundle.scale_for(3600), 6)
        self.assertEqual(bundle.recording_cap(3600), 12_705_000_000)
        self.assertEqual(bundle.caps(3600, True)["receiver/receiver-playout.jsonl"], 192 * bundle.MIB)
        self.assertEqual(bundle.caps(3600, True)["production/production-receipt.json"], 4096)
        for seconds in (0, 2, 3601):
            with self.assertRaises(ValueError):
                bundle.scale_for(seconds)
