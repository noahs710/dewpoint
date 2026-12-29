"""Device-free tests for the resident helper compile/provenance gate."""
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import build_resident_pocket as build


class ResidentBuildTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_source_fingerprint_detects_changes_and_extras(self):
        f = self.root / "Cargo.toml"
        f.write_bytes(b"fixture")
        count, expected = build.tree_fingerprint(self.root)
        self.assertEqual(count, 1)
        f.write_bytes(b"changed")
        self.assertNotEqual(build.tree_fingerprint(self.root)[1], expected)
        f.write_bytes(b"fixture")
        (self.root / "extra.rs").write_bytes(b"unexpected")
        self.assertNotEqual(build.tree_fingerprint(self.root), (count, expected))
        with self.assertRaisesRegex(ValueError, "exact recipe"):
            build.verify_source(self.root)

    def test_pinned_versions(self):
        rust = f"release: 1.98.1\ncommit-hash: {build.RUST_COMMIT}\nhost: {build.TARGET}\nLLVM version: {build.LLVM}\n"
        cargo = f"release: 1.98.1\ncommit-hash: {build.CARGO_COMMIT}\nhost: {build.TARGET}\n"
        cmake = f"cmake version {build.CMAKE}\n"
        self.assertIn("rustc", build.check_version_output(rust, cargo, cmake))
        for bad in [(rust.replace(build.RUST_COMMIT, "wrong"), cargo, cmake),
                    (rust, cargo.replace(build.TARGET, "aarch64-pc-windows-msvc"), cmake),
                    (rust, cargo, "cmake version 0.0.0")]:
            with self.assertRaises(ValueError):
                build.check_version_output(*bad)

    def test_hash_admission_never_silently_accepts_mismatch(self):
        sha = "a" * 64
        self.assertEqual(build.admit_hash(sha, None, True), "candidate_only")
        self.assertEqual(build.admit_hash(sha, sha.upper(), False), "expected_hash_matched")
        for expected, candidate_only in [("b" * 64, False), ("a", False), (None, False), (sha, True)]:
            with self.assertRaises(ValueError):
                build.admit_hash(sha, expected, candidate_only)

    def test_pe_amd64_console_only(self):
        path = self.root / "helper.exe"
        def pe(machine=0x8664, magic=0x20b, subsystem=3, characteristics=2):
            data = bytearray(512)
            data[:2] = b"MZ"
            struct.pack_into("<I", data, 0x3c, 64)
            data[64:68] = b"PE\0\0"
            struct.pack_into("<H", data, 68, machine)
            struct.pack_into("<HH", data, 84, 240, characteristics)
            struct.pack_into("<H", data, 88, magic)
            struct.pack_into("<H", data, 88 + 68, subsystem)
            path.write_bytes(data)
        pe()
        self.assertEqual(build.inspect_pe(path)["machine"], "AMD64")
        for args in [{"machine": 0x14c}, {"magic": 0x10b}, {"subsystem": 2}, {"characteristics": 0x2002}]:
            pe(**args)
            with self.assertRaisesRegex(ValueError, "console PE"):
                build.inspect_pe(path)
        path.write_bytes(b"not a PE")
        with self.assertRaises(ValueError):
            build.inspect_pe(path)

    def test_cargo_environment_does_not_inherit_build_overrides(self):
        with patch.dict(os.environ, {"CARGO_TARGET_DIR": "old-cache", "RUSTC_WRAPPER": "wrapper", "RUSTFLAGS": "other",
                                     "CARGO_BUILD_JOBS": "16", "CMAKE_TOOLCHAIN_FILE": "other", "PATH": "normal"}, clear=True):
            env = build.isolated_env()
            self.assertNotIn("CARGO_TARGET_DIR", env)
            self.assertNotIn("RUSTC_WRAPPER", env)
            self.assertNotIn("CMAKE_TOOLCHAIN_FILE", env)
            self.assertEqual(env["RUSTFLAGS"], "-C target-cpu=x86-64-v3")
            self.assertEqual(env["CARGO_BUILD_JOBS"], "2")
            self.assertEqual(env["CARGO_NET_OFFLINE"], "true")

    def test_registry_archive_and_unpacked_bytes_must_both_match(self):
        root = self.root / "registry/src/index/fixture-1.0.0"
        root.mkdir(parents=True)
        manifest = root / "Cargo.toml"
        manifest.write_bytes(b"manifest")
        (root / ".cargo-ok").write_bytes(b"ok")
        archive_dir = self.root / "registry/cache/index"
        archive_dir.mkdir(parents=True)
        archive = archive_dir / "fixture-1.0.0.crate"
        with tarfile.open(archive, "w:gz") as tar:
            member = tarfile.TarInfo("fixture-1.0.0/Cargo.toml")
            member.size = len(b"manifest")
            tar.addfile(member, io.BytesIO(b"manifest"))
        locked = {"checksum": hashlib.sha256(archive.read_bytes()).hexdigest()}
        package = {"name": "fixture", "version": "1.0.0", "manifest_path": str(manifest)}
        build.cached_registry_package(package, locked)
        manifest.write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "differs from lock archive"):
            build.cached_registry_package(package, locked)
        manifest.write_bytes(b"manifest")
        (root / "extra.rs").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError, "extra/missing"):
            build.cached_registry_package(package, locked)
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            build.cached_registry_package(package, {"checksum": "0" * 64})

    def test_cargo_exact_executable_and_compiled_dependency_evidence(self):
        manifest = self.root / "Cargo.toml"
        exe = self.root / "pocket-tts.exe"
        log = self.root / "cargo.jsonl"
        registry = "registry+https://github.com/rust-lang/crates.io-index"
        pkgs = [{"id": "worker", "name": "pocket-tts", "version": "4.0.1", "source": None,
                 "manifest_path": str(manifest), "license": "MIT"},
                {"id": "git", "name": "ptts", "version": "0.4.0-rc.3", "source": build.PTTS_SOURCE,
                 "manifest_path": str(self.root / "dependency/Cargo.toml"), "license": "MIT"},
                {"id": "xn", "name": "xn", "version": "0.2.12", "source": registry,
                 "manifest_path": str(self.root / "xn/Cargo.toml"), "license": "MIT"}]
        lock = {(p["name"], p["version"], p["source"]): {**p, "checksum": build.XN_CHECKSUM if p["name"] == "xn" else None} for p in pkgs}
        events = [{"reason": "compiler-artifact", "package_id": "worker", "target": {"name": "pocket-tts", "kind": ["bin"]}, "executable": str(exe)},
                  {"reason": "compiler-artifact", "package_id": "git"},
                  {"reason": "compiler-artifact", "package_id": "xn"},
                  {"reason": "compiler-message", "message": {"level": "warning"}},
                  {"reason": "build-finished", "success": True}]
        def write(events):
            log.write_text("\n".join(json.dumps(event) for event in events), encoding="utf-8")
        write(events)
        rows, warnings = build.compiled_artifacts(log, {"packages": pkgs}, lock, manifest, exe)
        self.assertEqual(len(rows), 3)
        self.assertEqual(warnings, 1)
        with self.assertRaisesRegex(ValueError, "expected resident binary"):
            build.compiled_artifacts(log, {"packages": pkgs}, lock, manifest, self.root / "wrong.exe")
        write([events[0], events[2], events[-1]])
        with self.assertRaisesRegex(ValueError, "ptts was not compiled"):
            build.compiled_artifacts(log, {"packages": pkgs}, lock, manifest, exe)
        write(events[:-1])
        with self.assertRaises(ValueError):
            build.compiled_artifacts(log, {"packages": pkgs}, lock, manifest, exe)

    def test_rendered_warning_stream_does_not_disappear_from_receipt(self):
        stderr = self.root / "stderr.log"
        stderr.write_text("warning: first\nwarning: second\nwarning: `fixture` (bin) generated 2 warnings\n", encoding="utf-8")
        receipt = build.warning_evidence(stderr, 0)
        self.assertEqual(receipt["observed_warning_lower_bound"], 2)
        self.assertEqual(receipt["stderr_warning_diagnostics"], 2)
        self.assertEqual(receipt["stderr_warning_summary_total"], 2)
        self.assertEqual(build.warning_evidence(stderr, 2)["observed_warning_lower_bound"], 2)
        stderr.write_text("warning: `fixture` generated 1 warning\n", encoding="utf-8")
        self.assertEqual(build.warning_evidence(stderr, 0)["observed_warning_lower_bound"], 1)

    def test_git_index_stat_cache_cannot_hide_changed_source_blob(self):
        env = build.isolated_env()
        def git(*args):
            return subprocess.check_output(["git", "-c", "core.autocrlf=false", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", f"core.hooksPath={self.root / 'no-hooks'}", *args], cwd=self.root, env=env)
        git("init", "--quiet", "--template=")
        source = self.root / "source.rs"
        source.write_bytes(b"trusted source\n")
        (self.root / ".gitattributes").write_bytes(b"*.bat text eol=crlf\n")
        batch = self.root / "setup.bat"
        batch.write_bytes(b"echo fixture\r\n")
        nested = self.root / "sub"
        nested.mkdir()
        (nested / "lib.rs").write_bytes(b"nested fixture\n")
        git("add", ".")
        git("commit", "--quiet", "-m", "fixture")
        rev = git("rev-parse", "HEAD").decode().strip()
        verified = build.verify_git_tree(nested, env, rev)
        self.assertEqual(verified["tracked_blobs"], 4)
        self.assertEqual(verified["declared_crlf_normalizations"], 1)
        git("update-index", "--assume-unchanged", "source.rs")
        source.write_bytes(b"tampered source\n")
        self.assertEqual(git("status", "--porcelain").strip(), b"")
        with self.assertRaisesRegex(ValueError, "blob mismatch"):
            build.verify_git_tree(self.root, env, rev)

    def test_actual_native_cmake_compiler_evidence_required(self):
        with self.assertRaisesRegex(ValueError, "native MSVC"):
            build.native_toolchain_receipt(self.root)
        cache = self.root / "fixture" / "CMakeCache.txt"
        cache.parent.mkdir()
        cache.write_text("CMAKE_GENERATOR:INTERNAL=Visual Studio 18 2026\nCMAKE_LINKER:FILEPATH=C:/tools/MSVC/14.52/link.exe\n", encoding="utf-8")
        info = cache.parent / "CMakeCXXCompiler.cmake"
        info.write_text('set(CMAKE_CXX_COMPILER_ID "MSVC")\nset(CMAKE_CXX_COMPILER_VERSION "19.52")\n', encoding="utf-8")
        parsed = build.native_toolchain_receipt(self.root)
        self.assertEqual(parsed[0]["cxx_compilers"][0]["version"], "19.52")
        self.assertEqual(parsed[0]["msvc_linker_tool_directory_version"], "14.52")
        info.write_text('set(CMAKE_CXX_COMPILER_ID "GNU")\nset(CMAKE_CXX_COMPILER_VERSION "1.0")\n', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "native MSVC"):
            build.native_toolchain_receipt(self.root)

    def test_new_location_never_overwrites(self):
        self.assertEqual(build.new_location(self.root / "new"), (self.root / "new").resolve())
        (self.root / "existing").mkdir()
        with self.assertRaisesRegex(ValueError, "Refusing to overwrite"):
            build.new_location(self.root / "existing")


if __name__ == "__main__":
    unittest.main()
