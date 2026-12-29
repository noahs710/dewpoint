#!/usr/bin/env python3
'''Generate a synthetic Hands-Free WAV corpus and evaluate pinned CPU Whisper.

Explicit manual fixture; no microphone, speaker output, user settings, network,
installation, or app launch. Results are synthetic acoustic screening only.
Run on Windows from the repository root, providing the verified AI assets
directory and a new directory under work/ci-diagnostics.
'''
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time
import wave

ROOT = Path(__file__).resolve().parents[1]
CATALOG = ROOT / "crates" / "dewpoint-ai" / "src" / "catalog.rs"
BASE_PROMPT_SOURCE = ROOT / "crates" / "dewpoint-ai" / "src" / "speech.rs"

# Expected actions are asserted independently by the production practice parser.
PHRASES = [
    ("settings", "Puffco, open settings.", 'OpenTab("settings")'),
    ("find-gpu", "Puffco, find setting GPU.", 'HandsFree(FindSetting("gpu"))'),
    ("page-two", "Puffco, page two.", "HandsFree(Page(1))"),
    ("scroll-down", "Puffco, scroll down.", "HandsFree(Down)"),
    ("back", "Puffco, go back.", "HandsFree(Back)"),
    ("pause", "Puffco, pause hands free.", "HandsFree(Pause)"),
    ("resume", "Puffco, resume hands free.", "HandsFree(Resume)"),
    ("help", "Puffco, hands free help.", "HandsFree(Help)"),
    ("wrong-family", "Carta, open settings.", "NoWake"),
    ("missing-wake", "Open settings.", "NoWake"),
    ("similar-wake", "Hey puppy, page two.", "NoWake"),
    ("invalid-page", "Puffco, page nine.", "Unsupported"),
]
VOICES = ("David", "Zira")
MODELS = {
    "tiny": ("ggml-tiny.en-q8_0.bin",
             "5bc2b3860aa151a4c6e7bb095e1fcce7cf12c7b020ca08dcec0c6d018bb7dd94", 8),
    "base": ("ggml-base.en.bin",
             "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002", 5),
}

