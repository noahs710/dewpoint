"""Device-free release version regressions; no signing-key or GitHub access."""
import unittest
import hashlib
from pathlib import Path
import tempfile
from unittest.mock import patch

import release_updater as release


class ReleaseVersionTests(unittest.TestCase):
    def test_order_matches_stable_hotfix_scheme(self):
        values = ["0.9.9", "1.0.0", "1.0.0-r1", "1.0.0-r2", "1.0.0-r10", "1.0.1", "1.2.0", "2.0.0"]
        self.assertEqual(sorted(reversed(values), key=release.version_key), values)

    def test_invalid_versions_rejected(self):
        for bad in ("", "1.0", "v1.0.0", "1.0.0-r0", "1.0.0-rc1", "01.0.0", "1.01.0", "1.0.0-r01", "1.0.0+build", "1.0.0\n"):
            with self.subTest(bad=bad), self.assertRaises(SystemExit):
                release.version_key(bad)

    def test_print_and_package_share_exact_source_version(self):
        with patch.object(release, "source_versions", return_value=("1.0.2", "1.0.2")):
            self.assertEqual(release.resolve_version(), "1.0.2")
            self.assertEqual(release.resolve_version("1.0.2"), "1.0.2")
            for wrong in ("1.0.1", "1.0.3", "1.0.2-r1"):
                with self.subTest(wrong=wrong), self.assertRaises(SystemExit):
                    release.resolve_version(wrong)

    def test_mismatched_manifests_rejected_before_signer(self):
        with patch.object(release, "source_versions", return_value=("1.0.2", "1.0.1")), self.assertRaises(SystemExit):
            release.resolve_version("1.0.2")

    def test_invalid_matching_manifests_also_rejected(self):
        with patch.object(release, "source_versions", return_value=("1.0.2-rc", "1.0.2-rc")), self.assertRaises(SystemExit):
            release.resolve_version()

    def test_resident_packaging_requires_exact_helper_and_manifest_pair(self):
        self.assertEqual(release.resident_packaging_args(None, None), [])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            helper = root / "worker.exe"
            helper.write_bytes(b"fixture")
            notices = root / "notices"
            notices.mkdir()
            manifest = notices / "manifest.json"
            manifest.write_bytes(b"notice fixture")
            for pair in ((helper, None), (None, notices), (helper, notices)):
                with self.assertRaises(SystemExit):
                    release.resident_packaging_args(*pair)
            with patch.multiple(release, RESIDENT_BYTES=helper.stat().st_size,
                                RESIDENT_SHA256=hashlib.sha256(helper.read_bytes()).hexdigest(),
                                RESIDENT_NOTICE_SHA256=hashlib.sha256(manifest.read_bytes()).hexdigest()):
                args = release.resident_packaging_args(helper, notices)
                self.assertEqual(args[:2], ["--resident-helper", str(helper)])
                self.assertEqual(args[-2:], ["--resident-notices", str(notices)])
                manifest.write_bytes(b"edited")
                with self.assertRaises(SystemExit):
                    release.resident_packaging_args(helper, notices)

    def test_feed_cannot_roll_back_or_republish(self):
        with patch.object(release, "source_versions", return_value=("1.0.2-r1", "1.0.2-r1")):
            self.assertEqual(release.resolve_version(newer_than="1.0.2"), "1.0.2-r1")
            for equal_or_newer in ("1.0.2-r1", "1.0.2-r2", "1.0.3", "2.0.0"):
                with self.subTest(equal_or_newer=equal_or_newer), self.assertRaises(SystemExit):
                    release.resolve_version(newer_than=equal_or_newer)


if __name__ == "__main__":
    unittest.main()
