# Dewpoint

**Local-first desktop companion for Puffco Peak Pro, Puffco Proxy, CARTA 2 and CARTA Sport — rebuilt in native Rust on the [Rune](https://github.com/anomalyco/rune) UI framework.**

No account, no cloud, no analytics upload. Recorded device telemetry, profiles, curves and preferences stay in local files on your PC.

```
Windows x64   ·   Rust + Rune (no egui in the active app)   ·   MIT License   ·   v1.5.0 (Connect)
```

![Dewpoint Control Deck](docs/screenshots/rune/01_dashboard.png)

> Screenshots are real Rune renders of the app in its device-free preview mode. Device telemetry shown in fixture captures (scores, profiles, themes) is synthetic.

## Dewpoint 1.5 — Connect

Connect 1.5.0 focuses on responsive connections, verified device capabilities, an adaptive HUD, local voice accuracy and connection diagnostics. All development happens on **main**. The signed stable download is published through the release workflow; check GitHub Releases for the currently available version. See [the Connect checklist](docs/1.5-connect-checklist.md) for scope and verified progress.

Optional spoken replies use [Pocket TTS](docs/local-pocket-tts.md) or the existing [Kokoro](docs/local-kokoro-tts.md) provider. Pocket is recommended for fresh users; existing verified Kokoro installations remain selectable. The public package uses CPU speech output on demand; resident Pocket streaming and the separately qualified Whisper Vulkan runtime remain optional development qualifications, not bundled public runtimes. The spoken model is independent of microphone recognition and must be explicitly installed. The local development [qualified Whisper Vulkan path](docs/local-whisper-vulkan.md) supports prewarmed Tiny/Base speech recognition with Auto/CPU/GPU preference, checked device placement and current memory reserve.

## Session history, settings & reports

**Settings** has searchable sections. The section menu stays beside the controls on wide windows and moves above them in a compact window. Use **General** for recording, startup and Bluetooth, **Hands-Free & AI** for speech, **Data & updates** for backups and recovery, or **Progress** for usage summaries and optional break reminders.

In **Session History**, open **Library** to find recorded telemetry by profile, date or device. The calendar uses local dates. Select a session for replay or a privacy review before saving an animated SVG under `reports`. Choose **+ Compare** on up to four sessions and open **Compare** to scrub their temperatures together. Saved groups refer to original session IDs.

**Reports** opens with a summary by default. Select **Show details** to inspect stability, battery, maintenance and supporting records. It compares local calendar weeks or months with the preceding 90 days. Select a daily bar to open its sessions. **Ask history** handles a limited set of offline questions such as “Most stable this month” or “Best score last week” and links to the supporting records. Missing chamber or battery history stays unavailable. Earlier scores keep their original algorithm and values.

On the disconnected Control Deck, the model name changes every 2.5 seconds. The names describe supported models. Only the device picker selects a device. Pairing help or reduced motion shows all four names together. CARTA support is experimental, with telemetry-only app controls and a UTC clock-sync handshake after BLE subscription. Advertised variants are hints, not verified marketed models. In-app status messages appear at the upper left. Hover over one to keep it visible or dismiss it without changing the underlying action.

## Download

| | |
|---|---|
| **[Dewpoint-Setup.exe](https://github.com/noahs710/dewpoint/releases/latest/download/Dewpoint-Setup.exe)** | Recommended. A small installer that downloads the latest signed release from GitHub Releases, verifies it and puts Dewpoint on your PC. |
| **[Portable ZIP](https://github.com/noahs710/dewpoint/releases/latest)** | `Dewpoint-<version>-windows-x64.zip`. Extract the whole archive to a writable folder and run `Dewpoint.cmd`. Close any other Dewpoint build first. |

- Requires Windows 10/11 x64 and Bluetooth LE for device connections. If Windows reports a missing `VCRUNTIME140` DLL, install the [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist).
- The portable ZIP ships launchers for each mode: `Dewpoint.cmd` (normal app, real engine and your existing data), `Dewpoint-Isolated-Data.cmd` (normal app with a separate test Store and AI directory), `Device-Free-Preview.cmd` (read-only UI, no Store/Bluetooth/services) and `Simulator.cmd` (temporary in-memory virtual device).
- Keep a backup of `%APPDATA%\Dewpoint\store.json` (or your `DEWPOINT_DATA_DIR` folder) before switching builds. Do not run two Dewpoint builds against the same data folder or device at the same time.

## What is Dewpoint?

Dewpoint is an independent, local desktop control deck for Puffco devices. It talks to a Lorax-protocol **Peak Pro** or **Proxy** over Bluetooth LE, shows live chamber telemetry, and drives sessions, heat curves, flash profiles and the device's Mood Lights LED — plus recorded session telemetry, achievements and a local REST/WebSocket API.

Dewpoint uses the Rune-native desktop UI introduced in 1.0.0, with shared Rust core, API and voice crates. The superseded egui frontend and one-time migration source snapshots have been retired from the active checkout; they remain recoverable from Git history.

## Features

- **Control Deck** — live chamber temperature, target, heater state, battery and charging; Start / Stop / Boost, fine temperature and time tuning; a four-slot flash profile grid, recent activity, daily challenge and session heat curve.
- **Heat Curve Studio** — piecewise temperature-over-time curves (350–590 °F, 0–120 s, up to 24 keyframes, Linear / Smooth / Hold segments), five editable shape starters (Level, Rise, Fall, Arch, Valley), a custom-first draggable keyframe editor, one-click checksum-protected `DEW1-` share codes, and a Dynamic Thermal Governor that steps the device through a curve with readback checks, a 600 °F emergency cutoff and scratch-slot restore.
- **Flash Profiles** — edit and save the four on-device profile slots (name, temperature, duration, vapor intensity, boost, LED colour and native mood where the device format supports it). Existing Peak XL values remain intact; new XL requires recognition of a compatible 3DXL chamber.
- **Mood Lights** — 15 effects, 12 palettes, 24 scenes, 8 built-in shows, a custom show editor, local schedules, session glow, stealth mode and on-device lighting program upload where compatible firmware accepts it.
- **Session History & Achievements** - new v3 records show observed thermal telemetry: valid temperature samples, coverage, target-band sample tracking, temperature spread, error, overshoot, recorded timer and power availability. These are device observations, not a user skill, draw-strength or material-extraction score. Earlier scores and earned rewards are preserved as legacy history; old heat/time-based challenges are retired. Missing or stale data is not a zero measurement.
- **Upcoming thermal grade (unreleased)** - a forgiving, playful device-temperature tracking grade with a reachable S+ for sufficiently observed stable tracking, not a measure of personal skill, inhalation or material extraction. It will not reward staying heated longer or consuming more. Short or incomplete traces with too little trustworthy data remain ungraded; no missing reading is treated as zero. Earlier scores and records stay intact. This is a development goal, not a feature of the published 1.5.0 build or a verified physical-device result.
- **Appearance** — 16 locally persisted themes, independent main-window and HUD opacity, adjustable glass tint and reflections.
- **Device-aware settings** — Settings and profile rows adapt to the connected family: Peak Pro vs Proxy fields, and CARTA read-only telemetry rows with no write controls. The connected family and last-used preferences are remembered in the local store.
- **Command palette & shortcuts** — `Ctrl+K` palette, `Ctrl+1`…`Ctrl+8` page jumps, `Ctrl+Alt+H` HUD toggle, `?` shortcut sheet, `Esc` to close.
- **HUD overlay** — a frameless, always-on-top glass card with Full / Compact / Tiny / Micro layouts that reflow as you resize it.
- **Voice control (optional)** — local Whisper speech recognition exclusively, with family-specific default wake words (Puffco for Puffco devices, Carta for CARTA), an optional custom phrase, and a configurable wake-only UI phrase window (1.5-10 s, default 4 s). Choose Enable voice in Settings to prepare the selected local speech tier (Base Balanced (~150 MiB including its runtime) for pristine Windows desktop setups; existing preferences stay unchanged and Tiny Fast remains selectable), verify the local runtime, use the saved exact microphone or Auto (the only available voice microphone, or uniquely active eligible input), and start capture on that single endpoint. Auto does not change the Windows default or switch inputs while listening; if the signal is ambiguous, choose a microphone manually. Nothing opens the microphone or downloads at app launch. Local Whisper accepts an exact wake followed by a natural UI command, including common polite fillers and a short UI-only wake window. Wake mode defaults to Required. Optional mode can admit direct commands through the same command checks. Routine Stop and idle profile selection use the existing scoped physical controls. Fresh installs default to Direct start: a bounded, clear wake + Start request (for example "Puffco, start a dab", "Puffco start", or "Puffco, heat it up") immediately requests the existing guarded active profile, with no countdown or second phrase. Confirm is available as an optional setting that requires a separate exact wake + confirm start phrase. After an admitted Start, an eight-second one-use stop-only grace permits a clear stop/cancel without another wake for the same start. Corrected, negated, quoted, partial, mixed Start/Stop or ambiguous Direct phrases never heat; mixed Stop takes priority. A spoken explicit temperature and duration is recognized as a separate request and shown for review rather than silently using the active profile; it is not automatically executed. Direct Start continues to use the active profile unchanged. Voice navigation, HUD placement and mute use the recognized app action. HUD feedback distinguishes heard text from the actual route result. Ask for battery, measured temperature, session, connected device, or active profile to receive a read-only status answer without foreground activation. In Required mode, a command without the active wake phrase is rejected unless its specific UI-only or Stop follow-up is armed. No Windows speech fallback or online dictation is available. Normal physical controls retain the same device and thermal admission checks. Off until started; `DEWPOINT_NO_VOICE=1` disables it.
- **Voice Coach** — optional automatic HUD status cues based on current device readings, separate from voice commands. Captions can appear during Whisper listening when no user phrase or reply is active; spoken Coach output requires a confirmed stopped microphone. Configure under Settings → Coach & display. It does not measure breathing or control heat.
- **Hands-Free navigation** — use the Settings guide for numbered pages, spoken settings search, Back, pause/resume, repeat and recovery. Ctrl+Shift+M opens setup or toggles mute. Voice recognition and audible response under real conditions remain owner-validation gates.
- **Optional local services** - a loopback-only REST + WebSocket API on `127.0.0.1:8137` (OpenAPI 3.0 at `/api/openapi.json`). The API is off until explicitly started and read-only by default; a separate local **Start API with device controls** action admits writes for that listener only. Stop and explicitly restart to change modes. No voice or remote command can promote a read-only listener.
- **Optional local AI** — off, speech only, or speech + vision. Whisper speech models can be installed and selected independently (Tiny Fast, Base Balanced, Small Accuracy); vision uses the separately installed SmolVLM runtime and explicit image input. Voice-only mode never requires the vision model. Turning on an AI mode is not a microphone start: use Enable voice for the default live local speech setup, or explicitly use Record (and Finish) or choose a WAV file for local transcription. Review the transcript and click Apply for a supported UI action. The vision tier requires speech mode and an explicitly selected image. Downloads use pinned upstream checksums; no automatic capture or download occurs. Components live under `%LOCALAPPDATA%\Dewpoint\ai` (override `DEWPOINT_AI_DIR`). `dewpoint-ai-cli` offers explicit feature and model operations.
- **CARTA 2 / CARTA Sport monitor (experimental)** — read-only telemetry compatibility path. The only application command is a UTC clock-sync handshake after BLE subscription; subscription itself can change the CCCD state; no CARTA heat, profile, preset or LED settings are changed. First-try improvements: a UTC clock-sync handshake sent right after subscribe, tolerant advertisement and status parsing (invalid battery readings are unavailable, not 100%; API clients receive `carta.sample.battery_percent: null`, unknown charge/setting values are nullable, and explicit `selection` distinguishes manual, preset, standby and unknown), up to 3 read retries, a 6 s scan settle window, and per-run `CARTA-report.txt` log events (`HandshakeSent`, `HandshakeFailed`, `ReadFallback`, `ReadFailed`, `ReadNoStatus`, `FirstStatus`, `Streaming`, `StatusExpired`, `LinkLost`).

### Screenshots

| | |
|---|---|
| ![Appearance themes](docs/screenshots/rune/02_appearance.png) Appearance — 16 themes, glass and opacity | ![Mood Lights](docs/screenshots/rune/03_lantern.png) Mood Lights — scenes, effects and shows |
| ![Flash Profiles](docs/screenshots/rune/04_profiles.png) Flash Profiles | ![Session result](docs/screenshots/rune/05_result.png) Session result card |
| ![Heat Curve Studio](docs/screenshots/rune/06_curves.png) Heat Curve Studio | ![Control Deck live](docs/screenshots/09_dashboard_live.png) Legacy egui capture of a live Control Deck (reference only) |

More captures and the parity notes live in [docs/](docs/) and [rune-parity/](rune-parity/).

## Signed automatic updates

Dewpoint includes a built-in updater. On Windows it checks GitHub Releases shortly after launch and then every 12 hours. **Settings** shows the update state, a **Check now** button and, once a package has been downloaded and verified, **Install and restart**.

Updates are signed. The app pins an Ed25519 public key and downloads `latest.json` plus the release package from:

```
https://github.com/noahs710/dewpoint/releases/latest/download/latest.json
```

The manifest signature is verified against that key and the package SHA-256 is checked before anything is installed. Whole-directory replacement is permitted only for a complete dedicated Dewpoint package; unrelated files and data inside the update root block automatic replacement. Downloading a verified package does not authorize restart. Explicit installation requires a disconnected device, no pending controls, active service or backup job, durable recovered data, and verified release of the app owner. A monotonic sequence number rejects replayed older manifests. Unsigned, tampered or older packages are never installed; the updater stays on the current version and reports the failure.

## Safety and hardware status

Dewpoint controls a heating device. Read this before using it with real hardware.

- **This is a supervised release candidate for physical hardware.** Core telemetry and device commands were exercised in software tests and in an in-process simulator; the full Rune app has been built, launched and exercised headlessly and with isolated data. **No heating session has been run on real hardware by this project.** Physical controls still need controlled acceptance on your own device. Check the device and its own indicators before relying on any control.
- **1.4 read-only verification:** A Peak Pro on 0.0.39 and a Proxy on 0.0.7 returned identity, battery, temperature, chamber and all four profiles. Rune presented those snapshots at 720×520 and 1280×800.
- **Earlier hardware checks:** Peak Pro firmware 0.0.40 (identity, live temperature/target/state/battery, profiles, one harmless LED write) and Peak Pro Proxy firmware 0.0.7 (scaled integer fields, profiles, live telemetry). Pre-Lorax Peak Pro is detected but unsupported.
- **Curve runs, session controls and device LED programs** are verified on the simulator and through the API only. The device can acknowledge an LED program and still render something else.
- **CARTA 2 / Sport** support is read-only and experimental; physical CARTA units have not been verified. The only application command is a UTC clock-sync handshake after BLE subscription; subscription itself can change the CCCD state; do not expect CARTA heating, profiles or firmware features.
- **Software cannot certify a heating appliance.** The Dynamic Thermal Governor keeps the safe range at 350–590 °F with an emergency cutoff at 600 °F and restores scratch slots, but you remain responsible for supervising any physical run. If something looks wrong, press Stop or power the device off.
- Local-first by design: the API binds to `127.0.0.1` only, no data is uploaded, and online dictation (which uses Windows online speech) is not part of the 1.0.0 Rune build.

## Build from source

Work on **main** from the repository root. Use Windows x64, Git, Python 3.12+ and Rust 1.98.1 (MSVC). The app and installer use separate Cargo manifests. The self-test runner covers both and the shared engine, API, voice and AI crates.

```powershell
python -B rune-parity/check.py quick
python -B rune-parity/check.py
cargo dewpoint-run -- --preview
cargo dewpoint-build --release
```

Use `python -B rune-parity/check.py rune` or `core` for a focused run. See [AGENTS.md](AGENTS.md) for isolation, logs and contributor guidance. A release executable launched without arguments opens the live app.

The release package renames `dewpoint-rune-preview.exe` to `dewpoint.exe` and wraps it in the launchers described above. See [rune-parity/package_rune_release.py](rune-parity/package_rune_release.py) and [installer/](installer/) for the packaging and installer sources.

### Launch modes

| Command | Behaviour |
|---|---|
| `dewpoint.exe` (release build) | Normal app: opens your Dewpoint Store; automatically reconnects only to an explicitly remembered compatible device when enabled. No automatic heating or session actions. |
| `dewpoint.exe --live` | Same live app, stated explicitly (used by the launchers). |
| `dewpoint.exe --preview` | Device-free preview: no Store, no Bluetooth, no services, no hardware commands. |
| `dewpoint.exe --simulator-memory` | Temporary in-memory virtual device; changes vanish when the window closes. |
| `dewpoint.exe --native-alpha-preview` | Inert native transparent-window experiment (no Store or device access). |
| `dewpoint.exe --version` | Print the build version. |

Debug builds with `--snap` capture headless fixtures and are not part of normal use.

### Data location

Settings, sessions, curves, achievements and updater state live in `%APPDATA%\Dewpoint` (`store.json`, `updates.json`). Override the folder with `DEWPOINT_DATA_DIR`. Writes are atomic. Invalid JSON is backed up without overwriting earlier recovery copies; if the original cannot be read or safely backed up, writes are blocked and a persistent warning appears until access is fixed and Dewpoint restarts. Data from the old DabAI name is picked up automatically.

Useful environment variables: `DEWPOINT_BUILD_VERSION` (overrides the version reported by the binary and updater), `DEWPOINT_DATA_DIR`, `DEWPOINT_API_PORT` (default 8137), `DEWPOINT_NO_API=1`, `DEWPOINT_NO_VOICE=1`, `DEWPOINT_NO_TRAY=1`.

### Repository layout

```
rune-preview/          Production Rune-native app: src/, assets/, Cargo.toml/lock
rune-preview/sdk/      Vendored Anomaly Rune SDK (upstream rev fe9b5cfd, local patches applied)
rune-preview/*.patch   Local SDK patches (Cargo 1.98 compat, HUD window border)
crates/dewpoint-core/  Lorax BLE protocol, codecs, engine, curves, lantern, scoring, store, simulator
crates/dewpoint-voice/ Windows speech recognition and command parser
crates/dewpoint-api/   axum REST + WebSocket server
installer/             Small Dewpoint-Setup.exe bootstrapper
rune-parity/           Packaging, parity tests, protocol and migration notes
.github/workflows/     Device-free CI and VERSION-gated release
docs/                  Audits, protocol notes, design notes and screenshots
```

### Vendored Rune SDK

The UI runs on [Anomaly Rune](https://github.com/anomalyco/rune), pinned at commit `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` and vendored under `rune-preview/sdk/` so the repository builds offline. Three documented local changes are applied on top of that revision:

- `rune-preview/sdk-cargo-1.98-compat.patch` — default-feature overrides in the SDK workspace manifest and an explicit workspace path for `rune` so Rust 1.98 accepts the nested layout.
- `rune-preview/sdk-windows-border.patch` — `WindowsWindowOptions::hide_native_border`, used to suppress the DWM accent border on the custom HUD window.
- `rune-preview/sdk-version-revision.patch` supports ordering hotfix revisions after the base release.

Rune is MIT licensed, and its licence and third-party notices ship with the release ZIP.

## Releases and version bumps

**Only an increase to the existing [VERSION](VERSION) file pushed to main can publish a release.** Keep the app and installer Cargo versions equal while developing. They can advance ahead of VERSION without publishing anything.

When a tested candidate is approved, change VERSION to match it in a dedicated push. CI compares the entire push, checks the previous stable feed and tags, builds the binaries and runs the tests before signing and publishing. First-time marker creation, ordinary pushes, tags and manual checks cannot publish. Follow the [release and recovery guide](rune-parity/RELEASE.md).

## Credits and disclaimer

Dewpoint is an independent community project, formerly named DabAI. It is **not affiliated with, endorsed by, or supported by Puffco**. Puffco, Peak Pro and Proxy are trademarks of their respective owner. Protocol knowledge comes from the Puffco reverse-engineering community, including puffsn0w / Puff Studio, puffco-py and OpenCarta (CARTA protocol reference).

UI framework: [Anomaly Rune](https://github.com/anomalyco/rune) (MIT). Fonts: Inter, Space Grotesk, JetBrains Mono and Phosphor icons, redistributed under their own licences in the release package.

## License

MIT — see [LICENSE](LICENSE). Security reports: see [SECURITY.md](SECURITY.md).
