import importlib.util
from pathlib import Path
import struct
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("hig_visual_matrix", Path(__file__).with_name("hig_visual_matrix.py"))
M = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(M)


class CaptureValidation(unittest.TestCase):
    def test_scenes_cannot_supply_flags_or_paths(self):
        self.assertEqual(M.safe_scene("fixture-peak"), "fixture-peak")
        for bad in ("--live", "--live --snap", "../session", "a/b", "a\\b", "fixture;cmd", ""):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                M.safe_scene(bad)

    def test_sizes_are_bounded(self):
        self.assertEqual(M.requested_size("1180x760"), (1180, 760))
        for bad in ("1x1", "8192x900", "1440X900", "1440x900x1", "a", "1440x0"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                M.requested_size(bad)

    def test_png_header_checks_dimensions(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "image.png"
            path.write_bytes(b"\x89PNG\r\n\x1a\n" + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", 1180, 760))
            self.assertEqual(M.png_size(path), (1180, 760))
            path.write_bytes(b"invalid")
            with self.assertRaises(ValueError):
                M.png_size(path)


if __name__ == "__main__":
    unittest.main()
