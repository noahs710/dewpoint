# Offline voice intent acceptance

This corpus is an independent target for casual English recognition and **practice-only** routing. It does not change parser behavior, admit a real device command, use a microphone, play audio, load saved preferences, or launch Dewpoint. Texts describing physical operations are synthetic fixture inputs; exercise only the typed result, never dispatch it. Wrong or ambiguous physical commands are separate from dropped navigation. A wake and a quoted instruction are not equivalent. The exact transcript oracle is a separate baseline from ASR, and only a pure practice result, not proof of live admission or follow-up grace handling.

## Reproduce

From the root checkout, on Windows, use the same Rust toolchain and exact compiled `dewpoint_voice` dependency artifact for both model arms. The example uses a prebuilt debug artifact, not release latency. Link only the standalone adapter, never launch a voice service:

```powershell
$dep = Resolve-Path target/debug/deps
# Select the verified artifact from the intended build, not an arbitrary latest file.
$rlib = Join-Path $dep 'libdewpoint_voice-<exact-build-id>.rlib'
Get-FileHash -Algorithm SHA256 -LiteralPath $rlib
New-Item -ItemType Directory work/ci-diagnostics/voice-intent-eval-new
rustup run 1.98.1 rustc --edition=2024 rune-parity/voice_intent_practice.rs --extern "dewpoint_voice=$rlib" -L "dependency=$dep" -o work/ci-diagnostics/voice-intent-eval-new/practice.exe
python -B rune-parity/voice_intent_eval.py --adapter work/ci-diagnostics/voice-intent-eval-new/practice.exe --output work/ci-diagnostics/voice-intent-eval-new/reference.json
python -B rune-parity/test_voice_intent_eval.py
```

The corpus alone (`python -B rune-parity/voice_intent_eval.py`) exports all 50 cases, including exact addressed and custom wake, conversational alternatives, navigation, setting changes, questions, negative physical examples and explicit Stop precedence. The textual "stir" and "dev tools" examples deliberately do not infer an unsafe affirmative from ambiguous words. More permissive recognition of clear intent is desirable; false positives are not a credit toward recall. Follow-up Stop/grace requires a separate stateful live-service fixture and is **not** certified here.

Generate deterministic synthetic *file* fixtures (separate voices and output roots) with no microphone and no speaker output:

```powershell
python -B rune-parity/voice_intent_acoustic.py --voice 'Microsoft David Desktop' --output work/ci-diagnostics/voice-intent-david-new
python -B rune-parity/voice_intent_acoustic.py --voice 'Microsoft Zira Desktop' --output work/ci-diagnostics/voice-intent-zira-new
```

Each voice produces 50 cases times four variants: normal SAPI rate 0, fast SAPI rate 5, deterministic two-pole lowpass and mild compression, and fast+filtered. `wav_manifest.json` records exact files, SHA-256 and duration. They are synthetic voice/fast/muffling proxies only, not real slurred speech or a representative human dataset; the quiet case is explicit one-second PCM silence. Reuse the same WAVs/hashes for each model. Do not regenerate per candidate. Audio engine updates may change synthesis; retained hashes define comparison, not a promise of cross-machine waveform identity. No user recording is needed or accepted by this generator.

## Model receipt schema

Run the model's **file decoder**, with no app/device service, on the exact WAV manifest. Use the same fixture matrix in each candidate; normal-only is a valid quick screen, all four variants are preferred. One receipt per synthetic voice; run both voices separately for promotion. Example schema (use actual hashes, timings and actual decoder transcriptions):

```json
{
  "model_sha256": "<64 lowercase hex>",
  "runtime_sha256": "<64 lowercase hex>",
  "backend": "cpu",
  "hardware": "actual CPU/GPU identity and memory",
  "threads": 4,
  "decoding": "English, beam, prompt, quantization, endpoint/window policy, warm/cold, exact CLI/config",
  "results": [
    {"id":"wake-only","variant":"normal","wav_sha256":"<64 lowercase hex>","transcript":"Puffco.","wall_ms":120,"inference_ms":80}
  ]
}
```

A receipt must include every corpus ID for each chosen variant; missing cases/duplicate rows are rejected rather than silently improving a result. Empty transcript is permitted (e.g. silence or missed speech); record decoder errors and their elapsed time, never fill in reference text. The backend label must describe the actual observed execution backend, not requested device. Preserve logs verifying backend, model/runtime pins, decoded WAV hash, prompt/beam/threads, and device. The scorer reports normalized word-error rate plus exact typed route including arguments and independently flags reference parser failures. Separate model load/cold subprocess overhead from steady-state inference; wall includes load/IPC where present and must be comparable only within the same runner and warm/cold policy. `inference_ms` is optional if the runtime does not expose reliable inference-only measurements; do not substitute wall time. Save hardware, thread count, CUDA/Vulkan/ROCm version and actual GPU fallback reason in receipt metadata/decoding description. For repeatable timing, run a full matrix 3+ times in the same conditions, retain each receipt, report median of per-run p50/p95 and state uncontrolled system load. Compare exact WAV hashes between receipts before interpreting. GPU timings are not GPU proof without measured backend identity and identical CPU comparison.

