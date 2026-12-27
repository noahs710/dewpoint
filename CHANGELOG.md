# Changelog

All notable changes to Dewpoint are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.2] - 2026-12-27

### Added and improved
- Match puffco-py slot selection flags and update the idle target and duration together after device confirmation. Tested on simulated Peak Pro and Proxy devices.
- Discover model names from validated vendor advertisements, including Peak Pro I/II, Proxy editions, CARTA 2 and CARTA Sport. Unknown model data remains explicitly unknown. CARTA stays read-only.
- Automatic scan on picker open, exact-device auto-close and remember decision, opt-in remembered startup reconnect, and Windows startup preference.
- Bound and smooth only the displayed temperature on the HUD and Control Deck. Large changes appear immediately; the raw sample remains authoritative for telemetry, safety, history and controls.
- Independent local AI Speech and Speech + Vision, explicit selected WAV/image and bounded selected-microphone recordings, early Finish, discard cancellation, and optional verified Tiny/Base/Small speech model tiers. Local transcripts and AI suggestions never silently execute physical commands.
- Family-specific wake words, custom multi-word wake phrases, refreshed Windows grammar, additional HUD/navigation aliases and low-confidence/ambiguous recognition feedback.
- Timed voice starts ("start a dab for 2 minutes") apply a scoped temporary 15-120 s session-length override atomically with the start; the active profile temperature and saved flash profile stay unchanged.
- Responsive fullscreen curve editor and reachable appearance palette controls; adjustable HUD glass with optional native Windows material support. Existing fallback is preserved when the native material is unavailable.

### Fixed
- Proxy profiles saved at 400°F stay selectable when the device returns the equivalent 399.92°F value. Sensor readings and the lower neighboring profile code remain unchanged.
- The dashboard explains why Start is unavailable, including when the battery falls below 12%. Stop stays available on the same verified device.
- Setup identifies an existing Windows startup entry and leaves another installation in place if you decline to switch.
- Curve backup/restore is identity-bound, verifies every supported leaf and preserves recovery data on failure.
- True Dewpoint tray/window/installer icon, redirected Windows Desktop shortcut creation and targeted notification of the published icon after successful updates.
- Removed the obsolete egui desktop workspace, duplicate UI and one-time migration source; Rune is the production build. Pruned legacy dependencies without upgrading surviving package identities. Release packaging is production-only, with explicit device-free preview and simulator launchers retained.
- More reliable release automation, bounded cross-workspace Cargo caches and compact vendored warnings with full diagnostic logs retained.

Native BLE, actual microphone and vision inference, installed signed upgrades and desktop compositor appearance still need owner-controlled acceptance. The software gate does not simulate or claim real heating-appliance safety certification.

## [1.0.1] - 2026-12-27

### Fixed
- Retire stale pending-start state after verified idle telemetry and consume start metadata independently of automatic session recording. Curve edits and run denials now expose explicit status instead of silently doing nothing.
- Refresh active flash-slot observations at a bounded idle/selection cadence; confirm profile changes only from valid device readback. The Control Deck target slider uses a local bounded draft with explicit Apply and invalidates stale drafts when the device or profile changes.
- Adapt dashboard and curve plots to the actual logical viewport, keeping chart markers and labels in the correct coordinates at larger window sizes.
- Add independent HUD glass styles (Clear, Mica-like and Acrylic-like), tint/reflection sliders, a separate expanding subtitle region, and last-position retention. These are per-pixel translucent styles, not a claim of native system blur.
- Keep timed voice starts tied to the exact observed device and active profile, with bounded confirmation expiry. Temporary arbitrary duration overrides remain unavailable until a scoped core operation is verified; the app does not start a different duration or issue an unscoped time write.
- Manage optional local AI installation, removal and status as explicit serialized background jobs, with truthful status and cancellation. Installed components do not imply native AI inference is active.

Physical Bluetooth, native microphone capture and heating-appliance behavior require owner-controlled hardware acceptance. Local candidate testing does not publish or install an update.

## [1.0.0] - 2026-12-27

