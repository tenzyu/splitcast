import pathlib, tempfile, unittest, sys, subprocess, json
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parent.parent))
from collect import join
class JoinTests(unittest.TestCase):
    def test_identity_join(self):
        with tempfile.TemporaryDirectory() as d:
            p=pathlib.Path(d)/'proxy'; o=pathlib.Path(d)/'obs'
            p.write_text('ZC_LEASE generation=2 dev=3 inode=4 commit_ns=100 result=1 release_gate_ms=0.1 lease_ms=1.0\n')
            o.write_text('[splitcast-zero] draw generation=2 dev=3 inode=4 commit_ns=100 admission_ns=110 request_ns=105 tick_ns=90 fence_submit_ns=120\n')
            self.assertEqual(join(p,o)['draw_without_matching_successful_lease'],0)
            o.write_text(o.read_text().replace('inode=4','inode=5'))
            self.assertEqual(join(p,o)['draw_without_matching_successful_lease'],1)
            self.assertEqual(join(p,o)['successful_lease_without_draw_log'],1)
    def test_v2_sessions_and_epoch(self):
        with tempfile.TemporaryDirectory() as d:
            p=pathlib.Path(d)/'proxy'; o=pathlib.Path(d)/'obs'
            p.write_text('ZC_LEASE session=9 generation=2 dev=3 inode=4 commit_ns=100 result=1 lease_ms=1.0\n'
                         'ZC_RELEASE session=9 generation=2 release_gate_ms=0.2\n')
            draw='[splitcast-zero] draw session=9 generation=2 dev=3 inode=4 commit_ns=100 admission_ns=110 request_ns=105 tick_ns=90 fence_submit_ns=120\n'
            o.write_text(draw)
            self.assertEqual(join(p,o)['release_gate_ms']['max'],0.2)
            self.assertEqual(join(p,o)['draw_without_matching_successful_lease'],0)
            o.write_text(draw + draw.replace('session=9','session=10'))
            self.assertEqual(join(p,o)['mixed_generation_ticks'],1)
            self.assertEqual(join(p,o)['draw_without_matching_successful_lease'],1)
    def test_dispatch_and_miss(self):
        with tempfile.TemporaryDirectory() as d:
            p=pathlib.Path(d)/'proxy'; o=pathlib.Path(d)/'obs'
            p.write_text('ZC_COMMIT_DISPATCH generation=2 observed_ns=1000000 before_send_ns=3000000 send_return_ns=4000000\n'
                         'ZC_RELEASE_DISPATCH generation=2 received_ns=5000000 before_send_ns=6000000 send_return_ns=7000000\n'
                         'ZC_MISS target=2 session=9 deadline_ns=8000000 end_ns=9000000 reason=exact_retired\n')
            o.write_text('[splitcast-zero] draw session=9 generation=2 dev=3 inode=4 commit_ns=100 admission_ns=110 request_ns=105 tick_ns=90 fence_submit_ns=120\n'
                         '[splitcast-zero] miss tick_ns=90 target=2 reason=no_offer end_ns=125\n'
                         '[splitcast-zero] miss tick_ns=91 target=0 reason=connect end_ns=130\n')
            result=join(p,o)['dispatch']
            self.assertEqual(result['commit_before_send_ms']['max'],2)
            self.assertEqual(result['release_before_send_ms']['max'],1)
            self.assertEqual(result['broker_misses'],{'exact_retired':1})
            self.assertEqual(result['obs_misses'],{'no_offer':1,'connect':1})
            self.assertEqual(result['ticks_with_draw_and_miss'],1)
            self.assertEqual(result['ticks_with_only_logged_miss'],1)
    def test_logs_only_cli(self):
        with tempfile.TemporaryDirectory() as d:
            p=pathlib.Path(d)/'proxy'; o=pathlib.Path(d)/'obs'
            p.write_text('ZC_LEASE session=9 generation=2 dev=3 inode=4 commit_ns=100 result=1 lease_ms=1.0\n')
            o.write_text('[splitcast-zero] draw session=9 generation=2 dev=3 inode=4 commit_ns=100 admission_ns=110 request_ns=105 tick_ns=90 fence_submit_ns=120\n')
            command=[sys.executable,str(pathlib.Path(__file__).resolve().parents[1]/'collect.py'),str(p),str(o)]
            result=json.loads(subprocess.check_output(command))
            self.assertIsNone(result['decoded_output'])
            self.assertEqual(result['source_evidence']['draws'],1)
            o.write_text('')
            self.assertEqual(subprocess.run(command,capture_output=True).returncode,2)
if __name__=='__main__': unittest.main()
