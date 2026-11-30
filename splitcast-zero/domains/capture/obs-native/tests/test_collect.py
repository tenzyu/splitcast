import pathlib, tempfile, unittest, sys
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
if __name__=='__main__': unittest.main()
