from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
import unittest
import cache_budget as budget

class BudgetTests(unittest.TestCase):
    def test_exact_files_and_limits(self):
        with TemporaryDirectory() as directory:
            root=Path(directory); (root/'a').write_bytes(b'123'); (root/'nested').mkdir(); (root/'nested'/'b').write_bytes(b'4567')
            self.assertEqual(budget.admit([root],7),(7,True))
            self.assertEqual(budget.admit([root],6),(7,False))
            self.assertEqual(budget.admit([root/'absent'],7),(0,False))
            self.assertTrue((root/'a').exists())
            self.assertTrue((root/'nested'/'b').exists())
    def test_error_skips_save(self):
        with patch.object(budget,'byte_size',side_effect=OSError('fixture inaccessible')):
            self.assertEqual(budget.admit([],7),(None,False))

if __name__=='__main__': unittest.main()
