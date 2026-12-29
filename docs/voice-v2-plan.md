# Voice V2 - local, natural hands-free controls

## Goals and acceptance

- Understand short, conversational English requests without requiring scripted phrases; recognize explicitly addressed session-specific language and retain Stop priority.
- Separate speech recognition from typed intent and from device admission. Evaluate raw transcripts, exact routing, wrong commands, missed Stops and latency independently.
- Change reversible local presentation controls through existing validated preferences, not generic pointer automation. A request for a physical, destructive, security-sensitive or OS action must continue through its existing scoped admission path.
- Retain user-selected wake policy. Exact addressed Start grammar, genuine uncertainty, questions, quotes, negation, conflicting instructions, stale generations and device scope remain separate controls.
- Keep local-only operation, no speech uploads, no model download until chosen/setup explicitly by owner. Evaluation artifacts and synthetic recordings stay under ignored work directories.
- Never claim user speech accuracy from synthetic voices alone.

## Skills acquired and applied

Project-scoped skills installed from the official [Hugging Face skills repository](https://github.com/huggingface/skills) pinned at `a36995947892afcd42e27f168c9d9962f54ff273`: `huggingface-papers` (SHA-256 985c2d5c7261aba2b157811cde0c2b30134663694a4ab701280de28f941eb3b2) and `huggingface-datasets` (SHA-256 eeca50adf211ea64a288b852938f85a5183b045c720dc696b62db9aa2ea8deb2). Only public read endpoints were used: Moonshine v2 paper metadata and LibriSpeech split discovery. No account token, private dataset or agent trace upload. Existing project Rust skills (leonardomso/rust-skills) guide typed APIs, bounded parsing and regression tests.

Public documents: [Moonshine v2 research](https://arxiv.org/abs/2602.12241), [Parakeet-TDT v2 model](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2), [whisper.cpp runtime](https://github.com/ggml-org/whisper.cpp), [sherpa-onnx Windows builds](https://k2-fsa.github.io/sherpa/onnx/install/windows.html), [Moonshine native C API](https://github.com/moonshine-ai/moonshine/blob/main/docs/api/c-api.md), [LibriSpeech public splits](https://huggingface.co/datasets/openslr/librispeech_asr). Model authors' benchmarks are not measurements on this Ryzen/Radeon workstation.

## Work lanes

- [x] Define device-free reference-routing evaluation and paired synthetic speech corpus; existing fixed 50-input baseline and held-out Voice V2 suite. See [offline intent acceptance](../rune-parity/VOICE-INTENT-EVAL.md).
- [x] Validate composed natural commands and the typed local-settings registry first tranche: 108/108 semantic text intents, zero false-positive commands on 40 negatives, four Stop-priority cases passed. Actual headless UI setting and Progress routes passed; 25 local settings. Local presentation catalog first: coach/captions/accessibility, ambient/gradient/glass depth, typography/reply style, HUD widgets, workspace scaling/spacing, toast style and reminders. No arbitrary click routing.
- [x] Compare candidate local ASR on identical normal and fast+filtered synthetic inputs; retain Base Balanced because it had the best measured accuracy and Stop recall. No production model switch.
- [ ] Expand typed coverage for remaining reversible settings, query/read-back, explicit layout transactions and UI-owned state; integrate each through its actual owner and tests.
- [ ] Human speech, real microphone and audible latency acceptance; include optional-wake and custom-wake behavior. No automatic heater/microphone access during development.

## Early isolated actual ASR receipts (December 29, 2026)

Parakeet v2 INT8 (sherpa-onnx resident Windows CPU, 2 logical CPUs), same 50 normal phrases per synthetic voice: David 37/50 exact routes, Zira 47/50; one of three Stop cases missed for each voice, zero false physical/wrong-wake routes in 44 negatives. WER 8.81% / 1.76%. Warm wall p50 233/232 ms, p95 353/316 ms. Diagnostic only: 24/24 and 23/24 exact non-wake command bodies when the aligned Puffco brand slot is omitted. Repeated brand misrecognition prevents promotion.

Moonshine v2 Medium Streaming INT8 (unboosted resident Windows CPU, 2 logical CPUs), same normal inputs: David 47/50, Zira 43/50 exact routes; all six Stop cases recognized, zero false physical/wrong-wake on 44 negatives. WER 2.20% / 7.05%. Whole-file wall p50 349/364 ms, p95 537/571 ms. No streaming endpoint latency measured. Separate brand-only keyterms (Puffco, Carta, boost 1.0) improved David to 49/50 and Zira 46/50; all six Stops and no false wake/physical route on 44 negatives. P6 23/24, combined 118/124; p50 375/383 ms and p95 570/620 ms. Jarvis-only two positives and two similar Drivers negatives unchanged. This remains an isolated candidate; no default change or demonstrated human/streaming endpoint improvement.

Whisper Base Balanced pinned b5907 cold CPU, 2 threads on identical 100 normal files: 100/100 semantic routes (98 raw; two harmless no-action/no-wake equivalents), 54/54 actionable, 6/6 Stops, zero false positives across 44 negatives, WER 6/454 (1.32%), wall p50 1,360 ms/p95 1,719 ms. Cold process timings are not comparable with warmed resident alternatives. Exact same baseline scorer and waveform hashes. Keep Base as default rather than promoting a weaker alternative.

Whisper Small English pinned b5907 CPU, 4 threads, same P6 24 WAVs as prior Tiny/Base: 22/24 exact, all 8 negatives withheld, both misses were benign navigation fine-setting GPU hyphenation. Wall median 2,764 ms vs historical Tiny 393 ms and Base 705 ms (not equivalent concurrent benchmark; no GPU qualification). No reason to default to heavier Small CPU. A bounded read-only alias handles observed hyphenation.

Current metrics are file-only synthetic voices, not human accent/slur or audio-to-device response. Exact receipts remain in ignored `work/voice-asr-research`. Paired fast+filtered synthetic screening: Base 93/100 routes, 48/54 actionable, 6/6 Stops, zero false routes on 44 negatives, WER 8.37%, cold p50 1,240 ms/p95 1,542 ms. Boosted Moonshine 67/100 routes, 22/54 actionable, 3/6 Stops, WER 21.37%, no false routes on those negatives. Same hashes and frozen scorer. One Base fast+filtered Start was transcribed as dev and remained nonactionable. This supports keeping Base default and researching domain vocabulary/endpoint improvements instead of accepting ambiguous heating speech.
