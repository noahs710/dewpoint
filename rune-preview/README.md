# Dewpoint Rune migration preview



This is an independent, **device-free preview** of the native Rune rewrite, not a replacement for the installed application. It uses the real Dewpoint core types and a `CoreBridge::preview()` default snapshot. Named fixture scenes supply synthetic data in memory. No user store, device profile, microphone, BLE connection, or live heating session is opened. All eight pages use Rune-native view construction and actual core-derived snapshot models. Default launch is inert; explicitly supplying --simulator-memory alone initializes a temporary in-memory engine owner, never auto-connects, and rejects combined capture/scene flags. No actual user Store is used in default preview, captures, or automated tests. The strict single `--live` branch is currently compile-only in development; it opens the user Store only when intentionally invoked by the user, with no automatic scan or connection. Do not replace the installed legacy app.



## Dependency provenance



- Anomaly Rune https://github.com/anomalyco/rune, `dev` revision `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (local path `sdk/crates/rune`, package `rune` 0.0.1; crates.io snapshots are named `rune-ui`).

- `sdk-cargo-1.98-compat.patch` modifies only the scoped SDK checkout: ten workspace dependency default-feature overrides and an explicit Rune workspace path for the nested Dewpoint/Cargo layout. Rust 1.98 rejects the original inherited override; the explicit workspace path prevents resolution from selecting Dewpoint's outer workspace when the core dependency is added. No original legacy manifest changed.

- UI assets load original Inter, Space Grotesk, JetBrains Mono, and Phosphor regular/fill copied from the existing egui-phosphor font package with licenses. `palette.rs` copies all sixteen theme tokens and `background.rs` caches source-derived gradient vertices; interpolation differs from egui's triangle mesh. Exact screenshot/functional parity is not yet claimed.

- This preview links `dewpoint-core` and Tokio but does not link egui or eframe. The `CoreBridge` uses the real engine only when explicitly attached by an app owner; default build never attaches it.



## Commands (PowerShell, from this directory)



```powershell

$env:CARGO_TARGET_DIR = 'W:\Dewpoint-Offline\rune-preview-target'

cargo check --all-targets --jobs 4

cargo test --jobs 4

cargo build --jobs 4

$env:RUNE_CPU_FIRST = 'only'

& "$env:CARGO_TARGET_DIR\debug\dewpoint-rune-preview.exe" --snap aurora.png --scale 1.25

& "$env:CARGO_TARGET_DIR\debug\dewpoint-rune-preview.exe" --snap fixture-dashboard.png --scene fixture-dashboard --scale 1.25

```



