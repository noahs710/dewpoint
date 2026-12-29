"""Print the approved release version or nothing for a non-release push."""
import re
import subprocess
import sys
import tomllib

from release_updater import version_key


def git(*args):
    return subprocess.check_output(["git", *args])


def marker(commit):
    entry = git("ls-tree", commit, "--", "VERSION")
    if not entry:
        return None
    if not entry.startswith(b"100644 blob "):
        raise ValueError("expected a regular VERSION file")
    raw = git("show", f"{commit}:VERSION").decode("ascii")
    value = raw.removesuffix("\r\n") if raw.endswith("\r\n") else raw.removesuffix("\n")
    version_key(value)
    return value


def release_for_push(before):
    if not re.fullmatch("[0-9a-f]{40}", before):
        raise ValueError("expected the push's previous commit SHA")
    current = marker("HEAD")
    if current is None:
        raise ValueError("VERSION was removed")
    if before == "0" * 40:
        return None
    previous = marker(before)
    if previous is None or previous == current:
        return None
    if version_key(current) <= version_key(previous):
        raise ValueError(f"{current} must advance {previous}")
    for path in ("rune-preview/Cargo.toml", "installer/Cargo.toml"):
        package = tomllib.loads(git("show", f"HEAD:{path}").decode("utf-8"))["package"]
        if package["version"] != current:
            raise ValueError(f"{current} does not match {path}")
    return current


if __name__ == "__main__":
    try:
        if len(sys.argv) != 2:
            raise ValueError("supply the commit before this push")
        version = release_for_push(sys.argv[1])
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError, SystemExit) as exc:
        raise SystemExit(f"VERSION check failed: {exc}") from exc
    if version:
        print(version)
