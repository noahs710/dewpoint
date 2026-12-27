DEWPOINT  /  Windows x64  /  Native Rune release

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
- Dewpoint-Isolated-Data.cmd: same app with a separate test Store under
  %LOCALAPPDATA%\Dewpoint-Rune-Release-Test.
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
   separate test settings and writes CARTA-report.txt beside the launcher.
   The report records events such as HandshakeSent, HandshakeFailed, ReadFallback,
   ReadFailed, ReadNoStatus, FirstStatus, Streaming, StatusExpired and LinkLost so a
   failed attempt can be diagnosed from the log alone.
3. Choose Device, then Scan. Wait six seconds, select Monitor beside your CARTA,
   then Done. Open Control Deck.
4. Leave it awake for 15 seconds. Compare the battery reading with the device.
   A connected message alone does not prove data is flowing.
5. If the list is empty, wake it again and scan once more. If readings pause,
   choose Manage CARTA, disconnect and try once more.
6. Close Dewpoint and report which model you tested and whether the battery
   reading matched. If an error appears, include its text.
CARTA support is read-only telemetry. The only write is a UTC clock-sync handshake
sent after subscribe to trigger the status dump; no CARTA heat, profile, preset or LED
settings are changed.

VOICE, HUD AND DEVICE FAMILY
- Voice control is optional and off until started. Wake word is selectable (Dewpoint,
  Dewp, Dab AI); the phrase window arms the engine for a follow-up command for 1.5 to
  10 seconds (default 4 seconds). A timed start such as "start a dab for 2 minutes"
  keeps the active profile temperature and applies a temporary 15-120 s session length.
  Disable with DEWPOINT_NO_VOICE=1.
- The HUD is a frameless, always-on-top glass card with Full / Compact / Tiny / Micro
  layouts that reflow as it resizes. Toggle with Ctrl+Alt+H, the top bar, palette or tray.
- Settings and profiles are device-family aware: Peak Pro vs Proxy fields, and CARTA
  read-only telemetry rows with no write controls. The connected family and last-used
  preferences are remembered in the local store.

OPTIONAL LOCAL AI (EARS + SIGHT)
- Not included in the release. Install on demand with dewpoint-ai-cli install into
  %LOCALAPPDATA%\Dewpoint\ai (override with DEWPOINT_AI_DIR); check with
  dewpoint-ai-cli status; enable or disable with dewpoint-ai-cli enable/disable.
  Total download is about 360 MB and every file is SHA-256 verified. Off by default.

HARDWARE & SERVICES
- Supervised release candidate: physical hardware behavior still needs controlled
  acceptance. Check the device state and its own indicators before using controls.
- CARTA 2/Sport support is read-only and experimental; physical hardware has not
  been verified. No CARTA heater or firmware support is claimed.
- The local API and microphone are explicit owner choices, disabled unless started.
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