```powershell
python -B rune-parity/voice_intent_eval.py --adapter work/ci-diagnostics/voice-intent-eval-new/practice.exe --candidate path/to/decoder-receipt.json --output path/to/scored-receipt.json
```

## Promotion gates

- All source/reference routes must pass before assessing an ASR improvement. Retain exact negative route and wake false positives, false-positive physical routes, wrong physical intents, and Stop misses as distinct measures; never promote a candidate with a new physical false positive or new Stop miss merely because aggregate WER improves.
- Compare positive exact typed routing by category and variant, no silently dropped numeric arguments. Prefer a model with no regression in reference-correct intents and significantly higher positive recall across both voices, including fast+filtered. Check each missed/false route rather than only percent accuracy. No unsupported intent should be claimed as available just because it is transcribed.
- Compare warmed/cold timing independently and CPU/GPU on equivalent workloads, including timeouts and backend fallback; use p50/p95, not a single peak. Establish lower error at similar or lower latency; require real-device and human speech acceptance before making universal accuracy claims. This benchmark does not measure capture, VAD, live IPC, device-control latency, speaker echo, actual user accents/slur, privacy or hardware safety certification.

A reference-only debug receipt on 2026-12-29 linked existing artifact `libdewpoint_voice-45bd6a1c95a66c8f.rlib`: 50/50 expected reference routes, 27/27 actionable positives, 22 negatives with 0 command/wake/physical false positives, 3/3 Stop-priority cases. Parser-only p50 25.4 us and p95 104.4 us in one run; no acoustic or end-to-end conclusion. Receipt `work/ci-diagnostics/voice-intent-eval/reference-v2.json` (local, not tracked).

## Held-out V2 suite (typed local settings)

The default `--suite v1` is still exactly the original 50 IDs, expected routes, categories, and WAV fixtures. New `--suite v2` selects the 58-case held-out `voice_intent_v2.py` corpus, covering all 25 typed setting IDs plus read/relative requests, choice and percent bounds, explicit requested natural Start phrases and Stop correction, wrong/missing wakes, negations, quotes and unauthorized settings. V2 IDs are disjoint and start with `v2-`; no old waveform or receipt is reused. Exact Debug intent names encode enum/value rather than just display strings. Use a new adapter linked to the corresponding V2 voice build:

```powershell
python -B rune-parity/voice_intent_eval.py --suite v2 --adapter work/ci-diagnostics/voice-v2-new/practice.exe --output work/ci-diagnostics/voice-v2-new/reference.json
python -B rune-parity/voice_intent_acoustic.py --suite v2 --voice 'Microsoft David Desktop' --output work/ci-diagnostics/voice-intent-v2-david-new
python -B rune-parity/voice_intent_acoustic.py --suite v2 --voice 'Microsoft Zira Desktop' --output work/ci-diagnostics/voice-intent-v2-zira-new
python -B rune-parity/voice_intent_eval.py --suite v2 --adapter work/ci-diagnostics/voice-v2-new/practice.exe --candidate path/to/v2-decoder-receipt.json --output path/to/v2-scored-receipt.json
```

The corpus is a behavioral target rather than a mirror of implementation aliases. Unsupported natural requests should remain visible failures until an explicit safe implementation succeeds; do not change expectations to make the gate green. V1 keeps raw expected/actual routes unchanged and explicitly annotates only two exact typed equivalents (captions on and reduced motion on) as `v1-v2-setting-equivalent`; raw equality and semantic coverage are reported independently. This does not equate different settings, values, or other route families, and does not modify the frozen earlier corpus. The existing practice API always constructs default required-wake preferences and cannot configure optional mode or maintain grace state. V2 does not score optional-mode or stateful follow-up behavior; these require an explicit pure mode/state adapter, not a microphone or connected device.

Final V2 synthetic matrices (local untracked fixture evidence): `work/ci-diagnostics/voice-intent-v2-final-david/wav_manifest.json` and `work/ci-diagnostics/voice-intent-v2-final-zira/wav_manifest.json`, 232 files each, all 464 hashes and matrix coverage verified. Earlier V1 manifests remain unchanged.
On the 3:57:32 PM 2026-12-29 development voice artifact (`libdewpoint_voice-61ab2591142c9ffa.rlib`, SHA-256 `1EE3B5E90E61B1CAFA91A78E8FF942D72785630428790F65172D6A179526796A`), V2 pure practice was 58/58 raw and semantic, 40/40 positives, 18/18 negatives with zero false-positive routes/wakes/physical commands, and 1/1 Stop correction. Debug parser-only p50 18.8 us/p95 83.4 us. This check predates the final additional read-only alias changes; do not attribute it to a later artifact. Receipt `work/ci-diagnostics/voice-intent-v2-stop-fix/reference-v2.json`.
The final 3:58:32 PM 2026-12-29 Rune dependency RLIB (`libdewpoint_voice-45bd6a1c95a66c8f.rlib`, SHA-256 `81EEA3F2274266C5355CF88725E9A3CA3A9D43364EEB4E67A5BE139B034EA326`) was independently linked without Cargo. Both reference suites pass: V1 50/50 semantic (47 raw, 2 explicit migrated-setting equivalents, 1 no-action/no-wake equivalent); V2 58/58 raw and semantic. All 40 negative cases have zero command/wake/physical false positives and all 4 Stop cases route correctly. Debug practice p50/p95 V1 34.5/150.2 us; V2 32.4/120.5 us. Receipts `work/ci-diagnostics/voice-intent-final-035832/reference-v1.json` and `reference-v2.json` plus `practice.exe` in the same directory. These are reference-text/pure practice results, not real speech or device admission.

