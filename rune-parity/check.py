"""Run the same isolated checks locally and in Windows CI."""
import argparse
import json
import os
from pathlib import Path
from voice_intent_eval import score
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
    "rune": ["--manifest-path", "rune-preview/Cargo.toml", "--timings"],
}


def check_voice_intents(env):
    """Build and exercise the actual text-only practice adapter from this checkout."""
    result = subprocess.run(
        ["cargo", "build", "--locked", "-p", "dewpoint-voice", "--example",
         "voice-intent-practice", "--message-format=json"],
        cwd=ROOT, env=env, stdout=subprocess.PIPE, encoding="utf-8", check=True,
    )
    executables = []
    for line in result.stdout.splitlines():
        record = json.loads(line)
        if record.get("reason") == "compiler-message":
            print(record["message"].get("rendered", ""), end="", flush=True)
        if (record.get("reason") == "compiler-artifact" and
                record.get("target", {}).get("name") == "voice-intent-practice" and
                record.get("executable")):
            executables.append(Path(record["executable"]))
    if len(executables) != 1:
        raise SystemExit("Expected exactly one compiled voice intent adapter")
    out = ROOT / "work" / "ci-diagnostics"
    out.mkdir(parents=True, exist_ok=True)
    for suite in ("v1", "v2", "v3", "v4", "v5"):
        report = score(executables[0], suite=suite)
        (out / f"voice-intent-{suite}.json").write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        metrics = report["metrics"]
        print(f"Voice intent {suite}: {metrics['semantic_exact']}/{metrics['total']} semantic; "
              f"{metrics['negative_route_false_positive']} negative route false positives; "
              f"{metrics['wrong_physical_route']} wrong physical routes", flush=True)
        if (metrics["semantic_exact"] != metrics["total"] or
                metrics["negative_route_false_positive"] or metrics["negative_wake_false_positive"] or
                metrics["negative_physical_false_positive"] or metrics["wrong_physical_route"] or
                metrics["stop_missed"]):
            raise SystemExit(f"Voice intent {suite} regressed; see {out / f'voice-intent-{suite}.json'}")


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
        if name == "core":
            check_voice_intents(env)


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
