import pathlib, tempfile, unittest, sys, subprocess, json
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]))
from collect import join


class Evidence(unittest.TestCase):
    def test_repeat_and_mixed_tick(self):
        with tempfile.TemporaryDirectory() as d:
            p=pathlib.Path(d)/'proxy'; o=pathlib.Path(d)/'obs'
            p.write_text('ZC_PIN generation=1\nZC_PIN generation=2\nZC_PIN_DONE generation=1 result=1\n')
            a='[splitcast-zero] acquired session=9 generation=1 tick_ns=10\n'
            b='[splitcast-zero] draw session=9 generation=1 tick_ns=10\n'
            c='[splitcast-zero] draw session=9 generation=1 tick_ns=11\n'
            o.write_text(a+b+b+c)
            result=join(p,o)
            self.assertEqual(result['draws'],3)
            self.assertEqual(result['unique_ticks'],2)
            self.assertEqual(result['repeated_ticks'],1)
            self.assertEqual(result['mixed_generation_ticks'],0)
            self.assertEqual(result['draws_without_acquisition'],0)
            self.assertEqual(result['acquisitions_without_broker_offer'],0)
            self.assertEqual(result['acquired_without_completed_pin'],0)
            o.write_text(a+b+c+'[splitcast-zero] draw session=9 generation=2 tick_ns=11\n')
            result=join(p,o)
            self.assertEqual(result['mixed_generation_ticks'],1)
            self.assertEqual(result['draws_without_acquisition'],1)
    def test_logs_only_cli(self):
        with tempfile.TemporaryDirectory() as d:
            p=pathlib.Path(d)/'proxy'; o=pathlib.Path(d)/'obs'
            p.write_text('ZC_PIN generation=2\nZC_PIN_DONE generation=2 result=1\n')
            o.write_text('[splitcast-zero] acquired session=9 generation=2 tick_ns=10\n[splitcast-zero] draw session=9 generation=2 tick_ns=10\n')
            command=[sys.executable,str(pathlib.Path(__file__).resolve().parents[1]/'collect.py'),str(p),str(o)]
            result=json.loads(subprocess.check_output(command))
            self.assertIsNone(result['decoded_output'])
            self.assertEqual(result['source_evidence']['draws'],1)
            o.write_text('')
            self.assertEqual(subprocess.run(command,capture_output=True).returncode,2)
if __name__=='__main__': unittest.main()
