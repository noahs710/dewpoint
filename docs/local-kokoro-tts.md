# Optional local Kokoro speech output

Dewpoint uses the Apache-2.0 Kokoro-82M v1.0 model with an upstream sherpa-onnx CPU-only Windows x64 runtime. The app does not include the model or invoke Microsoft SAPI speech output. No model downloads occur unless Install Kokoro voice is explicitly selected in Settings > Voice & AI > Spoken replies. With no verified model, captions stay available and no replacement voice speaks. Whisper recognition is separate.

- [Kokoro official model card and Apache-2.0 weights](https://huggingface.co/hexgrad/Kokoro-82M)
- [Sherpa-ONNX source and Apache-2.0 license](https://github.com/k2-fsa/sherpa-onnx/blob/v1.12.23/LICENSE)
- [Upstream Kokoro model documentation and voice IDs](https://github.com/k2-fsa/sherpa/blob/master/docs/source/onnx/tts/pretrained_models/kokoro.rst)
- [eSpeak NG text-front-end license](https://github.com/espeak-ng/espeak-ng/blob/master/COPYING). This is an unmodified upstream download, not bundled with Dewpoint. ONNX Runtime is distributed by upstream under its [MIT license](https://github.com/microsoft/onnxruntime/blob/main/LICENSE); it is inference infrastructure, not Microsoft speech synthesis.

Exact upstream GitHub release artifacts (SHA-256 published in GitHub asset metadata and rechecked locally):

| Artifact | Bytes | SHA-256 |
|---|---:|---|
| [Sherpa-ONNX v1.12.23 Windows x64 CPU shared Release](https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.12.23/sherpa-onnx-v1.12.23-win-x64-shared-MD-Release.tar.bz2) | 17,473,475 | caefc298f42fc2c5c3ff4e41082ca18dcd10ed06a758ddf53bfa3253aebcd461 |
| [Kokoro multilingual v1.0 INT8](https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-int8-multi-lang-v1_0.tar.bz2) | 132,371,493 | 986f8279096a8feeba7debbb229c9d878cb52caed46ad53279b2a0557bf121d7 |

365 exact selected archive members (189,607,617 installed bytes) have independent SHA-256 and size pins; the model's LICENSE and README are retained. The inspected source archives contain no symlinks/hardlinks. Files are installed separately from Whisper and vision under `DEWPOINT_AI_DIR/tts-kokoro-v1` (default `%LOCALAPPDATA%/Dewpoint/ai/tts-kokoro-v1`). Temporary staging needs additional disk space. Repair preserves an older bundle rather than silently deleting it. Audio uses temporary local PCM WAV files, cleaned up after use. No microphone or device commands are used by the output provider. No Internet access is initiated by synthesis.

Voice selections (existing saved index remapped): Heart `3`, Nova `7`, Adam `11`, Daniel `24`, Fable `25` per upstream voice mapping. All inference uses ONNX CPU provider, four threads. A WAV-only local synthetic test on the development PC generated 24 kHz PCM16 mono, nonzero audio: 3.387 s output, 3.970 s process wall time for a 50-character neutral status message. A short four-word status produced 1.299 s audio in 2.371 s wall; eight threads offered no observed improvement (2.377 s). The actual Rust verification + synthesis gate also passed on the isolated pinned bundle (all selected member hashes checked), producing 1.299 s audio in 2.216 s synthesis wall time without playback. The initial implementation launches the verified CLI once per utterance and is not streaming; latency and perceived naturalness are not guaranteed. Models are not streamed or sent to an API. User acceptance of playback/naturalness and hardware-specific latency remains required.
