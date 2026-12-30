import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality.probe import PROTOCOL, Probe, ProbeFailed  # noqa: E402

GREETING = {'protocol': PROTOCOL, 'limit': 100, 'firstPage': 8, 'clock': 'c'}
SEEN = {'stage': 'ranked', 'mode': 'diagnostic', 'limit': 100, 'reading': 'あ', 'candidates': [{'reading': 'あ', 'surface': '亜', 'origin': 'search'}]}


class ProbeTests(unittest.TestCase):
    def probe(self, body, greeting=GREETING, timeout=10):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        script = Path(folder.name) / 'probe.py'
        script.write_text(f'import json,sys,time\ndef say(v): print(json.dumps(v),flush=True)\nsay({greeting!r})\nseen={SEEN!r}\nfor line in sys.stdin:\n    r=json.loads(line)\n    {body}\n')
        probe = Probe([sys.executable, script], timeout=timeout)
        self.addCleanup(probe.close)
        return probe

    def test_one_process_answers_in_order(self):
        with self.probe("say({'id':r['id'],'observations':[seen],'asked':r})") as probe:
            first, second = probe.ask('1', reading='そしき'), probe.ask('2', keys='soshiki', modes=['conversion'])
            process = probe._process
        self.assertEqual(first['asked']['reading'], 'そしき')
        self.assertNotIn('keys', first['asked'])
        self.assertEqual(second['asked'], {'id': '2', 'keys': 'soshiki', 'modes': ['conversion'], 'limit': 100})
        self.assertEqual(process.returncode, 0)

    def test_faults_are_noticed_and_end_the_probe(self):
        for body in ("say({'id':'other','observations':[]})", "print('text',flush=True)", 'sys.exit(3)', 'say([1])', "say({'id':r['id']})", "say({'id':r['id'],'observations':[seen,seen]})",
                     "say({'id':r['id'],'observations':[{**seen,'stage':'new'}]})", "say({'id':r['id'],'observations':[{**seen,'candidates':[{'reading':'あ','surface':'a\\n','origin':'x'}]}]})",
                     "say({'id':r['id'],'observations':[{**seen,'limit':101}]})", "sys.stdout.write('{');sys.stdout.flush();sys.exit()"):
            with self.subTest(body):
                probe = self.probe(body)
                with self.assertRaises(ProbeFailed):
                    probe.ask('1', reading='あ')
                self.assertIsNotNone(probe._process.poll())
                with self.assertRaises(ProbeFailed):
                    probe.ask('2', reading='あ')

    def test_a_probe_that_hangs_is_ended(self):
        probe = self.probe('time.sleep(60)', timeout=1)
        started = time.monotonic()
        with self.assertRaisesRegex(ProbeFailed, 'within 1 seconds'):
            probe.ask('1', reading='あ')
        self.assertIsNotNone(probe._process.poll())
        self.assertLess(time.monotonic() - started, 9)

    def test_another_version_is_refused(self):
        with self.assertRaisesRegex(ProbeFailed, 'build it again'):
            self.probe('pass', greeting={**GREETING, 'protocol': PROTOCOL + 1})
        with self.assertRaises(ProbeFailed):
            Probe(['/nonexistent/probe'])

    @unittest.skipUnless((ROOT / '.build/release/QualityProbe').is_file(), 'the probe is not built')
    def test_the_real_program_with_a_made_up_engine(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            (folder / 'engine.py').write_text('''import json, sys, time
for line in sys.stdin:
    r = json.loads(line)
    if 'cancel' in r: continue
    if r['reading'] == 'とまる': time.sleep(30)
    words = [r['reading'] + str(n) for n in range(min(r['limit'], 20))]
    a = {'id': r['id'], 'surfaces': words}
    if r.get('trace'): a |= {'decoder': words[::-1], 'origins': ['search'] * len(words), 'timings': {'search': 1.0}}
    if r.get('among'): a = {'id': r['id'], 'surfaces': [r['reading'], *r['among']], 'costs': [1.0] * (1 + len(r['among']))}
    print('OREOREIME:' + json.dumps(a), flush=True)
''')
            (folder / 'config.json').write_text(json.dumps({'executable': sys.executable, 'arguments': [str(folder / 'engine.py')]}))
            with Probe(engine=folder / 'config.json', timeout=6) as probe:
                answer = probe.ask('1', keys='soshiki')
                seen = {(item['mode'], item['stage']): [c['surface'] for c in item['candidates']] for item in answer['observations']}
                self.assertEqual((seen['diagnostic', 'decoder'][0], seen['diagnostic', 'ranked'][0], seen['suggestion', 'presented'][0]), ('そしき19', 'そしき0', 'そしき0'))
                self.assertIn('error', probe.ask('2', reading='あ' * 257))
                # The engine takes too long: noted, and the next one is answered.
                late = probe.ask('3', reading='とまる', modes=['diagnostic'])
                self.assertTrue(all('timedOut' in item['error'] for item in late['observations']))
                self.assertEqual(probe.ask('4', keys='soshiki'), {**answer, 'id': '4'})

    @unittest.skipUnless((ROOT / '.build/release/QualityProbe').is_file(), 'the probe is not built')
    def test_giving_up_and_wrong_use(self):
        binary = ROOT / '.build/release/QualityProbe'
        self.assertEqual(subprocess.run([binary], capture_output=True, timeout=30).returncode, 2)
        ended = subprocess.run([binary, '--data', ROOT / 'Data'], input=b'nonsense\n', capture_output=True, timeout=30)
        self.assertEqual((ended.returncode, len(ended.stdout.splitlines())), (1, 1))


if __name__ == '__main__':
    unittest.main()
