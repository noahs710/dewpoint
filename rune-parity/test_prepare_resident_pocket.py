from pathlib import Path
import stat
import tempfile
import unittest
import zipfile

import prepare_resident_pocket as p

class PocketSourceTest(unittest.TestCase):
    def test_recipe_files_match_pins(self):
        p.verify(p.RECIPE / "Cargo.lock", p.LOCK_SHA)
        p.verify(p.RECIPE / "LICENSE", p.LICENSE_SHA)
        p.verify(p.RECIPE / "resident-worker-main.patch", p.PATCH_SHA)

    def member(self, suffix, mode=stat.S_IFREG | 0o644):
        info = zipfile.ZipInfo(p.ROOT_NAME + "/" + suffix)
        info.external_attr = mode << 16
        return info

    def test_member_paths_and_links(self):
        self.assertEqual(p.member_path(self.member("rust/src/main.rs")),
                         Path("rust/src/main.rs"))
        for suffix in ("../escape", "rust/../../escape", "rust/C:escape",
                       "bad\\path", "rust/foo.", "rust/foo "):
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                p.member_path(self.member(suffix))
        with self.assertRaises(ValueError):
            p.member_path(self.member("rust/link", stat.S_IFLNK | 0o777))
        self.assertEqual(p.member_path(self.member("docs/index.md", stat.S_IFLNK | 0o777)),
                         Path("docs/index.md"))

    def test_changed_archive_never_creates_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            archive = root / "bad.zip"
            archive.write_bytes(b"not the pinned archive")
            output = root / "output"
            with self.assertRaisesRegex(ValueError, "pin mismatch"):
                p.prepare(archive, output)
            self.assertFalse(output.exists())
            output.mkdir()
            sentinel = output / "keep"
            sentinel.write_bytes(b"keep")
            with self.assertRaisesRegex(ValueError, "overwrite"):
                p.prepare(archive, output)
            self.assertEqual(sentinel.read_bytes(), b"keep")

    def test_unpack_rejects_unexpected_link_payload_and_collision(self):
        for case, expected in (("link", "link payload"), ("collision", "Duplicate")):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                output = root / "stage"
                output.mkdir()
                archive = root / "input.zip"
                with zipfile.ZipFile(archive, "w") as file:
                    if case == "link":
                        file.writestr(self.member("docs/index.md", stat.S_IFLNK | 0o777), "../../secret")
                    else:
                        file.writestr(self.member("rust/main.rs"), "a")
                        file.writestr(self.member("Rust/MAIN.rs"), "b")
                with self.assertRaisesRegex(ValueError, expected):
                    p.unpack(archive, output)

if __name__ == "__main__":
    unittest.main()
