"""Build a pinned Pocket resident helper offline on Windows x64, without running it.

This is a compile/provenance gate, NOT a license review, runtime validation,
signature, or permission to publish. Source inputs and earlier builds are never
modified. A new candidate must be explicitly marked as such, or match a caller's
independently trusted SHA-256. Build work is retained separately for review.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import tempfile
import tarfile
import tomllib

import prepare_resident_pocket as prep

TARGET = "x86_64-pc-windows-msvc"
TOOLCHAIN = "1.98.1-x86_64-pc-windows-msvc"
RUST_COMMIT = "48a229ceaefd4985c50990b14116b6d856af0985"
CARGO_COMMIT = "797e8a9bca276c1c9f9f738d2a20f484fa4eea9d"
LLVM = "22.1.8"
CMAKE = "4.4.3"
PREPARED_TREE_SHA = "5db03f950fa5da0b17a72caddeed6484878a481dc96403c2a3b52c5b055fbd30"
MANIFEST_SHA = "6e1ac3f47aef40bd8b0c96452c2b7868f5b126b4fb3a111bc178c52983384a72"
PRIVATE_TREE_SHA = "42b6024456a8f9f64a1ee5dbb2a5329966cdc121483225b5a6fe3ffe4f14b050"
PRIVATE_MANIFEST_SHA = "45ecfb3b7ac3927426d24da43d256adcf514e4ef4f13442fff343267a3d6058d"
WORKSPACE_APPEND = b"\n[workspace]\n"
PTTS_REV = "7efa26973f81bba42cf2ace8da2c1eb9b605d54d"
PTTS_SOURCE = f"git+https://github.com/gabrieldemarmiesse/xn-ptts?rev={PTTS_REV}#{PTTS_REV}"
XN_CHECKSUM = "bec55897173439907dd60c759df3d4793aa73af979336cf7f6f999532812d59f"
HELPER = "pocket-tts-resident.exe"
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)


def valid_sha(value):
    if not re.fullmatch(r"[a-fA-F0-9]{64}", value):
        raise ValueError("Expected exactly one SHA-256 digest")
    return value.lower()


def path_is_link(path):
    info = path.lstat()
    return stat.S_ISLNK(info.st_mode) or bool(getattr(info, "st_file_attributes", 0) & REPARSE)


def check_regular(path):
    if path_is_link(path) or not path.is_file():
        raise ValueError(f"Not an ordinary file: {path.name}")


def verify_directory(path):
    if path_is_link(path) or not path.is_dir():
        raise ValueError(f"Not an ordinary directory: {path.name}")


def tree_fingerprint(root):
    """Hash all pinned source paths, lengths and bytes; reject linked or extra files."""
    verify_directory(root)
    rows = []
    size = 0
    folded = set()
    for base, dirs, files in os.walk(root, followlinks=False):
        base = Path(base)
        for name in dirs:
            verify_directory(base / name)
        for name in files:
            path = base / name
            check_regular(path)
            rel = path.relative_to(root).as_posix()
            if rel.casefold() in folded:
                raise ValueError("Case-insensitive duplicate source member")
            folded.add(rel.casefold())
            length = path.stat().st_size
            size += length
            if size > prep.MAX_BYTES or len(rows) >= prep.MAX_MEMBERS:
                raise ValueError("Prepared tree exceeds source size/count limit")
            rows.append((rel, length, prep.digest(path)))
    payload = json.dumps(sorted(rows), ensure_ascii=True, separators=(",", ":")).encode("ascii")
    return len(rows), hashlib.sha256(payload).hexdigest()


def verify_source(root):
    count, tree_sha = tree_fingerprint(root)
    if count != 184 or tree_sha != PREPARED_TREE_SHA:
        raise ValueError("Prepared Pocket source tree does not match exact recipe")
    prep.verify(root / "rust/Cargo.lock", prep.LOCK_SHA)
    prep.verify(root / "rust/Cargo.toml", MANIFEST_SHA)
    prep.verify(root / "rust/src/main.rs", prep.PATCHED_MAIN_SHA)
    prep.verify(root / "LICENSE", prep.LICENSE_SHA)
    return tree_sha


def load_lock(path):
    prep.verify(path, prep.LOCK_SHA)
    packages = tomllib.loads(path.read_text(encoding="utf-8"))["package"]
    keys = {(p["name"], p["version"], p.get("source")): p for p in packages}
    if len(keys) != len(packages):
        raise ValueError("Duplicate lock package identity")
    ptts = keys.get(("ptts", "0.4.0-rc.3", PTTS_SOURCE))
    xn = [p for p in packages if p["name"] == "xn" and p["version"] == "0.2.12"]
    if ptts is None or len(xn) != 1 or xn[0].get("checksum") != XN_CHECKSUM:
        raise ValueError("Required model-runtime dependency pins missing")
    return keys


def check_version_output(rust, cargo, cmake):
    def fields(output):
        return dict(line.split(": ", 1) for line in output.splitlines() if ": " in line)
    rust_fields, cargo_fields = fields(rust), fields(cargo)
    expected_rust = {"release": "1.98.1", "commit-hash": RUST_COMMIT, "host": TARGET, "LLVM version": LLVM}
    expected_cargo = {"release": "1.98.1", "commit-hash": CARGO_COMMIT, "host": TARGET}
    if any(rust_fields.get(k) != v for k, v in expected_rust.items()):
        raise ValueError("Unexpected Rust host/compiler/LLVM version")
    if any(cargo_fields.get(k) != v for k, v in expected_cargo.items()):
        raise ValueError("Unexpected Cargo host/version")
    if not cmake.splitlines() or cmake.splitlines()[0] != f"cmake version {CMAKE}":
        raise ValueError("Unexpected CMake version")
    return {"rustc": rust.strip(), "cargo": cargo.strip(), "cmake": cmake.strip()}


def isolated_env():
    # Do not inherit a target location, wrappers, profile overrides, foreign
    # toolchain flags, or Git environment from a parallel app build.
    prefixes = ("CARGO_", "RUST", "GIT_", "CMAKE_", "PKG_CONFIG", "VCPKG", "OPENSSL")
    individual = {"CC", "CXX", "AR", "LD", "CFLAGS", "CXXFLAGS", "CL", "_CL_", "LINK", "_LINK_"}
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(prefixes) and k.upper() not in individual}
    env.update({"CARGO_NET_OFFLINE": "true", "CARGO_BUILD_JOBS": "2", "CARGO_TERM_COLOR": "never",
                "RUSTFLAGS": "-C target-cpu=x86-64-v3"})
    return env


def reject_cargo_config(cwd, env):
    # Unreviewed Cargo config can redirect registries, compiler wrappers, target
    # features or output paths even with a locked offline build. Refuse instead
    # of mutating a user's configuration; a clean build host can run this gate.
    home = Path(env.get("USERPROFILE", str(Path.home()))) / ".cargo"
    locations = [home, *(ancestor / ".cargo" for ancestor in (cwd, *cwd.parents))]
    for loc in locations:
        for filename in ("config", "config.toml"):
            if (loc / filename).exists() or (loc / filename).is_symlink():
                raise ValueError(f"Unreviewed Cargo configuration: {loc / filename}")


def toolchain_receipt(cwd, env):
    def version(args):
        return subprocess.check_output(args, cwd=cwd, env=env, text=True, encoding="utf-8", errors="strict")
    return check_version_output(version(["rustup", "run", TOOLCHAIN, "rustc", "-Vv"]),
                                version(["rustup", "run", TOOLCHAIN, "cargo", "-Vv"]),
                                version(["cmake", "--version"]))


def inspect_pe(path):
    check_regular(path)
    with path.open("rb") as f:
        dos = f.read(64)
        if len(dos) != 64 or dos[:2] != b"MZ":
            raise ValueError("Helper is not a PE executable")
        pe_offset = struct.unpack_from("<I", dos, 0x3c)[0]
        if pe_offset < 64 or pe_offset > path.stat().st_size - 24:
            raise ValueError("Invalid PE offset")
        f.seek(pe_offset)
        hdr = f.read(24)
        if hdr[:4] != b"PE\0\0":
            raise ValueError("Missing PE signature")
        machine, size_opt, characteristics = struct.unpack_from("<H", hdr, 4)[0], struct.unpack_from("<H", hdr, 20)[0], struct.unpack_from("<H", hdr, 22)[0]
        optional = f.read(size_opt)
        if len(optional) != size_opt or size_opt < 70:
            raise ValueError("Truncated PE optional header")
        magic = struct.unpack_from("<H", optional, 0)[0]
        subsystem = struct.unpack_from("<H", optional, 68)[0]
        # Standard-input protocol requires a console executable, not a DLL.
        if machine != 0x8664 or magic != 0x20b or subsystem != 3 or not characteristics & 2 or characteristics & 0x2000:
            raise ValueError("Expected Windows x64 console PE executable, not DLL/GUI")
    return {"machine": "AMD64", "subsystem": "console", "pe32_plus": True}


def cached_registry_package(package, locked):
    """Verify the unpacked source Cargo will compile against its locked .crate."""
    root = Path(package["manifest_path"]).parent
    verify_directory(root)
    if root.name != f"{package['name']}-{package['version']}" or root.parent.parent.name != "src":
        raise ValueError("Unexpected registry package cache layout")
    archive = root.parent.parent.parent / "cache" / root.parent.name / (root.name + ".crate")
    check_regular(archive)
    checksum = locked.get("checksum")
    if not checksum or prep.digest(archive) != checksum:
        raise ValueError(f"Registry archive checksum mismatch: {root.name}")
    expected = set()
    with tarfile.open(archive, "r|gz") as tar:
        for member in tar:
            parts = member.name.rstrip("/").split("/")
            if not parts or parts[0] != root.name or any(part in ("", ".", "..") or any(c in part for c in "\\:") for part in parts):
                raise ValueError(f"Unsafe registry archive path: {root.name}")
            path = root.joinpath(*parts[1:])
            if member.isdir():
                verify_directory(path)
                continue
            if not member.isfile() or len(parts) < 2:
                raise ValueError(f"Unexpected registry archive member: {root.name}")
            relative = "/".join(parts[1:])
            if relative.casefold() in expected:
                raise ValueError("Case-insensitive duplicate registry archive member")
            expected.add(relative.casefold())
            check_regular(path)
            with tar.extractfile(member) as data:
                expected_sha = hashlib.file_digest(data, "sha256").hexdigest()
            if path.stat().st_size != member.size or prep.digest(path) != expected_sha:
                raise ValueError(f"Unpacked dependency source differs from lock archive: {root.name}/{relative}")
    actual = set()
    for base, dirs, files in os.walk(root, followlinks=False):
        base = Path(base)
        for name in dirs:
            verify_directory(base / name)
        for name in files:
            path = base / name
            check_regular(path)
            rel = path.relative_to(root).as_posix().casefold()
            if rel != ".cargo-ok":
                if rel in actual:
                    raise ValueError("Case-insensitive duplicate unpacked dependency member")
                actual.add(rel)
    if actual != expected - {".cargo-ok"}:
        raise ValueError(f"Unpacked dependency has extra/missing files: {root.name}")


def verify_git_tree(cwd, env, revision=PTTS_REV):
    """Hash every tracked blob rather than trusting a mutable Git index/stat cache."""
    git_env = dict(env, GIT_OPTIONAL_LOCKS="0")
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=cwd, env=git_env)
    top = Path(git("rev-parse", "--show-toplevel").decode("utf-8").strip()).resolve()
    cwd = top  # full-tree paths and check-attr must share the repository root
    if git("rev-parse", "HEAD").decode("ascii").strip() != revision:
        raise ValueError("Pinned ptts checkout commit mismatch")
    dirty = git("status", "--porcelain", "--untracked-files=all", "--ignored=matching").decode("utf-8").strip()
    if any(line != "?? .cargo-ok" for line in dirty.splitlines()):
        raise ValueError("Pinned ptts checkout is not clean")
    count = normalized = links = 0
    entries = git("ls-tree", "-rz", "--full-tree", revision).rstrip(b"\0").split(b"\0")
    for entry in entries:
        header, name = entry.split(b"\t", 1)
        mode, kind, oid = header.decode("ascii").split()
        rel = name.decode("utf-8")
        parts = rel.split("/")
        if kind != "blob" or mode not in ("100644", "100755", "120000") or any(part in ("", ".", "..") or any(c in part for c in "\\:") for part in parts):
            raise ValueError("Unsupported pinned Git tree entry")
        path = top.joinpath(*parts)
        if mode == "120000" and path.is_symlink():
            link = os.readlink(path).replace("\\", "/")
            if Path(link).is_absolute() or not path.resolve().is_relative_to(top):
                raise ValueError("Pinned Git source link escapes checkout")
            blob = link.encode("utf-8")
            links += 1
        else:
            check_regular(path)
            blob = path.read_bytes()
            if mode == "120000":
                links += 1  # Windows can flatten a tracked symlink payload.
        def object_hash(data):
            return hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()
        if object_hash(blob) != oid:
            # One upstream Android wrapper explicitly requests CRLF; accept only
            # the Git-tree-declared transform, not arbitrary working-copy edits.
            attr = git("check-attr", "--source=" + revision, "eol", "--", rel).decode("utf-8").strip()
            if mode == "120000" or not attr.endswith(": eol: crlf") or object_hash(blob.replace(b"\r\n", b"\n")) != oid:
                raise ValueError(f"Pinned Git checkout blob mismatch: {rel}")
            normalized += 1
        count += 1
    return {"tracked_blobs": count, "declared_crlf_normalizations": normalized, "tracked_symlinks": links}


def verify_dependency_sources(metadata, lock, root_manifest, env):
    """Do not assume a mutable Cargo cache is pristine just because --locked succeeds."""
    git_checked = {}
    registry_checked = 0
    for package in metadata["packages"]:
        source = package.get("source")
        key = (package["name"], package["version"], source)
        locked = lock.get(key)
        if locked is None:
            raise ValueError(f"Resolved dependency not in exact lock: {package['name']}")
        if source is None:
            if Path(package["manifest_path"]).resolve() != root_manifest.resolve():
                raise ValueError("Unexpected local dependency")
        elif source.startswith("registry+"):
            cached_registry_package(package, locked)
            registry_checked += 1
        elif source == PTTS_SOURCE:
            git_env = dict(env, GIT_OPTIONAL_LOCKS="0")
            cwd = Path(package["manifest_path"]).parent
            def git(*args):
                return subprocess.check_output(["git", *args], cwd=cwd, env=git_env, text=True, encoding="utf-8").strip()
            top = git("rev-parse", "--show-toplevel")
            if top not in git_checked:
                git_checked[top] = verify_git_tree(cwd, env)
        else:
            raise ValueError("Unsupported cached dependency source")
    if not git_checked:
        raise ValueError("Pinned ptts checkout not resolved")
    return {"registry_archives_and_unpacked_trees": registry_checked, "pinned_git_checkouts": len(git_checked),
            "pinned_git_blob_evidence": list(git_checked.values())}


def compiled_artifacts(log, metadata, lock, root_manifest, expected_exe):
    package_by_id = {p["id"]: p for p in metadata["packages"]}
    artifacts = set()
    executable = None
    finished = []
    warnings = 0
    with log.open(encoding="utf-8") as data:
        for line in data:
            event = json.loads(line)
            reason = event.get("reason")
            if reason == "compiler-artifact":
                ident = event["package_id"]
                artifacts.add(ident)
                if event.get("executable") is not None:
                    pkg = package_by_id.get(ident)
                    if pkg and Path(pkg["manifest_path"]).resolve() == root_manifest.resolve() and event["target"]["name"] == "pocket-tts" and "bin" in event["target"]["kind"]:
                        if executable is not None:
                            raise ValueError("Duplicate compiled resident executable")
                        executable = Path(event["executable"]).resolve()
            elif reason == "build-finished":
                finished.append(event.get("success"))
            elif reason == "compiler-message" and event.get("message", {}).get("level") == "warning":
                warnings += 1
    if finished != [True] or executable != expected_exe.resolve():
        raise ValueError("Cargo did not report exactly one successful expected resident binary")
    rows = []
    for ident in sorted(artifacts):
        p = package_by_id.get(ident)
        if p is None:
            raise ValueError("Compiled package missing from Cargo metadata")
        key = (p["name"], p["version"], p.get("source"))
        locked = lock.get(key)
        if locked is None:
            raise ValueError(f"Compiled package missing exact lock identity: {p['name']}")
        if p.get("source") is None and Path(p["manifest_path"]).resolve() != root_manifest.resolve():
            raise ValueError("Unexpected unpinned local package")
        if p.get("source", "") and p["source"].startswith("registry+") and not locked.get("checksum"):
            raise ValueError("Compiled registry package has no lock checksum")
        rows.append({"name": p["name"], "version": p["version"], "source": p.get("source"),
                     "checksum": locked.get("checksum"), "license_expression": p.get("license"),
                     "license_file_declared": bool(p.get("license_file"))})
    if not any(p["name"] == "ptts" and p["source"] == PTTS_SOURCE for p in rows):
        raise ValueError("Pinned ptts was not compiled")
    if not any(p["name"] == "xn" and p["checksum"] == XN_CHECKSUM for p in rows):
        raise ValueError("Pinned xn was not compiled")
    return sorted(rows, key=lambda row: (row["name"], row["version"], row["source"] or "")), warnings


def warning_evidence(stderr, structured_count):
    """Cargo rendering can send diagnostics to stderr instead of JSON."""
    individual = 0
    summaries = 0
    for line in stderr.read_text(encoding="utf-8", errors="replace").splitlines():
        if not re.match(r"^warning(?:\[[^]]+\])?:", line):
            continue
        summary = re.search(r" generated (\d+) warnings?(?:\s|$)", line)
        if summary:
            summaries += int(summary[1])
        elif re.search(r" generated 1 warning(?:\s|$)", line):
            summaries += 1
        else:
            individual += 1
    # Diagnostics can appear in multiple forms. Preserve the independent counts
    # rather than adding duplicates or treating one missing stream as zero.
    return {"structured_warning_messages": structured_count, "stderr_warning_diagnostics": individual,
            "stderr_warning_summary_total": summaries,
            "observed_warning_lower_bound": max(structured_count, individual, summaries),
            "stderr_sha256": prep.digest(stderr)}


def native_toolchain_receipt(target):
    """Capture MSVC actually observed by the native CMake sub-build, not PATH guesses."""
    records = []
    for cache in sorted(target.rglob("CMakeCache.txt")):
        check_regular(cache)
        values = {}
        for line in cache.read_text(encoding="utf-8-sig").splitlines():
            match = re.match(r"(CMAKE_[A-Z0-9_]+):[^=]+=(.*)", line)
            if match:
                values[match[1]] = match[2]
        compilers = []
        for source in sorted(cache.parent.rglob("CMakeCXXCompiler.cmake")):
            check_regular(source)
            content = source.read_text(encoding="utf-8-sig")
            ident = re.search(r'set\(CMAKE_CXX_COMPILER_ID "([^"\r\n]+)"\)', content)
            version = re.search(r'set\(CMAKE_CXX_COMPILER_VERSION "([^"\r\n]+)"\)', content)
            if ident and version:
                compilers.append({"id": ident[1], "version": version[1], "configuration_sha256": prep.digest(source)})
        linker = values.get("CMAKE_LINKER", "").replace("\\", "/")
        linker_version = re.search(r"/MSVC/([^/]+)/", linker, re.I)
        records.append({"cache": cache.relative_to(target).as_posix(), "cache_sha256": prep.digest(cache),
                        "generator": values.get("CMAKE_GENERATOR"), "platform": values.get("CMAKE_GENERATOR_PLATFORM"),
                        "toolset": values.get("CMAKE_GENERATOR_TOOLSET"), "msvc_linker_tool_directory_version": linker_version[1] if linker_version else None,
                        "windows_sdk": values.get("CMAKE_VS_WINDOWS_TARGET_PLATFORM_VERSION"), "cxx_compilers": compilers})
    if not any(compiler["id"] == "MSVC" for record in records for compiler in record["cxx_compilers"]):
        raise ValueError("No verified native MSVC CMake compiler evidence in fresh build")
    return records


def admit_hash(actual, expected, candidate_only):
    if candidate_only == (expected is not None):
        raise ValueError("Choose candidate-only OR an independently trusted expected SHA-256")
    if expected is not None and actual != valid_sha(expected):
        raise ValueError(f"Compiled helper SHA-256 mismatch: expected {expected.lower()}, observed {actual}")
    return "candidate_only" if candidate_only else "expected_hash_matched"


def new_location(path):
    absolute = path.absolute()
    if absolute.exists() or absolute.is_symlink():
        raise ValueError(f"Refusing to overwrite {absolute}")
    verify_directory(absolute.parent)
    # Disallow redirecting a supposedly private fresh path via a junction.
    for parent in absolute.parents:
        if path_is_link(parent):
            raise ValueError("Output/build parent contains a link or junction")
    return absolute.resolve()


def build(archive, source, build_dir, output, expected, candidate_only):
    if os.name != "nt":
        raise ValueError("This helper is restricted to Windows x64")
    if candidate_only == (expected is not None):
        raise ValueError("Choose candidate-only OR an independently trusted expected SHA-256")
    if expected is not None:
        expected = valid_sha(expected)
    script_sha = prep.digest(Path(__file__).resolve())
    build_dir, output = new_location(build_dir), new_location(output)
    if build_dir == output or build_dir in output.parents or output in build_dir.parents:
        raise ValueError("Build and output must be separate fresh directories")
    env = isolated_env()
    reject_cargo_config(build_dir, env)
    build_dir.mkdir()
    stage = build_dir / "source"
    if archive is not None:
        prep.prepare(archive, stage)
    else:
        verify_source(source)
        shutil.copytree(source, stage)
    source_sha = verify_source(stage)
    # Always establish a private workspace root, even when a caller put the
    # output under the Dewpoint repo; lock remains unchanged.
    manifest = stage / "rust/Cargo.toml"
    manifest.write_bytes(manifest.read_bytes() + WORKSPACE_APPEND)
    manifest_sha = prep.digest(manifest)
    if manifest_sha != PRIVATE_MANIFEST_SHA or tree_fingerprint(stage) != (184, PRIVATE_TREE_SHA):
        raise ValueError("Private workspace source differs from pinned compile tree")
    lockfile = stage / "rust/Cargo.lock"
    locked = load_lock(lockfile)
    tools = toolchain_receipt(stage / "rust", env)
    command_base = ["rustup", "run", TOOLCHAIN, "cargo"]
    metadata_cmd = command_base + ["metadata", "--format-version", "1", "--locked", "--offline",
                                    "--filter-platform", TARGET, "--manifest-path", str(manifest)]
    metadata_output = subprocess.check_output(metadata_cmd, cwd=stage / "rust", env=env)
    (build_dir / "cargo-metadata.json").write_bytes(metadata_output)
    metadata = json.loads(metadata_output)
    dependencies = verify_dependency_sources(metadata, locked, manifest, env)
    target = build_dir / "target"
    # Explicit target path; environment cannot redirect this build into an existing cache.
    cmd = command_base + ["build", "--release", "--locked", "--offline", "--target", TARGET,
                          "--target-dir", str(target), "--manifest-path", str(manifest),
                          "--bin", "pocket-tts", "--message-format=json"]
    log, stderr = build_dir / "cargo-build.jsonl", build_dir / "cargo-stderr.txt"
    print(f"Compiling pinned Pocket source with 2 jobs; logs: {build_dir}", flush=True)
    with log.open("xb") as stdout, stderr.open("xb") as errors:
        subprocess.run(cmd, cwd=stage / "rust", env=env, stdout=stdout, stderr=errors, check=True)
    exe = target / TARGET / "release/pocket-tts.exe"
    pe = inspect_pe(exe)
    native_tools = native_toolchain_receipt(target)
    packages, warnings = compiled_artifacts(log, metadata, locked, manifest, exe)
    warning_receipt = warning_evidence(stderr, warnings)
    if verify_dependency_sources(metadata, locked, manifest, env) != dependencies:
        raise ValueError("Dependency cache changed during build")
    prep.verify(lockfile, prep.LOCK_SHA)
    prep.verify(manifest, manifest_sha)
    prep.verify(stage / "rust/src/main.rs", prep.PATCHED_MAIN_SHA)
    prep.verify(stage / "LICENSE", prep.LICENSE_SHA)
    if tree_fingerprint(stage) != (184, PRIVATE_TREE_SHA):
        raise ValueError("Private workspace source changed during compilation")
    actual = prep.digest(exe)
    hash_admission = admit_hash(actual, expected, candidate_only)
    receipt = {"schema": 1, "status": "compiled_unqualified_for_distribution", "hash_admission": hash_admission,
               "upstream_revision": prep.REVISION, "archive_sha256": prep.ARCHIVE_SHA,
               "source_tree_sha256": source_sha, "patch_sha256": prep.PATCH_SHA,
               "cargo_lock_sha256": prep.LOCK_SHA, "upstream_manifest_sha256": MANIFEST_SHA,
               "isolated_manifest_sha256": manifest_sha, "isolated_source_tree_sha256": PRIVATE_TREE_SHA,
               "compile_gate_script_sha256": script_sha, "license_sha256": prep.LICENSE_SHA,
               "target": TARGET, "rustflags": env["RUSTFLAGS"], "jobs": 2, "offline": True,
               "fresh_target": True, "toolchain": tools, "native_cmake_toolchains": native_tools, "helper": HELPER, "helper_sha256": actual,
               "expected_helper_sha256": expected, "helper_bytes": exe.stat().st_size, "pe": pe,
               "compiled_package_count": len(packages), "dependency_source_verification": dependencies,
               "cargo_build_log_sha256": prep.digest(log),
               "compiler_warning_lower_bound": warning_receipt["observed_warning_lower_bound"],
               "warning_evidence": warning_receipt, "runtime_executed": False, "model_loaded": False,
               "audio_produced": False, "notices_qualified": False, "public_distribution_authorized": False}
    # Publish only after all validations; a mismatch leaves logs in build-dir,
    # never a plausible-looking helper in the intended output directory.
    with tempfile.TemporaryDirectory(prefix="pocket-helper-", dir=output.parent) as temp:
        ready = Path(temp) / "ready"
        ready.mkdir()
        shutil.copyfile(exe, ready / HELPER)
        prep.verify(ready / HELPER, actual)
        (ready / "compiled-packages.json").write_text(json.dumps(packages, indent=2) + "\n", encoding="utf-8")
        receipt["compiled_packages_sha256"] = prep.digest(ready / "compiled-packages.json")
        (ready / "build-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        if output.exists() or output.is_symlink():
            raise ValueError("Output appeared during build; refusing to overwrite")
        ready.rename(output)
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--archive", type=Path, help="Exact pinned upstream source ZIP")
    source.add_argument("--source", type=Path, help="Exact fully verified prepared source tree")
    parser.add_argument("--build-dir", type=Path, required=True, help="Fresh short private directory for source, target and evidence")
    parser.add_argument("--output", type=Path, required=True, help="Fresh helper + receipt directory")
    expected = parser.add_mutually_exclusive_group(required=True)
    expected.add_argument("--expected-sha256", help="Independently trusted exact binary hash")
    expected.add_argument("--candidate-only", action="store_true", help="Produce explicitly unqualified new candidate hash")
    args = parser.parse_args()
    try:
        receipt = build(args.archive, args.source, args.build_dir, args.output, args.expected_sha256, args.candidate_only)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Pocket resident compile gate failed: {error}") from error
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    main()