### Added
- Rune-native desktop app (`rune-preview/`, package `dewpoint-rune-preview` 1.0.0): all eight pages — Control Deck, Heat Curve Studio, Flash Profiles, Mood Lights, Session History, Achievements, Settings and Appearance — rebuilt with Rune elements and view models on top of the real Dewpoint core. The active app no longer links egui.
- Built-in signed updater: checks GitHub Releases shortly after launch and every 12 hours, verifies the Ed25519-signed `latest.json` manifest and the package hash, rejects unsigned, tampered or older manifests, and installs on request with a restart.
- `Dewpoint-Setup.exe` bootstrapper (small installer that downloads the latest signed release from GitHub) alongside the portable ZIP package.
- Automated release workflow: bumping the version on `main` builds, signs and publishes the GitHub Release with `Dewpoint-Setup.exe`, the portable ZIP, `latest.json` and checksums; runs are skipped when the tag already exists.
- CARTA 2 / CARTA Sport read-only telemetry monitor (experimental, physical hardware unverified) with a separate local CARTA test launcher and diagnostic report.
- Voice control with selectable wake word (Dewpoint, Dewp, Dab AI) and a configurable phrase window (1.5-10 s, default 4 s) that arms the engine for a follow-up command; offline Windows speech recognition, off until started.
- HUD overlay as a frameless, always-on-top glass card with Full / Compact / Tiny / Micro layouts that reflow as it resizes.
- Device-aware settings and profiles: Peak Pro vs Proxy fields, CARTA read-only telemetry rows with no write controls; connected family and preferences remembered in the local store.
- Optional local AI (ears + sight): on-demand Whisper speech and SmolVLM vision runtimes/models (~360 MB), SHA-256 verified, installed under %LOCALAPPDATA%\Dewpoint\ai, off by default, status/install/uninstall/enable via dewpoint-ai-cli.
- CARTA first-try improvements: UTC clock-sync handshake after subscribe, tolerant advertisement/status parsing, up to 3 read retries, 6 s scan settle window, and per-run CARTA-report.txt log events.
- Appearance controls: 16 persisted themes, glass tint and reflection levels, independent main-window and HUD opacity.
- Explicit launch modes: device-free preview (`--preview`), temporary in-memory simulator (`--simulator-memory`) and the normal live app (`--live`, also the release default).

### Changed
- The 1.0.0 release package ships the Rune build as `dewpoint.exe`. The previous egui frontend (`crates/dewpoint-desktop`) stays in the repository for reference and rollback and is no longer the release app.
- Local API server, microphone capture and online dictation stay off unless explicitly chosen; the local API binds to `127.0.0.1` only.
- Vendored Anomaly Rune SDK at `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` with two documented local patches (Rust 1.98 manifest compatibility and HUD native border suppression).

## Unreleased

- Reduced temperature display latency by publishing the existing accepted temperature response on an independent generation- and freshness-checked display stream, without extra device reads or changes to the polling or thermal-control cadence.
- Fixed missing daily challenge bonus XP. Completed cards can now be dismissed/restored and rerolled to another distinct objective already earned from recorded history. Rewards cannot be claimed twice on the same local date.
- Added the Appearance tab (Ctrl+8), 16 locally persisted glass themes, dynamic wallpaper, controls and HUD colors, and voice navigation for Appearance.
- Replaced the fixed live update caption with host-observed temperature sample cadence, Bluetooth request and poll timing; no firmware rate assumed, no heater or polling control changes.
- Added appearance theme and temperature cadence API regressions and a separate appearance-only visual harness that never scans or connects to a physical device.
- Fixed outside clicks trapping dialogs under the dimming layer. Connect, results, import and share dialogs now dismiss on an outside click.
- Smoothed Candle Flicker and Rainbow, separated preview timing from Bluetooth updates and added on-device loops for Flicker, Campfire, Pulse and Tide.
- Added on-device lighting programs for compatible lanterns, perceptual palette blends and a playback indicator. Fixed Disco sending steady yellow.
- Added microphone selection, shared capture with local adaptive gain, and an input meter. Long endpoint names stay inside the Voice card.
- Added HUD voice placement, native Windows dragging and rounded window clipping.
- Added opt-in startup connection and recovery after unexpected Bluetooth drops.

## [0.3.0] - 2026-12-27

### Added
- Automatic telemetry scoring with target-relative stability and smoothness, estimated draw consistency, a Smooth Flow tag and thermal-only scoring when draw data is inconclusive.
- Mood Lights: 15 effects, 12 palettes, 24 scenes, 8 built-in shows, a custom sequence editor, local schedules and session glow. Added LED controls to the API, voice commands and command palette.
- Completion uses active session time, excluding preheat. Session records include active heater power samples and optional draw estimates. Direct airflow sensor access remains unverified.
- Renamed the app from DabAI to Dewpoint (crates, binaries, data folder, environment variables); existing DabAI data is picked up automatically.
- HUD overlay mode: a frameless, transparent, always-on-top glass card starting at a compact 470 x 88, with full / compact / tiny / micro layouts that reflow as it resizes (min 300 x 72), hover controls, drag anywhere on the background, drag-any-edge-or-corner resizing, a subtle corner grip, and buttons for Start, Stop, Boost, -10 F / +10 F and curve stop. The OS accent focus border is stripped from the HUD window. Toggle from the top bar, the command palette, Ctrl+Alt+H or the tray menu.
- Adjustable opacity: Window opacity fades the whole main window over the desktop, and HUD opacity controls the HUD glass independently (35-100%, Settings > Appearance and the API settings.patch fields window_opacity / hud_opacity).
- Single-instance guard: a second launch focuses the existing Dewpoint window and exits.
- Voice control engine (`dewpoint-voice`): offline Windows speech recognition with shared-mode microphone access so other apps can keep using the mic. Commands cover sessions, temperature/time changes, profiles, curves, lantern, scan, disconnect, tabs, HUD and mute.
- First-launch onboarding: asks once whether you have used puffco.app or puffsn0w before; if not, a pairing tutorial repeats on each launch until the first device connects. A Show pairing guide command reopens it.
- System tray: closing the window minimizes to the tray by default and keeps the Bluetooth connection and active session alive. Tray menu has Open, Toggle HUD and Quit for a real exit (also a Settings toggle).
- Retail single-window launch: release builds hide the console window and accept `--api` for a headless API-only process, `--all-ble` to list every BLE device and `--no-tray` / `--hud` startup flags.
- Calmer aurora wallpaper: three soft blooms on a deep ink mesh gradient.
- API additions: `/` landing JSON, consistent JSON errors for 404/405, `Cache-Control: no-store`, JSON body limit 256 KB, path/query/numeric validation, WebSocket frame limits and structured error replies, settings.patch for every settings field.

