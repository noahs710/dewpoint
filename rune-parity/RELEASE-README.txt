DEWPOINT  /  Windows x64  /  Native Rune release

VERSION 1.6.0  /  COMPATIBILITY
The pairing screen cycles through Peak Pro, Proxy, CARTA 2 and CARTA Sport.
Open Pairing help to see every model together. Device selection stays manual.
CARTA monitoring is experimental and read-only. Advertised model hints are not verified identity.
Invalid battery, charge, and setting fields are unavailable; standby, manual and unknown are distinct.
The existing UTC clock sync is attempted after BLE subscription, not independently confirmed.
Status messages open at the top left. Hover to read or click to dismiss.

Open Settings and search for a section. At narrow widths use the menu beside
the search box. Recording and startup are in General. Backup, recovery and
storage are under Data & updates. Optional reminders are under Progress.

Session History > Library searches recorded telemetry by profile, date or
device. Open a session for replay and reviewed local SVG export. Use + Compare
on two to four records for synced charts. Use Show details in Reports for
device stability, care and supporting records. Ask history supports offline
questions about counts, stored scores, stability and overshoot. No historical
scores are recalculated.

The device-temperature tracking grade is a playful tracking-only measure.
It does not measure personal skill, inhalation, or material extraction.
Incomplete or unreliable telemetry remains ungraded. Earlier records and
safety recovery data are preserved.

INSTALL
Option A - Setup (recommended):
  Download Dewpoint-Setup.exe from the GitHub Releases page and run it.
  It is a small installer that downloads this signed release from GitHub,
  verifies the Ed25519 manifest and SHA-256 digest, installs Dewpoint to
  %LOCALAPPDATA%\Programs\Dewpoint, creates shortcuts and launches the app.
  It installs per-user and does not need administrator rights.
Option B - Portable ZIP:
  Extract the whole ZIP into a new writable folder. Close any other
  Dewpoint build first. Run Dewpoint.cmd to start the normal app.

LAUNCHERS (portable ZIP)
- Dewpoint.cmd: normal app using the real Dewpoint engine and your existing data.
- Dewpoint-Isolated-Data.cmd: same app with a separate test Store and AI
  configuration/model directory under %LOCALAPPDATA%\Dewpoint-Rune-Release-Test.
- Device-Free-Preview.cmd: read-only UI without Store, Bluetooth or services.
- Simulator.cmd: temporary in-memory virtual device.
- CARTA Test.cmd: CARTA monitor with isolated data and CARTA-report.txt logging.

Do not run two Dewpoint builds against the same data folder or device at once.
Data lives in %APPDATA%\Dewpoint (override with DEWPOINT_DATA_DIR).

UPDATES
Dewpoint checks GitHub Releases shortly after launch and every 12 hours.
Settings shows update state, Check now, and Install and restart once a verified
package has been staged.

CARTA 2 / CARTA SPORT (EXPERIMENTAL, READ-ONLY)
1. Turn on Windows Bluetooth, wake the CARTA and close any app connected to it,
   including on your phone. Keep it nearby. No heat cycle is needed.
2. For a test with logging, use CARTA Test.cmd from the portable ZIP; it keeps
   separate test settings and writes CARTA-report.txt under
   %LOCALAPPDATA%\Dewpoint-CARTA-Test (outside the update directory).
   The report records events such as HandshakeSent, HandshakeFailed, ReadFallback,
   ReadFailed, ReadNoStatus, FirstStatus, Streaming, StatusExpired and LinkLost so a
   failed attempt can be diagnosed from the log alone.
3. Choose Device, then Scan. Select Monitor beside a uniquely identified CARTA when it appears,
   then Done. Open Control Deck.
4. Leave it awake for 15 seconds. Compare the battery reading with the device.
   A connected message alone does not prove data is flowing.
5. If the list is empty, wake it again and scan once more. If readings pause,
   choose Manage CARTA, disconnect and try once more.
6. Close Dewpoint and report which model you tested and whether the battery
   reading matched. If an error appears, include its text.
