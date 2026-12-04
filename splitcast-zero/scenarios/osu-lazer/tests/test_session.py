import os
import sys
import pathlib
import pty
import select
import subprocess
import sys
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
            proxy = bin_dir / 'fake-proxy'; proxy.write_text('#!' + sys.executable + '\n' + '''import os, socket, sys, time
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


    def test_auto_no_terminal_and_cleanup(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            bin_dir = base / 'bin'; bin_dir.mkdir()
            osu = bin_dir / 'osu-lazer'; osu.write_text('#!/bin/sh\\nexit 0\\n'.replace('\\n','\n')); osu.chmod(0o755)
            proxy = bin_dir / 'fake-proxy'
            proxy.write_text("#!" + sys.executable + "\n" + """import os, pathlib, socket, sys, time
assert os.environ['ZC_AUTO_ARM'] == '1'
arm = pathlib.Path(sys.argv[2])
assert arm.is_file()
s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
s.bind(sys.argv[1]); s.listen(1)
while arm.exists(): time.sleep(.01)
""")
            proxy.chmod(0o755)
            env = dict(os.environ, XDG_RUNTIME_DIR=tmp, WAYLAND_DISPLAY='test',
                       ZC_OBS_PROXY=str(proxy), PATH=str(bin_dir)+':'+os.environ['PATH'])
            for k in ('LD_PRELOAD','OBS_VKCAPTURE','OBS_VKCAPTURE_GL_FPS','OBS_VKCAPTURE_GL_SYNC'): env.pop(k,None)
            runtime=base/'splitcast-zero-obs'
            p=subprocess.Popen(['bash','launch.sh','auto'],cwd=ROOT,env=env,stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
            try:
                limit=time.monotonic()+5
                while not (runtime/'socket').is_socket() and time.monotonic()<limit and p.poll() is None: time.sleep(.01)
                self.assertTrue((runtime/'socket').is_socket())
                self.assertTrue((runtime/'ARM').is_file())
                # Duplicate launch cannot disarm or take over the original session.
                duplicate=subprocess.run(['bash','launch.sh','auto'],cwd=ROOT,env=env,stdin=subprocess.DEVNULL,capture_output=True,timeout=5)
                self.assertNotEqual(duplicate.returncode,0)
                self.assertTrue((runtime/'ARM').is_file())
                subprocess.run(['bash','launch.sh','stop'],cwd=ROOT,env=env,check=True,timeout=5)
                p.communicate(timeout=5)
                self.assertEqual(p.returncode,0)
                self.assertFalse(runtime.exists())
            finally:
                (runtime/'ARM').unlink(missing_ok=True)
                if p.poll() is None: p.kill()
                p.communicate(timeout=5)

    def test_managed_control_eof_disarms_without_terminating_game(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            bin_dir = base / 'bin'; bin_dir.mkdir()
            osu = bin_dir / 'osu-lazer'; osu.write_text('#!/bin/sh\nexit 0\n'); osu.chmod(0o755)
            proxy = bin_dir / 'fake-proxy'
            proxy.write_text("#!" + sys.executable + "\n" + """import os, pathlib, socket, sys, time
runtime = pathlib.Path(sys.argv[1]).parent
s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
s.bind(sys.argv[1]); s.listen(1)
(runtime/'SOURCE').touch()
while not pathlib.Path(os.environ['DONE']).exists(): time.sleep(.01)
""")
            proxy.chmod(0o755)
            evidence = base / 'evidence'; evidence.mkdir()
            env = dict(os.environ, XDG_RUNTIME_DIR=tmp, WAYLAND_DISPLAY='test',
                       ZC_OBS_PROXY=str(proxy), ZC_LAUNCH_EVIDENCE=str(evidence),
                       DONE=str(base/'done'), PATH=str(bin_dir)+':'+os.environ['PATH'])
            for k in ('LD_PRELOAD','OBS_VKCAPTURE','OBS_VKCAPTURE_GL_FPS','OBS_VKCAPTURE_GL_SYNC'): env.pop(k,None)
            runtime = base/'splitcast-zero-obs'
            p = subprocess.Popen(['bash','launch.sh','managed'],cwd=ROOT,env=env,
                                 stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,
                                 start_new_session=True)
            def until(pred):
                limit = time.monotonic()+5
                while time.monotonic()<limit:
                    if pred(): return
                    if p.poll() is not None: raise AssertionError(f'early exit {p.returncode}')
                    time.sleep(.01)
                raise AssertionError('timeout')
            try:
                until(lambda:(runtime/'SOURCE').is_file())
                self.assertTrue((runtime/'ARM').is_file())
                st = runtime.stat()
                self.assertEqual((evidence/'authorization-owned').read_text().strip(), f'{st.st_dev}:{st.st_ino}')
                p.stdin.close()
                until(lambda:(evidence/'authorization-released').is_file())
                self.assertFalse((runtime/'ARM').exists())
                self.assertTrue((runtime/'socket').is_socket())
                self.assertIsNone(p.poll(), 'disarm must not terminate game')
                (base/'done').touch()
                self.assertEqual(p.wait(timeout=5),0)
                self.assertFalse(runtime.exists())
            finally:
                (base/'done').touch()
                if p.poll() is None: p.wait(timeout=5)
                if not p.stdin.closed: p.stdin.close()

if __name__ == '__main__': unittest.main()
