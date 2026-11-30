import importlib.util
import os
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('host_sample', Path(__file__).resolve().parents[1]/'host-sample.py')
m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)


class HostSample(unittest.TestCase):
    def test_explicit_and_discovered_identity(self):
        with tempfile.TemporaryDirectory() as d:
            proc = Path(d)
            p = proc/'123'; p.mkdir(); (p/'comm').write_text('osu!\n')
            fields = ['0']*22; fields[0]='R'; fields[11]='11'; fields[12]='7'; fields[19]='200'; fields[21]='9'
            (p/'stat').write_text('123 (osu! with ) embedded) '+' '.join(fields)+'\n')
            actual = m.proc_sample(proc)
            self.assertEqual(actual, [{'label':'osu!', 'comm':'osu!', 'pid':123, 'start_ticks':200, 'cpu_ticks':18, 'rss_pages':9}])
            self.assertEqual(m.proc_sample(proc, [('game',123)])[0]['label'],'game')
            (p/'stat').unlink(); self.assertEqual(m.proc_sample(proc),[])

    def test_running_self(self):
        result = m.proc_sample(explicit=[('test',os.getpid())])
        self.assertEqual(len(result),1)
        self.assertGreater(result[0]['start_ticks'],0)
        self.assertGreater(result[0]['rss_pages'],0)


if __name__ == '__main__': unittest.main()
