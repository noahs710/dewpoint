"""Prepare the exact Pocket resident worker source, without downloading or running it.

The input is the pinned upstream archive. The output must not exist; source,
lock, license and the patched entrypoint are verified before it is published.
This is a source provenance gate, not authorization to distribute a helper.
"""
import argparse
import hashlib
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import tempfile
import zipfile

RECIPE = Path(__file__).resolve().parent / "pocket-resident"
REVISION = "5d508edee5daec438dbbed2c5714b55aaa49f751"
ROOT_NAME = f"pocket-tts-{REVISION}"
ARCHIVE_SHA = "6aec0f764fad90d8395f0424b36a05d03b11bc1c9f0cb563e217728d788dc160"
LOCK_SHA = "16295a615881e58b85bf9f4fc0ab7366ac9aeae89cbbdc2737d0440736c874c6"
LICENSE_SHA = "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3"
PATCH_SHA = "59691a0d24f308e933c1435689a484440b2a81f4ee9c233c3613c467c4baa632"
ORIGINAL_MAIN_SHA = "72194183968e6a5fe8ae7754e8aff31c3256b4d75970a9a1317acc4155638ccf"
PATCHED_MAIN_SHA = "1cf0d731aeebe9747b649c7cba765f0cb09294e5caa5c7b51eba3f4024b872e2"
MAX_BYTES = 4 * 1024 * 1024
MAX_MEMBERS = 256

def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

def verify(path, expected):
    if path.is_symlink() or not path.is_file() or digest(path) != expected:
        raise ValueError(f"Source pin mismatch: {path.name}")

def member_path(member):
    name = member.orig_filename
    if name != member.filename or "\x00" in name:
        raise ValueError("Normalized or NUL archive path")
    path = PurePosixPath(name)
    parts = name.rstrip("/").split("/")
    if (not parts or parts[0] != ROOT_NAME or any(
        p in ("", ".", "..") or p.endswith((" ", ".")) or
        any(c in p for c in '\\:<>|"?*') or
        p.partition(".")[0].upper() in {"CON", "PRN", "AUX", "NUL",
            *(f"COM{i}" for i in range(1, 10)), *(f"LPT{i}" for i in range(1, 10))}
        for p in parts
    ) or path.is_absolute()):
        raise ValueError("Unsafe or unexpected archive path")
    mode = member.external_attr >> 16
    kind = stat.S_IFMT(mode)
    # The one pinned upstream docs symlink is flattened to its verified payload
    # on Windows; never create a filesystem link or follow one.
    if kind == stat.S_IFLNK and parts[1:] == ["docs", "index.md"] and not member.is_dir():
        return Path(*parts[1:])
    if kind not in (0, stat.S_IFREG, stat.S_IFDIR) or (
        kind == stat.S_IFDIR and not member.is_dir()
    ) or (kind == stat.S_IFREG and member.is_dir()):
        raise ValueError("Unsupported archive member type")
    return Path(*parts[1:])

def unpack(source, stage):
    with zipfile.ZipFile(source) as archive:
        entries = archive.infolist()
        if len(entries) > MAX_MEMBERS or sum(x.file_size for x in entries) > MAX_BYTES:
            raise ValueError("Archive size exceeds source limits")
        seen = set()
        files = 0
        for member in entries:
            relative = member_path(member)
            key = str(relative).casefold()
            if key in seen:
                raise ValueError("Duplicate archive path")
            seen.add(key)
            destination = stage / relative
            if member.is_dir():
                destination.mkdir(parents=True, exist_ok=True)
            else:
                if relative == Path("."):
                    raise ValueError("Root must be a directory")
                destination.parent.mkdir(parents=True, exist_ok=True)
                if stat.S_IFMT(member.external_attr >> 16) == stat.S_IFLNK and archive.read(member) != b"../README.md":
                    raise ValueError("Unexpected docs link payload")
                with archive.open(member) as src, destination.open("xb") as dst:
                    shutil.copyfileobj(src, dst)
                files += 1
        if files != 184:
            raise ValueError(f"Unexpected archive file count: {files}")

def prepare(source, output):
    source = source.absolute()
    output = output.absolute()
    if output.exists() or output.is_symlink():
        raise ValueError("Refusing to overwrite a source directory")
    if not source.is_file() or source.stat().st_size > MAX_BYTES:
        raise ValueError("Missing or oversized source archive")
    verify(source, ARCHIVE_SHA)
    patch = RECIPE / "resident-worker-main.patch"
    verify(patch, PATCH_SHA)
    verify(RECIPE / "Cargo.lock", LOCK_SHA)
    verify(RECIPE / "LICENSE", LICENSE_SHA)
    output.parent.mkdir(parents=True, exist_ok=True)
    # A sibling staging directory gives an atomic rename without touching an existing tree.
    with tempfile.TemporaryDirectory(prefix="pocket-source-", dir=output.parent) as temp:
        stage = Path(temp) / "source"
        stage.mkdir()
        unpack(source, stage)
        lock = stage / "rust/Cargo.lock"
        main = stage / "rust/src/main.rs"
        verify(lock, LOCK_SHA)
        verify(stage / "LICENSE", LICENSE_SHA)
        verify(main, ORIGINAL_MAIN_SHA)
        # Do not discover the surrounding Dewpoint repository or inherit Git index overrides.
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env["GIT_CEILING_DIRECTORIES"] = str(stage.parent)
        for options in (["--check"], []):
            subprocess.run(["git", "-c", "core.whitespace=cr-at-eol", "apply", "--no-index", *options, str(patch)],
                           cwd=stage, env=env, check=True)
        verify(main, PATCHED_MAIN_SHA)
        verify(lock, LOCK_SHA)
        verify(stage / "LICENSE", LICENSE_SHA)
        if output.exists() or output.is_symlink():
            raise ValueError("Output appeared during preparation")
        stage.rename(output)
    return output

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        out = prepare(args.archive, args.output)
    except (ValueError, OSError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Pocket source preparation failed: {error}") from error
    print(f"Verified Pocket {REVISION} source and pinned patch at {out}")
    print("No binary built, no runtime/model downloaded, no device accessed.")

if __name__ == "__main__":
    main()
