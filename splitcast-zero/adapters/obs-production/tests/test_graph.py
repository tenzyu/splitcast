import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from reactive_ffi import Host, Graph
import production as p


class GraphTests(unittest.TestCase):
    def test_cycle_rejected_before_effect(self):
        trace = []
        class H(Host):
            def mount(self, *_):
                trace.append("mount")
        a, b = H(), H()
        graph = Graph(((a, (b,)), (b, (a,))))
        try:
            with self.assertRaises(RuntimeError):
                graph.start()
            self.assertEqual(trace, [])
            self.assertEqual(graph.mounted, 0)
        finally:
            graph.close()

    def test_retire_failure_blocks_dependencies_not_independent_nodes(self):
        trace = []
        class H(Host):
            def __init__(self, name):
                self.name = name
            def mount(self, *_):
                trace.append(("mount", self.name))
            def retire(self, *_):
                trace.append(("retire", self.name))
                if self.name == "b":
                    raise RuntimeError("uncertain")
                return True
        a, b, c = H("a"), H("b"), H("c")
        graph = Graph(((b, (a,)), (a, ()), (c, ())))
        try:
            self.assertTrue(graph.start())
            with self.assertRaises(RuntimeError):
                graph.shutdown()
            self.assertIn(("retire", "c"), trace)
            self.assertNotIn(("retire", "a"), trace)
            self.assertEqual(graph.mounted, 2)
        finally:
            graph.close()


class ProductionTests(unittest.TestCase):
    def run_fixture(self, failure=None):
        trace = []
        class Child:
            pid = 123
            def __init__(self, name):
                self.name, self.dead = name, False
                trace.append("start-" + name)
            def poll(self):
                return 0 if self.dead else None
            def terminate(self):
                self.dead = True
                trace.append("stop-" + self.name)
            def wait(self, timeout):
                return 0
        class Socket:
            def __enter__(self): return self
            def __exit__(self, *_): pass
            def bind(self, *_): pass
            def getsockname(self): return (p.LOOPBACK, 12345)
        class Obs:
            def __init__(self, *_):
                self.active = False
                self.stats = False
                self.stops = 0
                trace.append("open-ws")
            def call(self, kind, **_):
                trace.append(kind)
                if kind == failure:
                    if kind == "StartRecord": self.active = True
                    raise RuntimeError("injected " + kind)
                if kind == "GetSceneList": return {"scenes": [{"sceneName": "SplitcastZero"}]}
                if kind == "GetSpecialInputs": return {}
                if kind == "GetInputList": return {"inputs": []}
                if kind == "GetStreamStatus": return {"outputActive": False}
                if kind == "GetVideoSettings": return {"outputWidth": p.W, "outputHeight": p.H, "fpsNumerator": p.FPS, "fpsDenominator": 1}
                if kind == "GetSceneItemId": return {"sceneItemId": 1}
                if kind == "GetSceneItemTransform": return {"sceneItemTransform": {"sourceWidth": 1, "sourceHeight": 1}}
                if kind == "StartRecord": self.active = True
                if kind == "GetRecordStatus": return {"outputActive": self.active}
                if kind == "GetStats":
                    self.stats = True
                    return {"renderTotalFrames": 10, "renderSkippedFrames": 0, "outputTotalFrames": 10, "outputSkippedFrames": 0}
                if kind == "GetMediaInputStatus": return {"mediaState": "OBS_MEDIA_STATE_ENDED"}
                if kind == "StopRecord":
                    self.active = False
                    self.stops += 1
                    return {"outputPath": "/mock/file"}
                return {}
            def close(self): trace.append("close-ws")
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            run_id = "a" * 32
            session = home / ".local/share/splitcast-zero/runs" / run_id
            session.mkdir(parents=True)
            instance = Obs()
            def control():
                return b"STOP\n" if instance.stats else None
            with patch.object(Path, "home", return_value=home), \
                 patch.object(p, "listener", return_value=1234), \
                 patch.object(p, "control", side_effect=control), \
                 patch.object(p, "display", side_effect=lambda *_: Child("display")), \
                 patch.object(p, "profile", return_value="obs_x264"), \
                 patch.object(p.socket, "socket", return_value=Socket()), \
                 patch.object(p.subprocess, "Popen", side_effect=lambda *a, **k: Child("obs")), \
                 patch.object(p, "owned_listener", return_value=True), \
                 patch.object(p, "Obs", return_value=instance), \
                 patch.object(p, "seal", return_value={"bytes": 42, "sha256": "a" * 64}) as seal:
                if failure is None:
                    p.run(run_id, 3, "software")
                    seal.assert_called_once()
                    self.assertEqual(instance.stops, 1)
                else:
                    with self.assertRaises(RuntimeError):
                        p.run(run_id, 3, "software")
                    seal.assert_not_called()
                self.assertFalse(instance.active)
                self.assertLess(trace.index("close-ws"), trace.index("stop-obs"))
                self.assertLess(trace.index("stop-obs"), trace.index("stop-display"))
                self.assertEqual(list((session / "production").glob("obs-*")), [])
        return trace

    def test_actual_production_graph(self):
        self.run_fixture()

    def test_ready_failure_compensates_ambiguous_start(self):
        trace = self.run_fixture("StartRecord")
        self.assertIn("StopRecord", trace)

    def test_scene_failure_retires_actual_acquired_graph(self):
        self.run_fixture("CreateInput")


if __name__ == "__main__":
    unittest.main()
