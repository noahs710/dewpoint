"""Check release decisions against actual pushes in an isolated Git history."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

GATE = Path(__file__).with_name("release_gate.py").resolve()


class ReleaseGateTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Path(directory.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "tests@example.invalid")
        self.git("config", "user.name", "Release tests")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "core.autocrlf", "false")
        self.git("config", "core.hooksPath", str(self.repo / "no-hooks"))
        for folder in ("rune-preview", "installer"):
            (self.repo / folder).mkdir()
        self.candidate("1.5.0")
        self.initial = self.commit()
        self.baseline = self.commit("1.4.1\n")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, text=True).strip()

    def candidate(self, version):
        for folder in ("rune-preview", "installer"):
            (self.repo / folder / "Cargo.toml").write_text(
                f'[package]\nversion = "{version}"\n', encoding="utf-8"
            )

    def commit(self, version=None):
        if version is not None:
            (self.repo / "VERSION").write_bytes(version.encode())
        self.git("add", "installer", "rune-preview")
        if (self.repo / "VERSION").exists():
            self.git("add", "VERSION")
        self.git("commit", "-qm", "fixture", "--allow-empty")
        return self.git("rev-parse", "HEAD")

    def gate(self, before, expected="", error=False):
        result = subprocess.run(
            [sys.executable, "-B", str(GATE), before], cwd=self.repo,
            text=True, capture_output=True
        )
        self.assertEqual(result.returncode == 0, not error, result.stderr)
        self.assertEqual(result.stdout.strip(), expected)
        if error:
            self.assertIn("VERSION", result.stderr)

    def test_introduction_and_branch_creation_never_release(self):
        self.gate(self.initial)
        self.gate("0" * 40)

    def test_manifest_only_and_line_ending_changes_never_release(self):
        self.candidate("1.6.0")
        self.commit()
        self.gate(self.baseline)
        self.commit("1.4.1\r\n")
        self.gate(self.baseline)

    def test_complete_push_compares_against_before_even_with_later_commits(self):
        self.commit("1.5.0\n")
        self.commit()
        self.gate(self.baseline, "1.5.0")

    def test_numeric_revision_and_revert(self):
        self.candidate("1.5.0-r10")
        before = self.commit("1.5.0-r2\n")
        self.commit("1.5.0-r10\n")
        self.gate(before, "1.5.0-r10")
        self.commit("1.5.0-r2\n")
        self.gate(before)

    def test_refuse_missing_malformed_older_or_mismatched_version(self):
        for bad in ("1.4.0", "1.4.2", "1.5.0\n\n", "1.5.0 \n", "v1.5.0", "1.5.0\nother", "1.5.0-r0", ""):
            with self.subTest(bad=bad):
                self.commit(bad)
                self.gate(self.baseline, error=True)
        self.git("rm", "-q", "VERSION")
        self.commit()
        self.gate(self.baseline, error=True)

    def test_refuse_bad_or_unavailable_push_base(self):
        for before in ("", "HEAD~1", "f" * 40):
            self.gate(before, error=True)

    def test_different_installer_version_blocks_bump(self):
        (self.repo / "installer/Cargo.toml").write_text('[package]\nversion = "1.4.1"\n')
        self.commit("1.5.0")
        self.gate(self.baseline, error=True)


if __name__ == "__main__":
    unittest.main()
