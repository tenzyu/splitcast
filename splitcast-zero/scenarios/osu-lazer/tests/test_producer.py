import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

PRODUCER = pathlib.Path(__file__).resolve().parents[1] / "producer.sh"


class Producer(unittest.TestCase):
    def environment(self, directory):
        bin_dir = directory / "bin"
        bin_dir.mkdir()
        game = bin_dir / "osu-lazer"
        game.write_text(
            "#!" + sys.executable + "\n"
            "import json, os, sys\n"
            "print(json.dumps({'args': sys.argv[1:], 'renderer': os.environ.get('OSU_GRAPHICS_RENDERER'), "
            "'surface': os.environ.get('OSU_GRAPHICS_SURFACE'), "
            "'video_driver': os.environ.get('SDL_VIDEO_DRIVER')}))\n"
        )
        game.chmod(0o755)
        env = dict(os.environ, PATH=str(bin_dir) + ":" + os.environ["PATH"])
        for name in ("ZC_MESA_RESERVE", "ZC_ALLOW_STOCK_POOL", "LD_PRELOAD"):
            env.pop(name, None)
        return env

    def test_stock_pool_requires_explicit_opt_in(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = self.environment(pathlib.Path(tmp))
            result = subprocess.run(
                ["bash", str(PRODUCER)], env=env, capture_output=True, text=True, timeout=5
            )
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, "")
            self.assertIn("explicitly allow stock-pool diagnostic", result.stderr)

    def test_stock_pool_preserves_game_arguments_and_graphics_policy(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = self.environment(pathlib.Path(tmp))
            env.update(
                ZC_ALLOW_STOCK_POOL="1",
                OSU_GRAPHICS_RENDERER="gl",
                OSU_GRAPHICS_SURFACE="OpenGL",
                SDL_VIDEO_DRIVER="wayland",
            )
            result = subprocess.run(
                ["bash", str(PRODUCER), "--sample", "argument with spaces"],
                env=env, capture_output=True, text=True, timeout=5,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                json.loads(result.stdout),
                {
                    "args": ["--sample", "argument with spaces"],
                    "renderer": "gl",
                    "surface": "OpenGL",
                    "video_driver": "wayland",
                },
            )


if __name__ == "__main__":
    unittest.main()
