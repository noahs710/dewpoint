# Dewpoint

Windows 10/11 x64 · Bluetooth LE · Local storage · No account

[Download installer](https://github.com/noahs710/dewpoint/releases/latest/download/Dewpoint-Setup.exe) · [Portable ZIP](https://github.com/noahs710/dewpoint/releases/latest) · [Hardware limits](#safety-and-hardware-status) · [Build](#build-from-source)

| Device | Support |
|---|---|
| Puffco Peak Pro and Proxy with Lorax | Live readings, session controls, profiles, heat curves and lighting |
| CARTA 2 and CARTA Sport | Experimental monitoring only. No heating or settings controls. |

**Supervise every session.** If readings look wrong, press Stop or power off the device.

![Control Deck with sample replay](docs/screenshots/rune/01_dashboard.png)

## Quick start

The installer verifies the latest signed package. For the ZIP, extract the entire archive to a writable folder and choose a launcher.

| Launcher | Mode |
|---|---|
| `Device-Free-Preview.cmd` | Try the dashboard without Bluetooth, services or access to your data. |
| `Simulator.cmd` | Virtual device. Changes disappear on close. |
| `Dewpoint.cmd` | Live app with your saved data. |
| `Dewpoint-Isolated-Data.cmd` | Live app with separate data and AI folders. |

Back up `%APPDATA%\Dewpoint\store.json` or your `DEWPOINT_DATA_DIR` before switching builds. Close other builds using the same device or folder. For a missing `VCRUNTIME140` DLL, install the [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist).

| Search | Pages | HUD | Hands-Free / mute | Shortcuts | Close panel |
|---|---|---|---|---|---|
| `Ctrl+K` | `Ctrl+1–8` | `Ctrl+Alt+H` | `Ctrl+Shift+M` | `?` | `Esc` |

## Dashboard

Screenshots show the development build with synthetic data. The published version may differ.

| Page | Actions |
|---|---|
| **Control Deck** | Find devices, play a synthetic sample at 4× or open a recent saved session. Drag the sample chart or use the arrow keys, Home and End. |
| **Heat Curve Studio** | Choose a starter, drag keyframes and save a draft. Supports up to 24 points, linear, smooth or hold segments, and `DEW1-` share codes. |
| **Flash Profiles** | Choose one of four slots to edit a local draft. Selecting the active device slot and saving to flash are separate actions. Available fields depend on the device. New XL settings require a compatible 3DXL chamber. |
| **Mood Lights** | Preview effects, palettes and shows. Schedule lighting or send a program to supported firmware. |
| **Session History** | Filter by device, date or profile. Replay a session, compare up to four traces or review an SVG before export. Select a bar in Reports to open that day's sessions. |
| **Achievements** | Review cumulative badges, creative daily/weekly/monthly Challenges, and Progress. Click your profile to customize your avatar and view earned cosmetics. Thermal grades describe device temperature tracking only. Incomplete traces stay ungraded. Legacy records retain their original scores. |
| **Settings** | Search for a control, choose options directly, create Session Cards from a reviewed record, manage device care and updates, and reveal advanced settings as needed. |
| **Appearance** | Choose a theme and adjust blur, tint, reflections and window or HUD opacity. |

| Heat Curve Studio | Mood Lights |
|---|---|
| ![Five starter shapes](docs/screenshots/rune/06_curves.png) | ![Lighting preview](docs/screenshots/rune/03_lantern.png) |
| **Flash Profiles** | **Appearance** |
| ![Profile editor](docs/screenshots/rune/04_profiles.png) | ![Glass controls](docs/screenshots/rune/02_appearance.png) |

## Optional controls

### Hands-Free

Voice starts off. **Settings → Hands-Free & AI** configures local Whisper and microphone input. Auto uses one active input. Select a microphone if several are active. Dewpoint leaves the Windows default unchanged.

- **Wake phrase** defaults to Required. Use Puffco, Carta or a custom phrase. With Required enabled, say the wake phrase and device command together. The separate follow-up window accepts app commands only.
- **Start right away** is the default. A recognized Start can activate the current profile without a countdown or second phrase. **Ask me first** requires a separate confirmation. Spoken temperature and duration requests open for review. Device checks apply in both modes.
- **Stop** takes priority. During a verified current heating session, explicit requests such as “stop”, “wait, stop” or “stop the session” work even without a recognized wake phrase. An eight-second grace period also follows an accepted voice start.
- **Voice Coach** shows optional HUD cues and uses the installed Pocket TTS voice, including while Hands-Free is listening. Muting voice pauses spoken cues. Check recognition and audible responses in your environment before relying on them.

Spoken replies use [Pocket TTS](docs/local-pocket-tts.md) or [Kokoro](docs/local-kokoro-tts.md). [Whisper Vulkan](docs/local-whisper-vulkan.md) is optional. Set `DEWPOINT_NO_VOICE=1` to disable voice.

### Local AI and API

- **Local AI** requires an explicit download. Record or select a WAV for transcription, then review before applying a command. Vision requires speech mode, SmolVLM and a selected image. Models use `%LOCALAPPDATA%\Dewpoint\ai` or `DEWPOINT_AI_DIR`.
- **REST and WebSocket** use `127.0.0.1:8137` by default. The API starts off. Start it locally for read-only access, or choose **Start API with device controls** for writes. Stop and restart to change modes. The schema is at `/api/openapi.json`.

### Backup and mini-player

In **Settings → Data & updates**, create a local backup of saved session records, curves, lighting, progress, app and voice preferences. When the backup is ready, use **Show backup in Explorer** to locate the saved file. Models, firmware, onboard profiles and separate glass preferences are not included. The mini-player option under More tools opens the shared HUD when heating starts and closes it after heating ends if it was opened automatically.

## Signed automatic updates

Dewpoint includes a built-in updater. On Windows it checks GitHub Releases shortly after launch and then every 12 hours. **Settings → Data & updates** shows the update status and **Check for updates**. Once a package has been verified, installation requires an explicit restart.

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