Use the debug build for `--snap` (Rune's `devtools` feature gates CLI capture in debug; release requires `tooling`). The first lean build unexpectedly attempted native DX12 and returned `D3D12CreateDevice: The parameter is incorrect`; the exact physical-adapter failure is not attributed. The app-owned debug launcher now applies `WGPU_VALIDATION=0` only to its private child when no explicit validation override is present; CPU-only mode is unchanged. Latest exact frozen headless captures verify the AMD Radeon RX 9060 XT via wgpu/DX12. Aurora GPU versus CPU was 0.0666/0.0976/0.0967 mean absolute per-channel RGB difference (0–255 scale; 1800x1125). No driver changes, Windows desktop alpha verification or GPU-performance claim.



## Implemented and deliberately disabled



- All eight route layouts; sixteen palette preview selection/reset; authoritative read-only model data; shell navigation, keyboard command palette, local shortcut/dialog and device-picker preview; history/achievement local filters and row selection; local curve draft editing with real name/description text input and preview-only settings/daily operations recorded through correlated bridge receipts. Recorded preview actions do not mutate the authoritative core snapshot. Physical session/boost/heater/lighting application and BLE actions are not enabled in this preview.

- Owned temporary simulator curve Save/Delete are independently verified through actual pointer input, correlated post-ack/current snapshot receipts and explicit owner shutdown. Production and physical-device write flows still require real storage ownership and physical-device validation. Profile name/color/mood editing, simulator canonical flash Save/Select and LED Start/Stop, owned theme selection/reset and opacity setting commits are verified; mood support is governed by actual encoder capability, not presumed. Native caption/resize intent hooks are integrated and tested in headless Runtime, but actual Windows native lifecycle/GPU transparency remains unverified. Native HUD secondary-window open/close and local appearance opacity controls are tested through headless Runtime. Actual Windows tray registration, native transparency, voice/API lifecycle, complete interactive parity and live physical-device verification remain incomplete. Do not replace the existing installed build until all function/visual parity gates pass.

- Snapshots: `shots` is the initial mock v1 (all 8 routes and palettes); `shots-v2` is geometry-refined mock; `shots-bound-direct` is actual snapshot-bound CPU rendering. JSON element trees accompany PNGs. `fixture-dashboard`, `fixture-achievements`, `fixture-curves`, and `fixture-settings` scenes contain clearly named synthetic test data, not the user's measurements or settings.



Latest verified frozen gate: 118/118 normal Cargo tests with binary SHA256 98F3F7233EE2F4BF146754D55EA04151DA6FA533C017319C02084DA4C2B4EFFD, archived with source and five PNG/JSON captures under W:\Dewpoint-Offline\rune-preview-gpu-live-compile-verified. Later source can differ; use the exact archived receipt for this gate.


## Current launch policy

- No flags: inert native Rune preview, no Store/device/services. Compiled GUI and headless captures do not replace installed egui release.
- `--simulator-memory` alone: temporary isolated virtual engine; explicit Peak/Proxy connect only, no physical discovery or services. Close consumes owner and reports core teardown receipt.
- `--live` alone: explicit user-owned native app; opens caller's default Store; no automatic scan/connect/API/microphone. Source-only physical capability verified by guard tests, not actual hardware. Physical controls require exact render identity, current guard and serialized core scoped recheck. Local history deletion requires full authoritative evidence and explicit confirmation. API and microphone are individually explicit; loopback API admits local programs' existing commands. Voice online recognition disabled, physical/persistent voice intent not automatically dispatched.
- `--native-alpha-preview` alone: inert native transparent-window request, no Store/device; paint-level main opacity and HUD glass-only opacity. Actual Windows desktop alpha remains unverified, default modes retain opaque fallback.
- Debug only: explicit `--snap` scenes and shared HUD fixture captures. `fixture-hud-simulator` requires debug `--snap --window dewpoint_hud --scene fixture-hud-simulator`, starts only a temporary virtual Peak, waits genuine accepted temperature watch sample, and shuts down. Do not execute live mode as a developer fixture.

Canonical local curve Save/Delete and import code operations use correlated action receipts; Share copies only on explicit clipboard acceptance. Export uses user-selected new JSON destination and refuses overwrite. Native tray is owned and enabled only when actual registration/host availability is observed; visible desktop tray/alpha testing remains pending. Checked API/microphone service shutdown precedes engine drain. External API, voice recognition, and physical device functionality were not actually started during development tests.

## Cumulative r2 behavior

A saved Heat Curve Studio run in explicit `--live` now opens a one-use confirmation of the exact saved curve and physical connection/profile/scratch/safety basis. The review expires after 30 seconds; the same captured scope is rechecked by the serialized core and physical register readback before starting. This path was tested only with synthetic guard assertions; no heating, physical BLE, or actual user Store was used. Preview and simulator cannot request it. Existing same-device scoped emergency Stop is used for a running curve; there is no unscoped Run/StopCurve fallback.

Mood Lights now includes local show step editing, names/rename/save/delete, time preview/schedule and preference controls. Actual Rune pointer tests exercised local drafts and temporary in-memory virtual Peak catalogue/schedule readback with heating off. Real hardware effects are not verified. The prior r1 executable and ZIP remain unchanged.
