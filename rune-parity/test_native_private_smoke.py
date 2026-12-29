"""Pure validation of the private preview runner; never starts any Win32 process."""
import contextlib
import io
from pathlib import Path
import tempfile
import unittest

import native_private_smoke as smoke


class PrivateSmokeTests(unittest.TestCase):
    def test_size_list_and_limits(self):
        args = smoke.parse_args(["dewpoint.exe", "new", "--size", "1180x760", "--size", "3440x1440"])
        self.assertEqual(args.size, [(1180, 760), (3440, 1440)])
        invalid = [["--size", "10x10"], ["--size", "1180x760", "--size", "1180x760"],
                   ["--sample-seconds", "nan"], ["--sample-seconds", "99"],
                   ["--sample-interval-ms", "10"], ["--expected-sha256", "wrong"]]
        for options in invalid:
            with self.subTest(options=options), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                smoke.parse_args(["dewpoint.exe", "new", *options])

    def test_client_to_outer_uses_observed_border(self):
        row = {"outer": [15, 20, 1211, 819], "client": [0, 0, 1180, 760]}
        self.assertEqual(smoke.requested_outer(row, (3440, 1440)), (3456, 1479))
        self.assertEqual(smoke.RESIZE_FLAGS & 0x0010, 0x0010)  # SWP_NOACTIVATE
        self.assertEqual(smoke.RESIZE_FLAGS & 0x0004, 0x0004)  # SWP_NOZORDER

    def test_summary_uses_elapsed_process_clock(self):
        samples = [{"cpu_ms": 20, "working_set_bytes": 100, "private_bytes": 90},
                   {"cpu_ms": 120, "working_set_bytes": 160, "private_bytes": 150}]
        result = smoke.sample_summary(samples, 2, 8)
        self.assertEqual(result["cpu_percent_one_logical_cpu"], 5)
        self.assertEqual(result["cpu_percent_all_logical_cpus"], 0.625)
        self.assertEqual(result["working_set_bytes_max_sampled"], 160)
        with self.assertRaises(ValueError):
            smoke.sample_summary(list(reversed(samples)), 2, 8)

    def test_paths_reject_existing_output_and_wrong_digest(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            exe = folder / "fixture.exe"
            exe.write_bytes(b"test")  # pure bytes; never executed
            path = folder / "new"
            args = smoke.parse_args([str(exe), str(path), "--expected-sha256", smoke.file_sha256(exe)])
            self.assertEqual(smoke.checked_paths(args)[0], exe.resolve())
            self.assertFalse(path.exists())
            args.expected_sha256 = "0" * 64
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                smoke.checked_paths(args)
            path.mkdir()
            with self.assertRaisesRegex(ValueError, "reused"):
                smoke.checked_paths(args)