def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as src:
        for block in iter(lambda: src.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ai-assets", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--threads", type=int, default=4, choices=range(1, 9))
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("SAPI file generation is Windows-only")
    out = args.output.resolve()
    allowed = (ROOT / "work" / "ci-diagnostics").resolve()
    if not out.is_relative_to(allowed) or out == allowed or out.exists():
        parser.error("output must be a new child of work/ci-diagnostics")
    ai = args.ai_assets.resolve()
    runtime = ai / "bin" / "whisper"
    model_root = ai / "models" / "whisper"
    catalog = CATALOG.read_text(encoding="utf-8")
    runtime_section = catalog.split("pub const WHISPER_MEMBER_HASHES:", 1)[1].split("];", 1)[0]
    runtime_hashes = dict(re.findall(r'"([^"]+)", "([a-f0-9]{64})"', runtime_section))
    if len(runtime_hashes) != 13 or {entry.name for entry in runtime.iterdir()} != set(runtime_hashes):
        raise RuntimeError("unexpected runtime member set; review pinned CPU bundle before running")
    for filename, expected in runtime_hashes.items():
        if sha256(runtime / filename) != expected:
            raise RuntimeError(f"unverified runtime member: {filename}")
    for filename, expected, _ in MODELS.values():
        if expected not in catalog or sha256(model_root / filename) != expected:
            raise RuntimeError(f"unverified model: {filename}")
    source = BASE_PROMPT_SOURCE.read_text(encoding="utf-8")
    match = re.search(r'const INITIAL_PROMPT: &str = "([^"]+)";', source)
    if not match:
        raise RuntimeError("review production prompt before running")
    prompt = match.group(1)
    if ai == out or out.is_relative_to(ai):
        parser.error("output cannot overlap the AI assets directory")
    out.mkdir(parents=True, exist_ok=False)
    wav_root = out / "wav"
    wav_root.mkdir()
    rows = [{"id": label, "reference": text, "expected": expected,
             "voice": voice, "wav": str(wav_root / f"{voice}-{label}.wav")}
            for voice in VOICES for label, text, expected in PHRASES]
    (out / "synthesis.json").write_text(json.dumps(rows, indent=2), encoding="utf-8")
    # SpVoice must not speak until its AudioOutputStream is an opened file.
    # Explicit file stream, 16 kHz mono/16-bit, no output device selection.
    script = r'''
param([Parameter(Mandatory=$true)][string] $Manifest)
$ErrorActionPreference = 'Stop'
$rows = Get-Content -LiteralPath $Manifest -Encoding UTF8 -Raw | ConvertFrom-Json
foreach ($row in $rows) {
    $speaker = New-Object -ComObject SAPI.SpVoice
    $voices = $speaker.GetVoices()
    $chosen = $null
    for ($i=0; $i -lt $voices.Count; $i++) {
        $candidate = $voices.Item($i)
        if ($candidate.GetDescription() -like ("Microsoft " + $row.voice + "*")) {
            $chosen = $candidate
            break
        }
    }
    if ($null -eq $chosen) { throw ("Required synthetic SAPI voice unavailable: " + $row.voice) }
    $speaker.Voice = $chosen
    $speaker.Rate = 0
    $speaker.Volume = 100
    $sink = New-Object -ComObject SAPI.SpFileStream
    $sink.Format.Type = 18 # SAFT16kHz16BitMono
    $sink.Open($row.wav, 3, $false) # SSFMCreateForWrite
    try {
        $speaker.AudioOutputStream = $sink
        $null = $speaker.Speak($row.reference, 0)
    } finally {
        $sink.Close()
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($speaker)
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($sink)
    }
}
'''
    ps = out / "synthesize.ps1"
    ps.write_text(script, encoding="utf-8")
    # This script performs file-only synthesis with known installed neutral voices.
    subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-File", str(ps),
                    "-Manifest", str(out / "synthesis.json")], check=True, timeout=90,
                   capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
    env = dict(os.environ)
    for contamination in ("GGML_BACKEND_PATH", "WHISPER_ARG_DEVICE", "WHISPER_COMMON_MINIAUDIO_SKIP"):
        env.pop(contamination, None)
    results = []
    logs = out / "logs"
    logs.mkdir()
    for row in rows:
        wav = Path(row["wav"])
        with wave.open(str(wav), "rb") as samples:
            assert (samples.getnchannels(), samples.getsampwidth(), samples.getframerate(),
                    samples.getcomptype()) == (1, 2, 16000, "NONE")
            duration_ms = 1000 * samples.getnframes() / samples.getframerate()
            assert 300 <= duration_ms <= 10_000
        for tier, (filename, _hash, beam) in MODELS.items():
            command = [str(runtime / "whisper-cli.exe"), "-m", str(model_root / filename),
                       "-f", str(wav), "-nt", "-np", "-ng", "-t", str(args.threads),
                       "-l", "en", "-bs", str(beam), "--prompt", prompt]
            start = time.perf_counter_ns()
            run = subprocess.run(command, cwd=runtime, env=env, capture_output=True,
                                 timeout=30, check=True, creationflags=subprocess.CREATE_NO_WINDOW)
            elapsed_ms = (time.perf_counter_ns() - start) / 1_000_000
            transcript = run.stdout.decode("utf-8", errors="strict").strip()
            stderr = run.stderr.decode("utf-8", errors="replace")
            label = f'{row["voice"]}-{row["id"]}-{tier}'
            (logs / f"{label}.stdout.txt").write_text(transcript, encoding="utf-8")
            (logs / f"{label}.stderr.txt").write_text(stderr, encoding="utf-8")
            # -np normally suppresses internal timing. Keep internal timing
            # separate and explicitly nullable; elapsed includes process start,
            # loading, decoding, file reading, and output capture (no live IPC).
            timings = {name.strip(): float(value) for name, value in re.findall(
                r"whisper_print_timings:\s*([a-z_ ]+?)\s*=\s*([0-9.]+)\s*ms", stderr)}
            results.append({**row, "tier": tier, "threads": args.threads, "beam": beam,
                            "wav_sha256": sha256(wav), "audio_duration_ms": duration_ms,
                            "process_elapsed_ms": elapsed_ms, "internal_timings_ms": timings,
                            "transcript": transcript})
            print(label, round(elapsed_ms), repr(transcript), flush=True)
    receipt = {"runtime_sha256": runtime_hashes,
               "models": {tier: {"name": spec[0], "sha256": spec[1]} for tier, spec in MODELS.items()},
               "prompt": prompt, "results": results,
               "limitations": "Synthetic SAPI file-only. CPU file decoder. No mic/speaker/VAD/live IPC or device action."}
    (out / "decode.json").write_text(json.dumps(receipt, indent=2), encoding="utf-8")
    print("Decode receipt:", out / "decode.json")

if __name__ == "__main__":
    main()
