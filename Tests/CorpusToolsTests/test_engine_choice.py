import importlib.util
import json
from pathlib import Path
import unittest

ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('contracts',ROOT/'Packages/CorpusIME/Python/contracts.py')
contracts=importlib.util.module_from_spec(spec);spec.loader.exec_module(contracts)


class EngineChoiceTests(unittest.TestCase):
    def test_v1_unless_the_profile_asks_for_v2(self):
        base=['--dictionary','dictionary']
        self.assertEqual(contracts.engine_arguments({'base_arguments':base}),base)
        self.assertEqual(contracts.engine_arguments({'base_arguments':base,'engine':'v1'}),base)
        self.assertEqual(contracts.engine_arguments({'base_arguments':base,'engine':'v2'}),[*base,'--engine','v2'])
        self.assertEqual(base,['--dictionary','dictionary'])
        for wrong in ['v3','V2',None,2]:
            with self.assertRaises(ValueError):contracts.engine_arguments({'base_arguments':base,'engine':wrong})

    def test_back_to_v1_is_one_setting(self):
        """The way back from v2 (#85): "engine" set to v1, or taken out, and
        the search gets exactly what it got before v2 was chosen."""
        shipped=json.loads((ROOT/'Data/engine-profile.json').read_text())
        on_v2={**shipped,'engine':'v2'}
        self.assertEqual(contracts.engine_arguments(on_v2)[-2:],['--engine','v2'])
        before=contracts.engine_arguments(shipped)
        self.assertEqual(contracts.engine_arguments({**on_v2,'engine':'v1'}),before)
        self.assertEqual(contracts.engine_arguments({k:v for k,v in on_v2.items() if k!='engine'}),before)
        self.assertEqual(before,shipped['base_arguments'])

    def test_v1_stays_the_default_until_v2_is_adopted(self):
        rules=json.loads((ROOT/'Data/quality/v2-adoption.json').read_text())
        shipped=json.loads((ROOT/'Data/engine-profile.json').read_text())
        self.assertEqual(shipped.get('engine','v1'),rules['default'])


if __name__=='__main__':
    unittest.main()