### Changed
- Connection flow: filtered Puffco scan that stops early once devices are found, prominent pairing steps in the disconnected state, and HUD / mic status in the top bar.
- API origin guard: browser requests must come from localhost; other origins receive 403. Native clients without an Origin header keep working.
- Bluetooth scan uses an event-driven streaming scan with a 1.5 s settle window (about 2 s total instead of 8 s) and only lists Puffco peripherals by default.

### Fixed
- Heat curve engine audit fixes: share-code round-trip keeps preset ids, Hold-to-Linear sampling exactness, Proxy idle heater value, curve restore and emergency cutoff edge cases.
- Live score projection, daily challenge timezone/streak handling and achievement progress edge cases hardened with tests.
- Session delete is now two-step, setpoint edits are locked while heating, charts cover the full 644 F ceiling, small layout clipping fixes.

## [0.2.0] - 2026-12-26

### Added
- Frameless glass window with custom window controls, drag region, edge/corner resize grips and a smooth mesh-gradient aurora wallpaper
- Optional live scoring overlay HUD (live metric scores, trend, animated predicted score/grade/XP; toggle in Settings)

- New "Apple liquid glass" desktop UI: frosted translucent panels over an aurora wallpaper, pill controls, Inter / Space Grotesk / JetBrains Mono typography, lime / aqua / violet / pink accents.
- Command palette (Ctrl+K / Cmd+K) with fuzzy search over navigation and actions (start, stop, boost, run curve presets, scan, lantern off, export data, copy API URL, and more).
- Keyboard shortcuts: Ctrl+1..7 page jumps, ? for the shortcuts sheet, Esc to close overlays, Up / Down / Enter in the palette.
- Daily Challenge: one deterministic goal per local day rotating through 7 challenges, progress from today's sessions, streak counter, and 2 new achievements (Daily Ritual, Seven Day Ritual), for 33 achievements total.
- API endpoints:
  - GET /api/telemetry (lean live feed)
  - GET /api/stats (aggregates, level, grade distribution, daily)
  - GET /api/daily (today's Daily Challenge, progress, streak)
  - GET /api/activity (recent activity)
  - GET /api/devices (connected, scan status, discovered devices)
  - GET /api/openapi.json (OpenAPI 3.0 spec)
  - POST /api/curves/validate
  - POST /api/curves/sample and GET /api/curves/{id}/sample
  - POST /api/curves/{id}/duplicate
  - GET /api/sessions/export.csv
- WebSocket command channel on /api/ws with correlation ids and 38 commands; send {"cmd": "help"} for the list.
- 404 JSON error handling for unknown API routes.
- App icon and embedded fonts.

### Changed

- Refreshed palette and typography across every page.
- New score, grade and status colour scheme matched to the glass theme.
- Flash Profiles editor expanded with vapor intensity, boost and LED colour controls.

### Removed

- Demo mode removed from the desktop UI, API, WebSocket commands and Settings. The in-process simulator is now reachable only from automated tests (DEWPOINT_ENABLE_SIMULATOR=1) and the screenshot harness.

### Fixed

- Misc stability and UI polish fixes across the desktop app and API server.

## [0.1.0] - 2026-12-26

### Added

- Initial release.
- dewpoint-core: Lorax BLE protocol, codecs and field registry for Puffco Peak Pro and Proxy, BLE transport via btleplug, curve engine, lantern effects, Dab scoring, achievements, JSON store and background engine task.
- dewpoint-api: axum REST + WebSocket server with OpenAPI spec, curve share codes, session recording and export.
- dewpoint-desktop: eframe/egui desktop app embedding and supervising the API server.
- Real-hardware codec fixes for Peak Pro firmware 0.0.40 and Proxy firmware 0.0.7 (f32 odometer fields, reversed 6-byte MAC, CBOR colour objects, Proxy scaled integer fields).
- Heat Curve Studio with built-in presets, keyframe editor, DAB1- share codes and the Dynamic Thermal Governor.
- Flash Profiles, Mood Lights, Session History, Achievements and Settings pages.
