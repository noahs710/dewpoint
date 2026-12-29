# Qualified local Whisper Vulkan acceleration

This local 1.5 development candidate exposes Auto, CPU and GPU in Settings > Voice & AI > Local AI. Stop the microphone before changing the speech hardware preference or model. On the next explicit Enable voice action, Auto checks the selected model's private qualification, the exact pinned optional runtime bundle, the physical GPU/driver identity and fresh dedicated memory budget. It reports GPU only after loading the model on the verified Vulkan backend, validating weight placement and completing a discarded synthetic prewarm. No prewarm transcript reaches voice routing. Auto may fall back to CPU before capture starts; explicit GPU selection fails if the checks fail. CPU remains the proven general fallback. Small Accuracy and file transcription are CPU-only in this candidate; Pocket TTS and Kokoro are independently CPU-only output providers.

## Local measured qualification

Exact [whisper.cpp b5907](https://github.com/ggml-org/whisper.cpp/releases/tag/b5907) source, commit `5eaee0cc9024eb9e9a99469199920c8b7f5cb9ec`, built with the Vulkan SDK on the development Windows x64 PC (AMD RX 9060 XT 16 GB, Ryzen 7 7700X). No drivers installed or modified. Each isolated model decoded a neutral 1.945-second synthetic phrase three times on the same resident CPU and GPU contexts. All transcripts matched. These measurements exclude microphone endpointing, Bluetooth, app routing, and spoken reply output.

| Selected model | CPU first | GPU first (cold pipeline) | CPU warm median | GPU warm median | Sampled peak dedicated VRAM |
|---|---:|---:|---:|---:|---:|
| Tiny Fast Q8 | 410 ms | 2,013 ms | 410.6 ms | 39.5 ms | 258.4 MiB |
| Base Balanced F16 | 795 ms | 2,199 ms | 779 ms | 40.7 ms | 363.1 MiB |

The Base timing was approximate due to minor concurrent package compression. These are single-machine, small synthetic workloads; no general cross-vendor or Small/long-utterance performance claim. The exact Base native app decoder path independently passed prepare, placement, discarded prewarm, and fresh post-prewarm budget check; next synthetic inference was 40.47 ms with valid token evidence. GPU startup cost makes resident model reuse essential.

Dedicated memory was sampled from the same process via Vulkan device identity/LUID and DXGI adapter match. Sampling does not establish an instantaneous worst-case peak; reserve includes 25% margin plus 128 MiB and requires at least 2 GiB current budget headroom and a small fraction of actual dedicated/current budget. The qualified reserves (Tiny 472,880,128 B; Base 610,178,048 B) are distinct from measured allocations.

## Optional runtime and private qualification

Development runtime contains exactly 17 pinned files, 53,885,291 B, under `DEWPOINT_AI_DIR/bin/whisper-vulkan`; it does not replace the CPU runtime. Manifest SHA256 `f157027edfadc8812d859da3d5825a699665ebbc8069876528b3876c121768d3`, GPU library SHA256 `cbcbf3172bac93e648976feb9568eeb0633f0665efe2f1ed9141a3240ce0ec5b`. The runtime includes an independent witness DLL, upstream MIT notice and deterministic neutral PCM prewarm. The source witness is in `rune-preview/native/vulkan_witness.cpp`; normal Rune builds do not require a Vulkan SDK.

Development build used MSVC 19.52, Visual Studio 18 2026 x64, Vulkan SDK 1.4.363.0 with `glslc` and SPIRV-Headers. Configure exact source with CMake `-DBUILD_SHARED_LIBS=ON -DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON -DGGML_NATIVE=OFF -DGGML_VULKAN=ON -DGGML_CUDA=OFF -DGGML_HIP=OFF -DGGML_SYCL=OFF -DWHISPER_BUILD_EXAMPLES=ON -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF`, use Release x64. Keep build paths short on Windows to avoid nested shader-generator MSVC path limits. `vulkan_witness.cpp` is a separately compiled x64 DLL linked to Vulkan loader and DXGI. Reproducibility and dependency licensing must be independently checked before a public bundle is signed.

The separate private file `voice-vulkan-qualification.json` binds the exact runtime/driver/device and model digest, recorded measured peak, reserve, budget, completed runs and measurement time. It must never be distributed as a public hardware identifier or guessed from a marketing name. The app expires qualification after 30 days and checks identity, budget and placement every GPU startup. Changed/missing/mismatched runtime or driver evidence fails closed. The local development bundle and qualification remain separate from publicly distributed app files: public GPU support requires a reproducible official or independently signed build, artifact licensing and per-device qualification flow. No automatic downloads, hardware probing or microphone access occurs merely by viewing the settings.
