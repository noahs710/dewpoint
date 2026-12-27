# Dewpoint

**Local-first desktop companion for Puffco Peak Pro, Peak Pro Proxy and CARTA — rebuilt in native Rust on the [Rune](https://github.com/anomalyco/rune) UI framework.**

No account, no cloud, no telemetry. Your sessions, curves, profiles and settings stay in one JSON file on your PC.

```
Windows x64   ·   Rust + Rune (no egui in the active app)   ·   MIT License   ·   v1.0.0
```

![Dewpoint Control Deck](docs/screenshots/rune/01_dashboard.png)

> Screenshots are real Rune renders of the app in its device-free preview mode. Device telemetry shown in fixture captures (scores, profiles, themes) is synthetic.

## Download

| | |
|---|---|
| **[Dewpoint-Setup.exe](https://github.com/noahs710/dewpoint/releases/latest/download/Dewpoint-Setup.exe)** | Recommended. A small installer that downloads the latest signed release from GitHub Releases, verifies it and puts Dewpoint on your PC. |
| **[Portable ZIP](https://github.com/noahs710/dewpoint/releases/latest)** | `Dewpoint-<version>-windows-x64.zip`. Extract the whole archive to a writable folder and run `Dewpoint.cmd`. Close any other Dewpoint build first. |

- Requires Windows 10/11 x64 and Bluetooth LE for device connections. If Windows reports a missing `VCRUNTIME140` DLL, install the [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist).
- The portable ZIP ships launchers for each mode: `Dewpoint.cmd` (normal app, real engine and your existing data), `Dewpoint-Isolated-Data.cmd` (normal app with a separate test Store), `Device-Free-Preview.cmd` (read-only UI, no Store/Bluetooth/services) and `Simulator.cmd` (temporary in-memory virtual device).
- Keep a backup of `%APPDATA%\Dewpoint\store.json` (or your `DEWPOINT_DATA_DIR` folder) before switching builds. Do not run two Dewpoint builds against the same data folder or device at the same time.

## What is Dewpoint?

Dewpoint is an independent, local desktop control deck for Puffco devices. It talks to a Lorax-protocol **Peak Pro** or **Proxy** over Bluetooth LE, shows live chamber telemetry, and drives sessions, heat curves, flash profiles and the device's Mood Lights LED — plus a session history with automatic scoring, achievements and a local REST/WebSocket API.

Version **1.0.0** is the Rune rewrite: the entire desktop UI is built from Rune-native elements and view models instead of egui. The original Rust core, API and voice crates are reused unchanged. The previous egui frontend (`crates/dewpoint-desktop`) stays in the repository for reference and rollback, but is not part of the 1.0.0 release package.

## Features

- **Control Deck** — live chamber temperature, target, heater state, battery and charging; Start / Stop / Boost, fine temperature and time tuning; a four-slot flash profile grid, recent activity, daily challenge and session heat curve.
- **Heat Curve Studio** — piecewise temperature-over-time curves (350–590 °F, 0–120 s, up to 24 keyframes, Linear / Smooth / Hold segments), built-in presets, keyframe editing, signed `DEW1-` share codes, and a Dynamic Thermal Governor that steps the device through a curve with readback checks, a 600 °F emergency cutoff and scratch-slot restore.
- **Flash Profiles** — edit and save the four on-device profile slots (name, temperature, duration, vapor intensity, boost, LED colour and native mood where the device format supports it).
- **Mood Lights** — 15 effects, 12 palettes, 24 scenes, 8 built-in shows, a custom show editor, local schedules, session glow, stealth mode and on-device lighting program upload where compatible firmware accepts it.
- **Session History & Achievements** — every scored session with its temperature trace, score breakdown, grades, tags and XP; 33 achievements across categories; deterministic Daily Challenges with streak and reroll.
- **Appearance** — 16 locally persisted themes, independent main-window and HUD opacity, adjustable glass tint and reflections.
- **Device-aware settings** — Settings and profile rows adapt to the connected family: Peak Pro vs Proxy fields, and CARTA read-only telemetry rows with no write controls. The connected family and last-used preferences are remembered in the local store.
- **Command palette & shortcuts** — `Ctrl+K` palette, `Ctrl+1`…`Ctrl+8` page jumps, `Ctrl+Alt+H` HUD toggle, `?` shortcut sheet, `Esc` to close.
- **HUD overlay** — a frameless, always-on-top glass card with Full / Compact / Tiny / Micro layouts that reflow as you resize it.
- **Voice control (optional)** — offline Windows speech recognition with a selectable wake word (Dewpoint, Dewp, Dab AI) and a configurable phrase window (1.5-10 s, default 4 s) that arms the engine for a follow-up command. Commands cover sessions, temperature and time changes, profiles, curves, lantern, scan, disconnect, tabs, HUD placement and mute. Off until started; `DEWPOINT_NO_VOICE=1` disables it.
- **Optional local services** — a loopback-only REST + WebSocket API on `127.0.0.1:8137` (OpenAPI 3.0 at `/api/openapi.json`) and Windows speech control. Both are explicit choices, off until you start them.
- **Optional local AI (ears + sight)** — on-demand local Whisper speech (ears) and SmolVLM vision (sight) runtimes and models (~360 MB total) installed and SHA-256 verified into `%LOCALAPPDATA%\Dewpoint\ai` (override with `DEWPOINT_AI_DIR`). Off by default; status, install, uninstall and enable/disable via `dewpoint-ai-cli`. Not required for normal device control.
- **CARTA 2 / CARTA Sport monitor (experimental)** — read-only telemetry compatibility path. The only write is a UTC clock-sync handshake after subscribe; no CARTA heat, profile, preset or LED settings are changed. First-try improvements: a UTC clock-sync handshake sent right after subscribe, tolerant advertisement and status parsing, up to 3 read retries, a 6 s scan settle window, and per-run `CARTA-report.txt` log events (`HandshakeSent`, `HandshakeFailed`, `ReadFallback`, `ReadFailed`, `ReadNoStatus`, `FirstStatus`, `Streaming`, `StatusExpired`, `LinkLost`).

### Screenshots

| | |
|---|---|
| ![Appearance themes](docs/screenshots/rune/02_appearance.png) Appearance — 16 themes, glass and opacity | ![Mood Lights](docs/screenshots/rune/03_lantern.png) Mood Lights — scenes, effects and shows |
| ![Flash Profiles](docs/screenshots/rune/04_profiles.png) Flash Profiles | ![Session result](docs/screenshots/rune/05_result.png) Session result card |
| ![Heat Curve Studio](docs/screenshots/rune/06_curves.png) Heat Curve Studio | ![Control Deck live](docs/screenshots/09_dashboard_live.png) Legacy egui capture of a live Control Deck (reference only) |

More captures and the parity notes live in [docs/](docs/) and [rune-parity/](rune-parity/).

## Signed automatic updates

Dewpoint 1.0.0 includes a built-in updater. On Windows it checks GitHub Releases shortly after launch and then every 12 hours. **Settings** shows the update state, a **Check now** button and, once a package has been downloaded and verified, **Install and restart**.

Updates are signed. The app pins an Ed25519 public key and downloads `latest.json` plus the release package from:

```
https://github.com/noahs710/dewpoint/releases/latest/download/latest.json
```

The manifest signature is verified against that key and the package SHA-256 is checked before anything is installed. A monotonic sequence number rejects replayed older manifests. Unsigned, tampered or older packages are never installed; the updater stays on the current version and reports the failure.

## Safety and hardware status

Dewpoint controls a heating device. Read this before using it with real hardware.

- **This is a supervised release candidate for physical hardware.** Core telemetry and device commands were exercised in software tests and in an in-process simulator; the full Rune app has been built, launched and exercised headlessly and with isolated data. **No heating session has been run on real hardware by this project.** Physical controls still need controlled acceptance on your own device. Check the device and its own indicators before relying on any control.
- **Verified on hardware so far (read-mostly):** Peak Pro firmware 0.0.40 (identity, live temperature/target/state/battery, profiles, one harmless LED write) and Peak Pro Proxy firmware 0.0.7 (scaled integer fields, profiles, live telemetry). Pre-Lorax Peak Pro is detected but unsupported.
- **Curve runs, session controls and device LED programs** are verified on the simulator and through the API only. The device can acknowledge an LED program and still render something else.
- **CARTA 2 / Sport** support is read-only and experimental; physical CARTA units have not been verified. The only write is a UTC clock-sync handshake after subscribe; do not expect CARTA heating, profiles or firmware features.
- **Software cannot certify a heating appliance.** The Dynamic Thermal Governor keeps the safe range at 350–590 °F with an emergency cutoff at 600 °F and restores scratch slots, but you remain responsible for supervising any physical run. If something looks wrong, press Stop or power the device off.
- Local-first by design: the API binds to `127.0.0.1` only, no data is uploaded, and online dictation (which uses Windows online speech) is not part of the 1.0.0 Rune build.

## Build from source

Prerequisites: Windows x64, Rust 1.98 or newer (edition 2024), Git. The vendored Rune SDK pins Rust 1.99.1 in its own `rust-toolchain.toml`; local patches in `rune-preview/` make it build with Rust 1.98 as well.

```powershell
# Rune-native Dewpoint (the 1.0.0 app)
cd rune-preview
cargo build --release          # binary: dewpoint-rune-preview.exe
cargo test                     # Rune UI, model, updater and parity tests

# Legacy egui app and shared workspace (reference / rollback)
cd ..
cargo build -p dewpoint-desktop --release   # binary: dewpoint (egui)
cargo test --workspace
```

The release package renames `dewpoint-rune-preview.exe` to `dewpoint.exe` and wraps it in the launchers described above. See [rune-parity/package_rune_preview.py](rune-parity/package_rune_preview.py) and [installer/](installer/) for the packaging and installer sources.

### Launch modes

| Command | Behaviour |
|---|---|
| `dewpoint.exe` (release build) | Normal app: opens your Dewpoint Store, explicit Scan/Connect only, no automatic device actions. |
| `dewpoint.exe --live` | Same live app, stated explicitly (used by the launchers). |
| `dewpoint.exe --preview` | Device-free preview: no Store, no Bluetooth, no services, no hardware commands. |
| `dewpoint.exe --simulator-memory` | Temporary in-memory virtual device; changes vanish when the window closes. |
| `dewpoint.exe --native-alpha-preview` | Inert native transparent-window experiment (no Store or device access). |
| `dewpoint.exe --version` | Print the build version. |

Debug builds with `--snap` capture headless fixtures and are not part of normal use.

### Data location

Settings, sessions, curves, achievements and updater state live in `%APPDATA%\Dewpoint\` (`store.json`, `updates.json`). Override the folder with `DEWPOINT_DATA_DIR`. Writes are atomic; an unreadable store is kept as `.corrupt` before a fresh one is created. Data from the old DabAI name is picked up automatically.

Useful environment variables: `DEWPOINT_BUILD_VERSION` (overrides the version reported by the binary and updater), `DEWPOINT_DATA_DIR`, `DEWPOINT_API_PORT` (default 8137), `DEWPOINT_NO_API=1`, `DEWPOINT_NO_VOICE=1`, `DEWPOINT_NO_TRAY=1`.

### Repository layout

```
rune-preview/          Rune-native app (v1.0.0): src/, assets/, Cargo.toml/lock
rune-preview/sdk/      Vendored Anomaly Rune SDK (upstream rev fe9b5cfd, local patches applied)
rune-preview/*.patch   Local SDK patches (Cargo 1.98 compat, HUD window border)
crates/dewpoint-core/  Lorax BLE protocol, codecs, engine, curves, lantern, scoring, store, simulator
crates/dewpoint-voice/ Windows speech recognition and command parser
crates/dewpoint-api/   axum REST + WebSocket server
crates/dewpoint-desktop/ Legacy egui frontend (reference only)
installer/             Small Dewpoint-Setup.exe bootstrapper
rune-parity/           Packaging, parity tests, protocol and migration notes
.github/workflows/     Automated release: build, sign, publish on version bump
docs/                  Audits, protocol notes, design notes and screenshots
```

### Vendored Rune SDK

The UI runs on [Anomaly Rune](https://github.com/anomalyco/rune), pinned at commit `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` and vendored under `rune-preview/sdk/` so the repository builds offline. Two documented local changes are applied on top of that revision:

- `rune-preview/sdk-cargo-1.98-compat.patch` — default-feature overrides in the SDK workspace manifest and an explicit workspace path for `rune` so Rust 1.98 accepts the nested layout.
- `rune-preview/sdk-windows-border.patch` — `WindowsWindowOptions::hide_native_border`, used to suppress the DWM accent border on the custom HUD window.

No other SDK source differs from upstream. Rune is MIT licensed; its licence and third-party notices ship with the release ZIP.

## Releases and version bumps

Releases are automatic. **To ship a new version:**

1. Bump `version` in the same commit in [`rune-preview/Cargo.toml`](rune-preview/Cargo.toml) and [`installer/Cargo.toml`](installer/Cargo.toml) — for example `1.0.0` → `1.0.1`. The release script refuses to run if the two versions differ.
2. Commit and push to `main`.
3. GitHub Actions compares the source version with the latest published release. When the source is newer it builds the Rune app and installer, runs the tests, signs `latest.json` with the repository secret `DEWPOINT_UPDATE_SIGNING_KEY`, creates tag `vX.Y.Z` and publishes a GitHub Release with `Dewpoint-Setup.exe`, `Dewpoint-<version>-windows-x64.zip`, `latest.json` and `SHA256SUMS`. If the tag already exists, the run is skipped.

Installed copies pick the release up through `releases/latest/download/latest.json` on their next check; the running app's **Check now** button does the same immediately. The signing secret never leaves GitHub Actions; only the matching public key is compiled into the app.

## Credits and disclaimer

Dewpoint is an independent community project, formerly named DabAI. It is **not affiliated with, endorsed by, or supported by Puffco**. Puffco, Peak Pro and Proxy are trademarks of their respective owner. Protocol knowledge comes from the Puffco reverse-engineering community, including puffsn0w / Puff Studio, puffco-py and OpenCarta (CARTA protocol reference).

UI framework: [Anomaly Rune](https://github.com/anomalyco/rune) (MIT). Fonts: Inter, Space Grotesk, JetBrains Mono and Phosphor icons, redistributed under their own licences in the release package.

## License

MIT — see [LICENSE](LICENSE). Security reports: see [SECURITY.md](SECURITY.md).