CARTA support is telemetry-only in the app. The only application command is a UTC
clock-sync handshake after BLE subscription (subscription can change CCCD state); no CARTA heat, profile, preset or LED
settings are changed.

VOICE, HUD AND DEVICE FAMILY
- Voice control is off until explicitly enabled. In Settings, Enable voice prepares
  the selected local Whisper speech tier (Base Balanced for fresh supported desktops),
  configures the selected or automatically detected microphone, and starts the local voice worker after
  verifying the runtime and model. No voice downloads or capture start at app launch.
  Say Puffco or Carta (or your configured wake) and a UI/HUD command. A short
  wake-only window accepts UI commands only. Common conversational fillers and
  "sesh" are supported. Required mode expects the wake in the same
  utterance for device commands. Optional mode also accepts direct commands. Stop and idle slot selection use the scoped device controls.
  Fresh installs default to Direct start: a clear exact wake plus a bounded Start
  request (for example "Puffco, start dab", "Puffco start", or "Puffco, heat it up") starts the guarded active profile without a countdown or second
  phrase. Confirm is available as an optional setting that requires "confirm
  start" within the displayed window. After an admitted start, an eight-second
  one-use grace permits "wait stop" without repeating the wake. Corrected,
  negated, quoted, partial, mixed Start/Stop or uncertain starts never heat;
  mixed Stop takes priority and gets a retry hint. Whisper is the only live
  voice provider. Ask about battery, temperature, session, device, or active
  profile for a read-only result. Explicit combined temperature/duration starts
  are recognized for review, not silently applied. Disable voice with
  DEWPOINT_NO_VOICE=1.
- The HUD is a frameless, always-on-top glass card with Full / Compact / Tiny / Micro
  layouts that reflow as it resizes. Toggle with Ctrl+Alt+H, the top bar, palette or tray.
- Settings and profiles are device-family aware: Peak Pro vs Proxy fields, and CARTA
  read-only telemetry rows with no write controls. The connected family and last-used
  preferences are remembered in the local store.

OPTIONAL LOCAL AI (EARS + SIGHT)
- The speech models and runtime are downloaded on demand into
  %LOCALAPPDATA%\Dewpoint\ai (override with DEWPOINT_AI_DIR). Enable voice prepares
  speech only, not the optional vision model. Tiny Fast is about 53 MB and
  remains available; Base/Small and optional vision are larger. Signed/pinned checksums
  verify required speech artifacts. Capture is opt-in and can be stopped or muted.
- Optional Pocket TTS or Kokoro spoken replies use explicitly installed local
  CPU runtimes; this public package does not bundle the private resident Pocket
  helper, speech models or the separately qualified Whisper Vulkan runtime.

HARDWARE & SERVICES
- Physical hardware behavior in this version still needs controlled
  acceptance. Check the device state and its own indicators before using controls.
- CARTA 2/Sport support is read-only and experimental; physical hardware has not
  been verified. No CARTA heater or firmware support is claimed.
- The local API and microphone are explicit owner choices, disabled unless started. The API starts read-only. Write mode requires a separate local start choice after verified stop of any prior listener; it is never a saved or voice-enabled setting.
- Downloading an update does not authorize restart. Install and restart requires disconnected device, no pending controls/services or backup work, durable recovery state, and verified app-owner release.
- Isolated/custom-data launches cannot change Windows startup registration.
  Online dictation is not part of this build.
- Software cannot certify a heating appliance. The Dynamic Thermal Governor keeps
  curve runs within 350-590 F with a 600 F emergency cutoff; supervise any run.

DEPENDENCIES & INTEGRITY
- Native Rune frontend pinned at Anomaly Rune fe9b5cfd5409a32d66958d3ecad4645197ae2c75
  with documented local compatibility fixes. Original Dewpoint core, API and voice
  code is reused. Licenses/ contains applicable dependency and font notices.
- For a missing VCRUNTIME140 error, install the official Microsoft Visual C++
  x64 redistributable: https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist
- SHA256.txt records the exact executable checksum. No local Store, connected
  device data, session history or personal logs are included.