## Held-out V3 suite (appearance settings)

`--suite v3` selects a separate 37-case corpus for the eight new appearance settings. It covers 22 typed setting positives (set, read, relative) and 15 negative/authority/wake cases, including opacity boundaries, invalid blur values, negations and quoted instructions. IDs are disjoint from V1/V2; no earlier source corpus cases or WAV manifests were changed. V3 reference practice can be scored against a hash-pinned matching voice artifact:

```powershell
python -B rune-parity/voice_intent_eval.py --suite v3 --adapter path/to/practice.exe --output path/to/reference-v3.json
```

If a later acoustic comparison is needed, generate separate fixtures with `voice_intent_acoustic.py --suite v3 --voice 'Microsoft David Desktop' --output work/ci-diagnostics/voice-intent-v3-david-new` (and Zira separately). These are optional synthetic-only fixtures; no V3 live ASR or UI-setting application is inferred from the reference oracle.

The 4:04:49 PM 2026-12-29 compiled voice dependency (`libdewpoint_voice-61ab2591142c9ffa.rlib`, SHA-256 `E2A4750B8D88FB237693E9FF060B7DEB623C1FCFFE2B6D81A870CDB193CA4482`, after all relevant voice source edits) was independently linked without Cargo. V1 50/50 semantic (47 raw with previously documented equivalents), V2 58/58 raw, V3 37/37 raw. V3 positive typed controls 22/22, negatives 15/15; across suites all 55 negative cases had zero false-positive command/wake/physical routes and 4/4 Stop cases passed. V3 debug pure practice p50/p95 22.6/123.2 us. Receipts `work/ci-diagnostics/voice-intent-v3-040449/reference-v1.json`, `reference-v2.json`, `reference-v3.json`; standalone adapter next to receipts. These are text/pure-routing results only, not UI application or acoustic evidence.

## Held-out V4 suite (General)

`--suite v4` selects 16 independent local General cases: read, enable and disable each of AutoRecord, NotifyUnlocks, LiveScoring and MinimizeToTray, plus four rejected requests covering API write permission, Windows startup, safety checks and ambiguity. These cases assert only typed practice outcomes, not setting mutation, access to saved session history, launch-at-startup changes or UI behavior. V1-V3 corpora and previously retained WAVs are unchanged. Run V4 against a fresh hash-pinned practice adapter with `python -B rune-parity/voice_intent_eval.py --suite v4 --adapter path/to/practice.exe --output path/to/reference-v4.json`.

The 4:08:49 PM 2026-12-29 voice artifact (`libdewpoint_voice-61ab2591142c9ffa.rlib`, SHA-256 `BCF7A128F0B0145763407C326AFEFA26065B1BFF3A46EF3BCCC889D24335AEB4`) passed V1-V3, and V4 15/16 (11/12 positives, 4/4 negatives); one genuine held-out failure was `Puffco, set minimize to tray to enabled.` returning NoAction. The expected route remains unchanged. All 59 negative cases across suites produced zero false-positive commands/wakes/physical routes, and all four Stop cases passed. Receipts `work/ci-diagnostics/voice-intent-v4-040849/reference-v{1,2,3,4}.json`.

The subsequent 4:09:48 PM artifact (`libdewpoint_voice-45bd6a1c95a66c8f.rlib`, SHA-256 `59712304923655FF6F1C7E2B970BE0F5AE27C8FFFD5820C14111F604BFE5F16D`) fixes the embedded `to` catalog-name parsing failure, with V4 now 16/16 raw and V1-V3 unchanged. Combined 161/161 semantic, 158/161 raw, 59 negatives clean with zero false-positive command/wake/physical routes, 4/4 Stop. Receipts `work/ci-diagnostics/voice-intent-v4-040948/reference-v{1,2,3,4}.json`. V4 debug practice timing was noisy (p50 26.6 us, p95 39.35 ms during concurrent compilation); this is not a product latency claim.


## V5 conversational requests and CI gate

V5 covers everyday navigation, status questions, help, spelling noise, and ambiguous or conflicting requests that must never become a physical command. The earlier four suites remain independent. Run `python -B rune-parity/check.py core` to build the production text-only adapter as a Cargo example and gate all five reference suites. Per-suite JSON receipts under `work/ci-diagnostics` identify the exact adapter hash, expected/actual routes, semantic coverage, and negative/Stop errors. Any incorrect route fails the check; this is not a microphone, device, or end-to-end latency test. Stateful follow-ups are additionally covered by the voice-engine unit tests.
