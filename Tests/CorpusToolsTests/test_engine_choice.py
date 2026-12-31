import importlib.util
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


if __name__=='__main__':
    unittest.main()
