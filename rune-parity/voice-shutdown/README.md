# Dewpoint checked voice shutdown (isolated candidate)

No active project source was modified. `voice-shutdown.patch` applies to the current `crates/dewpoint-voice/src/engine.rs`, `lib.rs`, and `crates/dewpoint-desktop/src/app.rs`. `git apply --check --no-index rune-parity/voice-shutdown/voice-shutdown.patch` passed from the DabAI root.

## Problem and contract

The existing `Inner::stop` takes the join handle, waits at most 3 seconds, then drops/detaches it on timeout and calls `finish_stop` regardless. `worker_loop` also calls `finish_stop` before the backend is destroyed. Old `DabApp::start_voice` drops the previous owner and starts a replacement even if cleanup timed out. A logical mute status also claims microphone release before the worker returns.

The candidate adds `VoiceEngine::stop_checked() -> VoiceStopReceipt` (`NotSpawned`, `Joined`, `TimedOut`, `InProgress`, `WorkerPanicked`). Only `NotSpawned`/`Joined` are `verified_released()`; this verifies thread completion and normal destruction of worker-owned backend, not an independent OS microphone indicator. A timeout retains the JoinHandle for a later explicit stop retry; concurrent stop cannot claim Off, a panic is unconfirmed, and late callbacks cannot resurrect Listening after stop. `stop()` and Drop still exist for compatibility, but neither is sufficient evidence on its own if a caller ignores the receipt. `set_muted` requests release asynchronously, does not assert immediate backend release. Worker loop publishes the later completed mute detail; checked stop publishes Off after join only.

The isolated egui caller patch clears queued voice commands before stop, retains the previous owner/status on unconfirmed release, refuses a replacement, and prevents automatic retry loops. Future Rune `service_lifecycle` should map only verified receipts to `StopEvidence::VerifiedReleased`; otherwise keep ownership and block restart. Do not open the new device/config until a normal stop receipt. Existing backend code and all commands are unchanged; no process-wide singleton is introduced, so other future callers must honor the checked contract themselves.

## CPU-only fixture

`cpu_fixture.rs` compiles candidate `engine.rs` with original parser and types. Windows backend factories are intentionally inert panic stubs and never invoked by tests; actual engine test backend uses a controlled fake worker. No microphone, OS audio endpoint, networking, Store, or physical device is opened.

From the DabAI project root (existing dependency artifacts, no Cargo build):

```powershell
$dep='C:\xb\debug\deps'
$tokio=(Get-ChildItem $dep -Filter libtokio-35c780fa7356998a.rlib).FullName
$serde=(Get-ChildItem $dep -Filter libserde-*.rlib | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
$tracing=(Get-ChildItem $dep -Filter libtracing-*.rlib | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
$json=(Get-ChildItem $dep -Filter libserde_json-*.rlib | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
$out=Join-Path $env:TEMP ('dewpoint-voice-stop-'+[Guid]::NewGuid().ToString('N')+'.exe')
rustc --edition 2021 --test -A dead_code rune-parity/voice-shutdown/cpu_fixture.rs -L dependency=$dep --extern tokio=$tokio --extern serde=$serde --extern tracing=$tracing --extern serde_json=$json -o $out
if($LASTEXITCODE -eq 0){& $out --quiet}
```

Verified: **75 passed, 0 failed** in 3.04 s. New tests cover slow worker timeout and retry, late callback, concurrent stop lock, worker panic, never-spawned, and a deliberately blocked backend destructor (no Off until release and join). Existing parser/type/mock lifecycle tests also passed. The isolated legacy caller candidate parsed with rustfmt; full actual Windows backend/desktop Cargo compile and microphone/resource acceptance remain separate. No active source changes were applied.
