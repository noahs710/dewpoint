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

    def test_gpu_opt_in_and_exact_pid_filter(self):
        args = smoke.parse_args(["dewpoint.exe", "new"])
        self.assertFalse(args.gpu_counters)
        self.assertTrue(smoke.parse_args(["dewpoint.exe", "new", "--gpu-counters"]).gpu_counters)
        a = "pid_41_luid_0x0_0x1_phys_0_eng_0_engtype_3D"
        b = "pid_41_luid_0x0_0x1_phys_0_eng_1_engtype_Copy"
        other = "pid_410_luid_0x0_0x1_phys_0_eng_0_engtype_3D"
        sample = smoke.owned_gpu_sample(41, [(a, 0, 6.5), (b, 1, 1.0), (other, 0, 99.)])
        self.assertEqual(sample["status"], "ok")
        self.assertEqual([e["name"] for e in sample["engines"]], [a, b])
        self.assertEqual(sample["max_engine_percent"], 6.5)
        self.assertEqual(sample["sum_3d_engine_percent"], 6.5)
        unavailable = smoke.owned_gpu_sample(41, [(other, 0, 99.)])
        self.assertEqual(unavailable["status"], "unavailable")
        self.assertIsNone(unavailable["max_engine_percent"])

    def test_gpu_status_and_aggregation_do_not_turn_missing_into_zero(self):
        a = "pid_41_luid_0x0_0x1_phys_0_eng_0_engtype_3D"
        b = "pid_41_luid_0x0_0x1_phys_0_eng_1_engtype_3D"
        partial = smoke.owned_gpu_sample(41, [(a, 0, 2.), (b, 2, 0.)])
        self.assertEqual(partial["status"], "partial")
        for value in [float("nan"), float("inf"), -1, 101]:
            self.assertEqual(smoke.owned_gpu_sample(41, [(a, 0, value)])["status"], "unavailable")
        self.assertEqual(smoke.owned_gpu_sample(41, [(a, 0, 3.), (a, 0, 3.)])["status"], "unavailable")
        self.assertEqual(smoke.gpu_sample_summary([])["status"], "unavailable")
        zero = smoke.owned_gpu_sample(41, [(a, 0, 0.)])
        self.assertEqual(zero["status"], "ok")
        self.assertEqual(zero["max_engine_percent"], 0)
        active = smoke.owned_gpu_sample(41, [(a, 0, 60.), (b, 0, 70.)])
        self.assertEqual(active["max_engine_percent"], 70.)
        self.assertEqual(active["sum_3d_engine_percent"], 130.)
        summary = smoke.gpu_sample_summary([partial, zero, active, {"status": "unavailable"}])
        self.assertEqual(summary["status"], "partial")
        self.assertEqual(summary["sample_count"], 4)
        self.assertEqual(summary["valid_sample_count"], 2)
        self.assertEqual(summary["max_engine_percent_mean"], 35.)
        self.assertEqual(summary["sum_3d_engine_percent_mean"], 65.)
        self.assertIsNone(smoke.gpu_sample_summary([partial])["max_engine_percent_mean"])

    def test_idle_gpu_limit_collects_a_full_window_and_rejects_invalid_limits(self):
        base = ["dewpoint.exe", "new", "--max-idle-gpu-percent"]
        args = smoke.parse_args([*base, "0"])
        self.assertTrue(args.gpu_counters)
        self.assertEqual(args.sample_seconds, 10)
        self.assertEqual(args.max_idle_gpu_percent, 0)
        for options in [["nan"], ["inf"], ["-1"], ["101"], ["1", "--sample-seconds", "1"]]:
            with self.subTest(options=options), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                smoke.parse_args([*base, *options])

    def test_idle_gpu_limit_catches_intermittent_spikes_and_missing_samples(self):
        name = "pid_41_luid_0x0_0x1_phys_0_eng_0_engtype_3D"
        zero = smoke.owned_gpu_sample(41, [(name, 0, 0.)])
        spike = smoke.owned_gpu_sample(41, [(name, 0, 25.1)])
        compute = smoke.owned_gpu_sample(41, [(name, 0, 0.), (name.replace("3D", "Compute 0"), 0, 26.)])
        quiet = smoke.gpu_sample_summary([zero] * 9)
        self.assertTrue(smoke.idle_gpu_passes(quiet, 0))
        copy = name.replace("3D", "Copy")
        partial = smoke.owned_gpu_sample(41, [(name, 0, 0.), (copy, 2, 0.)])
        copy_only = smoke.owned_gpu_sample(41, [(copy, 0, 0.)])
        for bad in [spike, compute, {"status": "unavailable"}, partial, copy_only]:
            summary = smoke.gpu_sample_summary([zero] * 4 + [bad] + [zero] * 4)
            self.assertLess(summary["max_engine_percent_mean"], 5)
            self.assertFalse(smoke.idle_gpu_passes(summary, 5))
        self.assertFalse(smoke.idle_gpu_passes(smoke.gpu_sample_summary([]), 5))
        self.assertFalse(smoke.idle_gpu_passes(smoke.gpu_sample_summary([zero]), 5))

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
