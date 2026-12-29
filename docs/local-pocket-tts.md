# Pocket TTS 18M provider
Optional local voice output for Dewpoint; install only through an explicit owner action. Existing Kokoro packages and preferences are preserved separately. The provider uses the official fixed Michael English voice and never accepts custom reference audio or a custom model. Model, conditioning and tokenizer are unchanged. The production implementation does not start an HTTP listener, does not capture audio, and does not play audio itself.

## Pinned package manifest
Upstream: [Kyutai Pocket TTS v4.0.2](https://github.com/kyutai-labs/pocket-tts/releases/tag/v4.0.2), source 5d508edee5daec438dbbed2c5714b55aaa49f751. The released Windows x64 archive identifies the executable as 4.0.1. Runtime MIT license retained unchanged. Model and conditioning from [Pocket TTS without voice cloning](https://huggingface.co/kyutai/pocket-tts-without-voice-cloning/tree/a7056f505a4a8ca72d8b5fb1440071d6f1a35739), CC BY 4.0; tokenizer revision 08ffc58775e62aad9409511b9591c9af626270f3. Source voice is upstream Michael (VCTK p360), see [Kyutai preset voice catalog](https://huggingface.co/kyutai/tts-voices) and [VCTK corpus](https://doi.org/10.7488/ds/2645). Attribution and original notices retained.

| Download | Bytes | SHA256 |
|---|---:|---|
| pocket-tts-4.0.1-x86_64-pc-windows-msvc.zip | 7,915,949 | db301fa2fc146f9e7c05a2e14338ff7080cd0a6fd0611a7e80d3915f33726623 |
| model.safetensors (English 18M 2026-10) | 111,728,528 | 599329dcea2f2a8d17b575e1c6e11b78822453c9073040d55c26faadf4883188 |
| michael.safetensors | 4,753,816 | 627bab18bea38ae88ef20759a70326aaa43f13d6d6c38750bfd22f5e7db4246f |
| tokenizer.model | 59,339 | d461765ae179566678c93091c5fa6f2984c31bbe990bf1aa62d92c64d91bc3f6 |

Total downloads: 124,457,632 bytes. The selected runtime is Windows x64 with x86-64-v3 CPU support; installation, verification and execution fail closed on unsupported processors or missing OS AVX support. No compatibility fallback binary is silently downloaded. Runtime ZIP members checked after extraction:
- pocket-tts.exe: 22,132,224 bytes, SHA256 a18c7a1e366629db14e679d8751af79fd9373168d35b37093324699897e2d36a.
- LICENSE: 1,046 bytes, SHA256 36516aefdc84c5d5a1e7485425913a22dbda69eb1930c5e84d6ae4972b5194b9.
- Added MODEL-NOTICE.txt: 1,078 bytes SHA256 c2ca1245b7b50b5eaf86bdc2bbe74784683e62a7865c7b0110a2643ddde78108.

Installed provider contains a flat, six-member verified bundle in `tts-pocket-18m-v4/bundle`. The installer stages and verifies files before promotion; prior repair bundles are retained, not silently overwritten. Model weights are never downloaded during speech synthesis; all loaded paths originate in the verified bundle. The local runtime uses exactly the source config for English 18M with local absolute paths and f32 CPU inference. The provider passes the pinned voice state, disables fallback cache credentials/network endpoints and never starts a server. CLI synthesis is time-bounded and cancellable, accepts only a bounded plain-text request and permits only validated 24k mono PCM16 WAVs; the output path must be new. No device actions are performed by the speech provider.

## CPU evidence
Four logical CPU test affinity; original neutral text: "Dewpoint is connected. Battery is at seventy-five percent." Twelve isolated Pocket WAVs (18M and full, both f32 and q8, one cold and two warm each) contained valid 24k mono PCM16 and no clipping; a separate local Nemotron recognizer recovered all words in all twelve (ignoring punctuation and hyphenation). This is an intelligibility screen, not an objective naturalness comparison. Owner preferred the 18M f32 sample.

| Model | Cold whole WAV | Warm first PCM received | Warm nontrivial PCM signal | Warm full WAV |
|---|---:|---:|---:|---:|
| 18M f32 | 637 ms | 52-62 ms | 83-122 ms | 486-489 ms |
| 18M q8 | 564 ms | 52-71 ms | 88-111 ms | 473-499 ms |
| Full English f32 | 1415 ms | 155-158 ms | 240-246 ms | 1051-1286 ms |
| Full English q8 | 1347 ms | 135-143 ms | 251-258 ms | 1035-1132 ms |

Warm research measurements used the upstream server temporarily bound to loopback, measured arrival of audio bytes and first signal exceeding absolute PCM16 amplitude of 200; no speaker or microphone, so this is not actual audible wall latency. Every temporary server was stopped. The production one-shot Rust API separately verified the exact staged artifact checksums, synthesized a 4.84s WAV in ~320ms after verification in one device-free harness run, and refused overwrite. SHA validation took 2.6s in that debug harness and should run in the background once per activated verified bundle, not per response.

## Resident worker investigation
The upstream executable supports one-shot stdin-to-EOF, or streaming stdout WAV, but not a resident stdin service. Its only built-in resident option is unauthenticated HTTP; that is intentionally not used in production. A private worker can use the exact upstream Rust wrapper and its lockfile, retaining one model and conditioning state on activation, consuming bounded/framed text requests, emitting short PCM frames through inherited pipes, and canceling/discarding stale generations on mute. Parent owns process lifecycle: start lazily while enabled, one model per provider, kill and release on mute/disable/provider switch/shutdown; no background server or extra recording.

Source pin for the official wrapper's underlying ptts dependency: Git `gabrieldemarmiesse/xn-ptts` revision `7efa26973f81bba42cf2ace8da2c1eb9b605d54d`. The underlying library declares Vulkan/CUDA features, but the shipped Pocket wrapper uses CPU-only generic backend and rejects non-CPU selection. No GPU/VRAM provider is claimed or enabled without a validated exact-model implementation on actual adapters; CPU is the proven fallback.

Research artifacts (not shipped): `work/tts-pocket-eval/` scripts, JSON timing/PCM verification, WAVs, and source-only resident PoC.

Private resident proof: exact upstream `v4.0.2` source commit `5d508edee5daec438dbbed2c5714b55aaa49f751`, upstream lock SHA256 `16295a615881e58b85bf9f4fc0ab7366ac9aeae89cbbdc2737d0440736c874c6`, private stdio-only entry patch SHA256 `59691a0d24f308e933c1435689a484440b2a81f4ee9c233c3613c467c4baa632`. The local release helper (19,615,232 bytes, SHA256 `f7dd9d23f5ad1fcb9151c701d8f47b765c813be8d0504e6d85db8f4957883ba2`) loaded the exact approved fixed voice once; two requests in the same process returned initial PCM at 52 / 26 ms and full PCM at 487 / 416 ms. A separate actual Rust adapter test returned initial PCM at 11.6 / 15.7 ms, full generation at 101 / 196 ms for shorter neutral utterances, rejected stale/cancelled output, and successfully created a fresh resident after cancellation. These are decoder/output-pipe measurements, not audible or microphone-to-response timing. No speaker or microphone was used.

The local candidate package may include this independently hash-pinned private helper with an explicit complete dependency notice manifest (370 compiled dependency versions, 652 exact notice files, manifest SHA256 `fffbe902a22e95f99846545546fd4d5617e24b84cc46c384d1135ef97e5222a8`). The notice tree retains exact source/lock/patch and build recipe for reproducibility. It does not contain model weights. Public CI must build and re-verify its own helper from pinned source, update the helper pin with the signed release, and verify updater packaging; no locally built helper is automatically trusted for public release.

## Source-controlled reproduction gate

The exact upstream lock, MIT license and resident entrypoint patch are now committed under `rune-parity/pocket-resident/` rather than relying only on the local notice directory. A pinned upstream ZIP can be prepared without downloads or execution:

```powershell
python -B rune-parity/prepare_resident_pocket.py <pinned-source.zip> work/pocket-resident-source
```

It verifies the archive, lock, license, original and patched entrypoint SHA256, refuses existing destinations, and rejects unsafe archive members. The one known upstream documentation symlink is flattened to its exact `../README.md` text on Windows (never followed or created). The local cached upstream archive passed this preparation gate. Four device-free Python tests exercise pins, unsafe paths/link payloads, case collisions and rejection without overwriting.

This is source preparation only. The build recipe is in `rune-parity/pocket-resident/BUILD-RECIPE.md`. Public CI must still independently build and pin the resulting executable, collect complete notices for the compiled dependencies and include it in the signed updater payload before advertising the resident helper as publicly supplied. The official pinned one-shot provider remains distinct. The previously released one-executable package receipt remains supported; the optional two-executable receipt now admits only the pinned resident helper plus its exact notice manifest and verified notice content. The actual 985-file retained candidate passed the updated root-admission function in a read-only standalone witness; six updater-policy and five installer-filesystem fixtures passed, including helper tampering and backup preservation. No installer or updater was run on the user installation.

## Isolated Vulkan F32 research (not production)

The exact upstream Pocket wrapper and pinned xn-ptts/xn sources were adapted in a separate research directory for Vulkan F32 compute with explicit physical-device identification and mandatory mapped device-local memory (no host-only fallback). The isolated helper compiled and ran one same-seed neutral 2.08-second sentence on RX 9060 XT. Resident CPU ready 92.6 ms, first PCM 14.0 ms, whole generation 108.2 ms; Vulkan ready 315.1 ms, first PCM 417.3 ms, whole generation 957.3 ms. Dedicated WDDM usage was 141,438,976 B at readiness and 645,586,944 B after generation (sampled process-local usage, not guaranteed instantaneous peak); strict allocator's device-local buffers rose from 124,766,720 to 561,432,576 B. Both waveforms had 49,920 samples, no clipping, and correlation 0.9999999983; isolated CPU ASR recovered the same neutral sentence. Both child processes were reaped. This demonstrates genuine device-local GPU compute but **does not justify GPU acceleration for Pocket**: CPU was ~30x faster to first PCM and ~8.85x faster overall in the bounded test. Keep the production resident CPU model; no GPU switch promoted. No speaker, microphone or physical device operation was performed.
