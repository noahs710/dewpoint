"""Run the same isolated checks locally and in Windows CI."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
PYTHON = [sys.executable, "-B"]
SUITES = {
    "core": ["-p", "dewpoint-core", "-p", "dewpoint-voice", "-p", "dewpoint-api"],
    "ai": ["--manifest-path", "crates/dewpoint-ai/Cargo.toml"],
    "installer": ["--manifest-path", "installer/Cargo.toml"],
    "rune": ["--manifest-path", "rune-preview/Cargo.toml", "--lib", "--bin", "dewpoint-rune-preview", "--timings"],
}


def check(env, suite, expected):
    def run(*args, **kwargs):
        return subprocess.run(args, cwd=ROOT, env=env, check=True, **kwargs)

    actual = run(*PYTHON, "rune-parity/release_updater.py", "--print-version",
                 stdout=subprocess.PIPE, text=True).stdout.strip()
    if expected and actual != expected:
        raise SystemExit(f"Candidate {actual} differs from release {expected}")
    print(f"Checking Dewpoint {actual} ({suite})", flush=True)
    env["DEWPOINT_BUILD_VERSION"] = actual
    if suite != "rune":
        run(*PYTHON, "-m", "unittest", "discover", "-s", "rune-parity", "-p", "test_*.py")
    for name, targets in SUITES.items():
        if suite == "quick" or (suite != "all" and (suite == "rune") != (name == "rune")):
            continue
        started = time.monotonic()
        log = f"work/ci-diagnostics/{name}-tests.log"
        run(*PYTHON, "rune-parity/cargo_ci_log.py", "--log", log, "--",
            "test", "--locked", *targets, "--", "--test-threads=4")
        print(f"{name} passed in {time.monotonic() - started:.1f}s. Log in {log}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=("all", "quick", "core", "rune"), nargs="?", default="all")
    parser.add_argument("--release-version")
    args = parser.parse_args()
    env = os.environ.copy()
    for key in ("DABAI_DATA_DIR", "DEWPOINT_CARTA_LOG", "DEWPOINT_UPDATE_E2E"):
        env.pop(key, None)
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target"))
    env.setdefault("RUSTUP_TOOLCHAIN", "1.98.1")
    env.setdefault("CARGO_INCREMENTAL", "0")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "line-tables-only")
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "line-tables-only")
    with tempfile.TemporaryDirectory(prefix="dewpoint-check-") as data:
        env.update(DEWPOINT_ENABLE_SIMULATOR="1", DEWPOINT_NO_VOICE="1",
                   DEWPOINT_DATA_DIR=data, DEWPOINT_AI_DIR=str(Path(data) / "ai"),
                   PYTHONIOENCODING="utf-8", PYTHONDONTWRITEBYTECODE="1")
        check(env, args.suite, args.release_version)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as exc:
        raise SystemExit(exc.returncode) from exc
