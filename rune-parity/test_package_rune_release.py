"""Offline launch routing / package seam regression; synthetic PE is never run."""
import hashlib
import json
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

PACKAGER = pathlib.Path(__file__).with_name("package_rune_preview.py")


class PackageContractTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.exe = self.root / "synthetic.exe"
        pe = bytearray(512)
        pe[:2] = b"MZ"
        struct.pack_into("<I", pe, 0x3c, 0x80)
        pe[0x80:0x84] = b"PE\0\0"
        struct.pack_into("<H", pe, 0x84, 0x8664)
        struct.pack_into("<H", pe, 0x80 + 24, 0x20b)
        struct.pack_into("<H", pe, 0x80 + 24 + 68, 2)
        self.exe.write_bytes(pe)
        self.digest = hashlib.sha256(pe).hexdigest().upper()
        self.readme = self.root / "README.txt"
        self.readme.write_text("Synthetic package-contract evidence only.", encoding="utf-8")
        self.notices = self.root / "notices"
        self.notices.mkdir()
        # Synthetic notices exercise the packager's minimum group/count guard.
        groups = []
        for i in range(100):
            group = {"name": f"synthetic-{i}", "version": "0", "notice_files": ["LICENSE"]}
            groups.append(group)
            path = self.notices / f"{group['name']}-0"
            path.mkdir()
            (path / "LICENSE").write_text("fixture", encoding="utf-8")
        (self.notices / "index.json").write_text(json.dumps({"packages": groups}), encoding="utf-8")

    def package(self, name, release=False, digest=None):
        out = self.root / name
        cmd = [sys.executable, str(PACKAGER), "--exe", str(self.exe), "--sha256", digest or self.digest,
               "--notices", str(self.notices), "--readme", str(self.readme), "--out", str(out)]
        if release:
            cmd.append("--release")
        return out, subprocess.run(cmd, capture_output=True, text=True, check=False)

    def test_release_routes_and_no_legacy_preview_only_launcher(self):
        out, proc = self.package("release.zip", release=True)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        receipt = json.loads(proc.stdout)
        self.assertEqual(receipt["package_mode"], "release")
        self.assertEqual(receipt["program"], "Dewpoint/dewpoint.exe")
        self.assertEqual(receipt["live_launcher"], "Dewpoint/Dewpoint.cmd")
        with zipfile.ZipFile(out) as zip_:
            self.assertIsNone(zip_.testzip())
            self.assertEqual(hashlib.sha256(zip_.read(receipt["program"])).hexdigest().upper(), self.digest)
            self.assertEqual(zip_.read("Dewpoint/SHA256.txt").decode(), self.digest + "  dewpoint.exe\r\n")
            expected = {"Dewpoint.cmd": "--live", "Device-Free-Preview.cmd": "--preview", "Simulator.cmd": "--simulator-memory"}
            for launcher, flag in expected.items():
                self.assertEqual(zip_.read("Dewpoint/" + launcher).decode().splitlines(),
                                 ["@echo off", 'cd /d "%~dp0"', f'start "" "%~dp0dewpoint.exe" {flag}'])
            self.assertIn('set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\\Dewpoint-Rune-Release-Test"',
                          zip_.read("Dewpoint/Dewpoint-Isolated-Data.cmd").decode())
            self.assertNotIn("Dewpoint/Experimental-Live-Existing-Data.cmd", zip_.namelist())

    def test_carta_launch_is_isolated_and_logging_is_opt_in(self):
        out, proc = self.package("carta.zip", release=True)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        with zipfile.ZipFile(out) as z:
            route = z.read("Dewpoint/CARTA Test.cmd").decode("ascii")
            self.assertIn(r'set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\Dewpoint-CARTA-Test"', route)
            self.assertIn('set "DEWPOINT_SHOW_ALL_BLE=1"', route)
            self.assertIn(r'set "DEWPOINT_CARTA_LOG=%~dp0CARTA-report.txt"', route)
            self.assertIn('echo Dewpoint CARTA monitor report - run started %DATE% %TIME%', route)
            self.assertNotIn("R6", route)
            self.assertIn('"%~dp0dewpoint.exe" --live', route)
            self.assertNotIn(b'DEWPOINT_CARTA_LOG', z.read("Dewpoint/Dewpoint.cmd"))
            self.assertNotIn("Dewpoint/CARTA-report.txt", z.namelist())

    def test_legacy_packager_unchanged(self):
        out, proc = self.package("preview.zip")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        receipt = json.loads(proc.stdout)
        self.assertEqual(receipt["package_mode"], "preview")
        with zipfile.ZipFile(out) as zip_:
            self.assertTrue(zip_.read("Dewpoint-Rune-Preview/Preview.cmd").decode().endswith('dewpoint-rune-preview.exe"\r\n'))
            self.assertTrue(zip_.read("Dewpoint-Rune-Preview/Experimental-Live-Existing-Data.cmd").decode().endswith('" --live\r\n'))
            self.assertIn("Dewpoint-Rune-Preview/Native-Transparency-Preview.cmd", zip_.namelist())

    def test_release_requires_real_readme_and_hash(self):
        self.readme.write_text("@VERIFIED@", encoding="utf-8")
        out, proc = self.package("placeholder.zip", release=True)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("completed verification evidence", proc.stderr)
        self.assertFalse(out.exists())
        self.readme.write_text("Synthetic evidence only.", encoding="utf-8")
        out, proc = self.package("badhash.zip", release=True, digest="0" * 64)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("hash mismatch", proc.stderr)
        self.assertFalse(out.exists())

    def test_existing_archive_refuses_overwrite(self):
        out = self.root / "existing.zip"
        out.write_bytes(b"retain this")
        _, proc = self.package(out.name, release=True)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("overwrite", proc.stderr)
        self.assertEqual(out.read_bytes(), b"retain this")


if __name__ == "__main__":
    unittest.main()
