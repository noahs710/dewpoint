"""Offline launch routing / package seam regression; synthetic PE is never run."""
import hashlib
import json
import pathlib
import re
import struct
import subprocess
import sys
import tempfile
import tomllib
import unittest
import zipfile

PACKAGER = pathlib.Path(__file__).with_name("package_rune_release.py")


class PackageContractTest(unittest.TestCase):
    def test_windows_exports_include_native_save_dialogs(self):
        manifest = PACKAGER.parents[1] / "rune-preview" / "Cargo.toml"
        app = tomllib.loads(manifest.read_text(encoding="utf-8"))
        self.assertIn("native-file-dialog", app["dependencies"]["rune"]["features"])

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

    def package(self, name, digest=None, extra=None):
        out = self.root / name
        cmd = [sys.executable, str(PACKAGER), "--exe", str(self.exe), "--sha256", digest or self.digest,
               "--notices", str(self.notices), "--readme", str(self.readme), "--out", str(out)]
        return out, subprocess.run(cmd + (extra or []), capture_output=True, text=True, check=False)

    def test_explicit_resident_helper_requires_verified_binary_and_complete_notices(self):
        helper=self.root/"synthetic-worker.exe"
        pe=bytearray(self.exe.read_bytes())
        struct.pack_into("<H",pe,0x80+24+68,3)
        helper.write_bytes(pe)
        digest=hashlib.sha256(pe).hexdigest().upper()
        notices=self.root/"resident-notices"
        notices.mkdir()
        license_data=b"Synthetic license fixture"
        (notices/"LICENSE").write_bytes(license_data)
        manifest={"complete":True,"helper_sha256":digest,"helper_bytes":len(pe),"notice_files":{"LICENSE":hashlib.sha256(license_data).hexdigest()}}
        (notices/"manifest.json").write_text(json.dumps(manifest),encoding="utf-8")
        args=["--resident-helper",str(helper),"--resident-sha256",digest,"--resident-notices",str(notices)]
        out,proc=self.package("resident.zip",extra=args)
        self.assertEqual(proc.returncode,0,proc.stderr)
        receipt=json.loads(proc.stdout)
        self.assertEqual(receipt["resident_sha256"],digest)
        with zipfile.ZipFile(out) as z:
            self.assertEqual(z.read("Dewpoint/pocket-tts-resident.exe"),pe)
            self.assertEqual(z.read("Dewpoint/Licenses/Pocket-Resident/LICENSE"),license_data)
            self.assertIn(digest+"  pocket-tts-resident.exe",z.read("Dewpoint/SHA256.txt").decode())
        out,proc=self.package("partial.zip",extra=args[:2])
        self.assertNotEqual(proc.returncode,0)
        self.assertFalse(out.exists())
        (notices/"LICENSE").write_bytes(b"tampered")
        out,proc=self.package("tampered-notice.zip",extra=args)
        self.assertNotEqual(proc.returncode,0)
        self.assertFalse(out.exists())
        (notices/"LICENSE").write_bytes(license_data)
        manifest["complete"]=False
        (notices/"manifest.json").write_text(json.dumps(manifest),encoding="utf-8")
        out,proc=self.package("incomplete-notice.zip",extra=args)
        self.assertNotEqual(proc.returncode,0)
        self.assertFalse(out.exists())

    def test_release_routes_and_no_legacy_preview_only_launcher(self):
        out, proc = self.package("release.zip")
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
            self.assertIn(r'set "DEWPOINT_AI_DIR=%DEWPOINT_DATA_DIR%\ai"',
                          zip_.read("Dewpoint/Dewpoint-Isolated-Data.cmd").decode())
            self.assertIn('set "DEWPOINT_ISOLATED_LAUNCH=1"',
                          zip_.read("Dewpoint/Dewpoint-Isolated-Data.cmd").decode())
            self.assertNotIn(b'DEWPOINT_ISOLATED_LAUNCH', zip_.read("Dewpoint/Dewpoint.cmd"))
            self.assertNotIn(b'DEWPOINT_AI_DIR', zip_.read("Dewpoint/Dewpoint.cmd"))
            self.assertNotIn("Dewpoint/Experimental-Live-Existing-Data.cmd", zip_.namelist())

    def test_carta_launch_is_isolated_and_logging_is_opt_in(self):
        out, proc = self.package("carta.zip")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        with zipfile.ZipFile(out) as z:
            route = z.read("Dewpoint/CARTA Test.cmd").decode("ascii")
            self.assertIn(r'set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\Dewpoint-CARTA-Test"', route)
            self.assertIn(r'set "DEWPOINT_AI_DIR=%DEWPOINT_DATA_DIR%\ai"', route)
            self.assertIn('set "DEWPOINT_SHOW_ALL_BLE=1"', route)
            self.assertIn('set "DEWPOINT_ISOLATED_LAUNCH=1"', route)
            self.assertIn(r'set "DEWPOINT_CARTA_LOG=%DEWPOINT_DATA_DIR%\CARTA-report.txt"', route)
            self.assertNotIn('set "DEWPOINT_CARTA_LOG=%~dp0', route)
            self.assertIn('type nul >>"%DEWPOINT_CARTA_LOG%"', route)
            self.assertNotIn('echo Dewpoint CARTA monitor report - run started', route)
            self.assertNotIn("R6", route)
            self.assertIn('"%~dp0dewpoint.exe" --live', route)
            self.assertNotIn(b'DEWPOINT_CARTA_LOG', z.read("Dewpoint/Dewpoint.cmd"))
            self.assertNotIn("Dewpoint/CARTA-report.txt", z.namelist())

    def test_only_production_package_exists(self):
        out, proc = self.package("default.zip")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        receipt = json.loads(proc.stdout)
        self.assertEqual(receipt["package_mode"], "release")
        with zipfile.ZipFile(out) as zip_:
            names = zip_.namelist()
            self.assertTrue(all(name.startswith("Dewpoint/") for name in names))
            self.assertIn("Dewpoint/Device-Free-Preview.cmd", names)
            self.assertNotIn("Dewpoint/Preview.cmd", names)
            self.assertNotIn("Dewpoint/Experimental-Live-Existing-Data.cmd", names)
            self.assertNotIn("Dewpoint/Native-Transparency-Preview.cmd", names)

    def test_release_requires_real_readme_and_hash(self):
        self.readme.write_text("@VERIFIED@", encoding="utf-8")
        out, proc = self.package("placeholder.zip")
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("completed verification evidence", proc.stderr)
        self.assertFalse(out.exists())
        self.readme.write_text("Synthetic evidence only.", encoding="utf-8")
        out, proc = self.package("badhash.zip", digest="0" * 64)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("hash mismatch", proc.stderr)
        self.assertFalse(out.exists())

    def test_existing_archive_refuses_overwrite(self):
        out = self.root / "existing.zip"
        out.write_bytes(b"retain this")
        _, proc = self.package(out.name)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("overwrite", proc.stderr)
        self.assertEqual(out.read_bytes(), b"retain this")

    def test_updater_e2e_fixture_is_complete_and_isolated(self):
        # Import the source-only helper; do not build or launch an updater.
        import test_updater_e2e as harness
        root = self.root / "old-bundle"
        root.mkdir()
        harness.seed_isolated_old_bundle(root, self.exe)
        self.assertEqual((root / "dewpoint.exe").read_bytes(), self.exe.read_bytes())
        self.assertEqual((root / "SHA256.txt").read_text().split(),
                         [self.digest, "dewpoint.exe"])
        self.assertEqual({p.name for p in root.iterdir()},
                         {"dewpoint.exe", "SHA256.txt", "README.txt", "Licenses",
                          "Dewpoint.cmd", "Dewpoint-Isolated-Data.cmd",
                          "Device-Free-Preview.cmd", "Simulator.cmd", "CARTA Test.cmd"})
        index = json.loads((root / "Licenses/index.json").read_text())
        self.assertEqual(index["packages"][0]["notice_files"], ["LICENSE"])
        # Check the fixture's actual tree against the production updater's static
        # notice admission, rather than merely asserting the fixture's own list.
        policy = (PACKAGER.parent.parent / "rune-preview/src/update_root_policy.rs").read_text(encoding="utf-8")
        match = re.search(r"const STATIC_LICENSE_FILES: &\[&str\] = &\[(.*?)\];", policy, re.S)
        self.assertIsNotNone(match, "production static notice policy moved; update this contract test")
        required = set(re.findall(r'"([^"]+)"', match.group(1)))
        self.assertIn("index.json", required)
        required.update(f"{g['name']}-{g['version']}/{notice}"
                        for g in index["packages"] for notice in g["notice_files"])
        actual = {p.relative_to(root / "Licenses").as_posix()
                  for p in (root / "Licenses").rglob("*") if p.is_file()}
        self.assertEqual(actual, required)
        data = self.root / "data"
        env = harness.build_run_env(data, {"DEWPOINT_DATA_DIR": "unsafe",
                                     "DEWPOINT_AI_DIR": "unsafe", "DEWPOINT_NO_VOICE": "0",
                                     "DEWPOINT_CARTA_LOG": "unsafe", "dewpoint_data_dir": "unsafe"})
        self.assertEqual(env["DEWPOINT_DATA_DIR"], str(data))
        self.assertEqual(env["DEWPOINT_AI_DIR"], str(data / "ai"))
        for key in ["DEWPOINT_NO_API", "DEWPOINT_NO_VOICE", "DEWPOINT_NO_TRAY"]:
            self.assertEqual(env[key], "1")
        self.assertNotIn("DEWPOINT_CARTA_LOG", env)
        self.assertNotIn("dewpoint_data_dir", env)


if __name__ == "__main__":
    unittest.main()
