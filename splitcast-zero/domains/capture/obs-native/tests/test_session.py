import os
import pathlib
import pty
import select
import subprocess
import tempfile
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

class Session(unittest.TestCase):
    def test_arm_disarm_cleanup(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            bin_dir = base / 'bin'; bin_dir.mkdir()
            osu = bin_dir / 'osu-lazer'; osu.write_text('#!/bin/sh\nexit 0\n'); osu.chmod(0o755)
            proxy = bin_dir / 'fake-proxy'; proxy.write_text('''#!/usr/bin/env python3
import os, socket, sys, time
s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
s.bind(sys.argv[1]); s.listen(1)
while not os.path.exists(os.environ['DONE']): time.sleep(.01)
'''); proxy.chmod(0o755)
            env = dict(os.environ, XDG_RUNTIME_DIR=tmp, WAYLAND_DISPLAY='test', ZC_OBS_PROXY=str(proxy), DONE=str(base/'done'), PATH=str(bin_dir)+':'+os.environ['PATH'])
            for k in ('LD_PRELOAD','OBS_VKCAPTURE','OBS_VKCAPTURE_GL_FPS','OBS_VKCAPTURE_GL_SYNC'): env.pop(k,None)
            runtime=base/'splitcast-zero-obs'; master,slave=pty.openpty()
            p=subprocess.Popen(['bash','launch.sh','session'],cwd=ROOT,env=env,stdin=slave,stdout=slave,stderr=slave)
            os.close(slave)
            def until(pred):
                limit=time.monotonic()+5
                while time.monotonic()<limit:
                    if pred(): return
                    if p.poll() is not None: raise AssertionError(f'early exit {p.returncode}')
                    if select.select([master],[],[],.02)[0]: os.read(master,4096)
                raise AssertionError('timeout')
            try:
                until(lambda:(runtime/'socket').is_socket())
                self.assertFalse((runtime/'ARM').exists())
                os.write(master,b'\n'); until(lambda:(runtime/'ARM').is_file())
                os.write(master,b'\n'); until(lambda:not (runtime/'ARM').exists())
                (base/'done').touch(); self.assertEqual(p.wait(timeout=5),0)
                self.assertFalse(runtime.exists())
            finally:
                (base/'done').touch()
                if p.poll() is None: p.wait(timeout=5)
                os.close(master)

if __name__ == '__main__': unittest.main()
