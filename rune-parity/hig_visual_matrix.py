"""Device-free HIG visual review captures from an exact devtools binary.

Only explicit headless scenes, a new isolated store, and synthetic fixtures
are used. Never launches live mode or touches the desktop's input focus.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import time

DEFAULT_SCENES = (
    "fixture-peak", "fixture-dashboard", "fixture-curves", "fixture-profiles",
    "lantern", "fixture-library", "fixture-compare", "fixture-report",
    "fixture-achievements", "fixture-settings", "fixture-voice", "fixture-result-scored",
    "fixture-still", "fixture-toast",
)
DEFAULT_SIZES = ("1180x760", "1440x900", "3440x1440")


def sha256(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def png_size(path: Path) -> tuple[int, int]:
    with path.open("rb") as stream:
        header = stream.read(24)
    if len(header) != 24 or header[:8] != b"\x89PNG\r\n\x1a\n" or header[12:16] != b"IHDR":
        raise ValueError("capture is not a PNG")
    return struct.unpack(">II", header[16:24])


def requested_size(text: str) -> tuple[int, int]:
    parts = text.split("x", 1)
    if len(parts) != 2 or not all(part.isascii() and part.isdigit() for part in parts):
        raise ValueError("size must be WIDTHxHEIGHT")
    width, height = map(int, parts)
    if not (320 <= width <= 4096 and 200 <= height <= 2304):
        raise ValueError("size out of bounded test range")
    return width, height


def safe_scene(scene: str) -> str:
    if not scene or scene[0] not in "abcdefghijklmnopqrstuvwxyz" or len(scene) > 90 or any(char not in "abcdefghijklmnopqrstuvwxyz0123456789-" for char in scene):
        raise ValueError("scene must be a lowercase fixture name")
    return scene


def capture(executable: Path, expected: str, out: Path, scenes: tuple[str, ...], sizes: tuple[str, ...]) -> dict:
    if os.name != "nt":
        raise RuntimeError("This harness verifies Windows Devtools previews")
    executable = executable.resolve(strict=True)
    if executable.suffix.lower() != ".exe" or sha256(executable).lower() != expected.lower():
        raise ValueError("unexpected candidate executable hash")
    scenes = tuple(dict.fromkeys(map(safe_scene, scenes)))
    sizes = tuple(dict.fromkeys(sizes))
    dims = {size: requested_size(size) for size in sizes}
    if not scenes or not sizes or len(scenes) * len(sizes) > 100:
        raise ValueError("invalid bounded visual matrix")
    out = out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    results: list[dict] = []
    with tempfile.TemporaryDirectory(prefix="dewpoint-hig-capture-") as data:
        env = os.environ.copy()
        for key in ("DABAI_DATA_DIR", "DEWPOINT_CARTA_LOG", "DEWPOINT_UPDATE_E2E"):
            env.pop(key, None)
        env.update(DEWPOINT_DATA_DIR=data, DEWPOINT_AI_DIR=str(Path(data) / "ai"),
                   DEWPOINT_NO_VOICE="1", DEWPOINT_ISOLATED_LAUNCH="1", RUNE_CPU_FIRST="only")
        for scene in scenes:
            for size in sizes:
                prefix = out / f"{scene}-{size}"
                image = prefix.with_suffix(".png")
                tree = prefix.with_suffix(".json")
                started = time.monotonic()
                args = [str(executable), "--snap", str(image), "--tree", str(tree),
                        "--size", size, "--scale", "1", "--scene", scene]
                with prefix.with_suffix(".log").open("wb") as log:
                    process = subprocess.run(args, env=env, cwd=executable.parent,
                                             stdout=log, stderr=subprocess.STDOUT,
                                             creationflags=subprocess.CREATE_NO_WINDOW, timeout=60)
                if process.returncode != 0:
                    raise RuntimeError(f"{scene} {size}: capture failed ({process.returncode})")
                if png_size(image) != dims[size]:
                    raise RuntimeError(f"{scene} {size}: incorrect PNG dimensions")
                parsed = json.loads(tree.read_text(encoding="utf-8"))
                if not parsed:
                    raise RuntimeError(f"{scene} {size}: empty layout tree")
                results.append({"scene": scene, "size": size, "png": image.name,
                                "png_sha256": sha256(image), "tree_sha256": sha256(tree),
                                "wall_ms": round((time.monotonic() - started) * 1000)})
    if sha256(executable).lower() != expected.lower():
        raise RuntimeError("candidate changed during capture")
    return {"exe_sha256": expected.lower(), "capture_mode": "synthetic CPU headless",
            "capture_count": len(results), "results": results,
            "limitation": "PNG geometry and layout-tree availability are checked here; visual/accessibility judgment requires review."}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--expected-sha256", required=True)
    parser.add_argument("--scene", action="append")
    parser.add_argument("--size", action="append")
    args = parser.parse_args()
    receipt = capture(args.exe, args.expected_sha256, args.output,
                      tuple(args.scene or DEFAULT_SCENES), tuple(args.size or DEFAULT_SIZES))
    (args.output / "receipt.json").write_text(json.dumps(receipt, indent=2), encoding="utf-8")
    print(f"Verified {receipt['capture_count']} synthetic screenshots and layout trees")


if __name__ == "__main__":
    main()
