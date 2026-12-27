DEWPOINT R6  /  Windows x64  /  CARTA 2 and CARTA Sport

1. Extract the whole ZIP into a writable folder. Close other Dewpoint builds.
   Turn on Windows Bluetooth, wake the CARTA and close any app connected
   to it, including on your phone. Keep it nearby. No heat cycle is needed.
2. Double-click CARTA Test.cmd. This uses separate test settings.
3. Choose Device, then Scan. Wait six seconds for the scan to finish.
   Select Monitor beside your CARTA, then Done. Open Control Deck.
4. Leave it awake for 15 seconds. Compare the battery with the device.
   A connected message alone does not prove data is flowing.
5. If the list is empty, wake it again and scan once more. If readings
   pause, choose Manage CARTA, disconnect and try once more.
6. Close Dewpoint. Return CARTA-report.txt from beside the launcher and
   tell the sender which model you tested and whether the battery matched.
   If you see an error, include its text. No screenshot or device ID needed.

The report stays on this PC. It records stage names and elapsed times,
without device names, addresses, serials, readings or packet contents.
Nothing is uploaded. Other launches leave reporting off by default.
Subscribed means the link was set up. ReadStatus means one reading arrived.
Streaming means at least two valid notifications arrived. StatusExpired
means live readings stopped or never arrived. Read-only support is
experimental. No CARTA configuration changes, time sync or heat commands.


DEWPOINT — NATIVE RUNE WINDOWS RELEASE CANDIDATE
Windows x64 | Source-built | Portable, no installation required

QUICK START
1. Extract the entire ZIP into a new folder. Close all other Dewpoint versions
   first, and back up your current Dewpoint data if you intend to reuse it.
2. Run Dewpoint.cmd. This is the normal application, using the real Dewpoint
   engine and your existing data location. The Bluetooth/device picker is
   available immediately; use it to explicitly scan and connect.
3. Optional: Dewpoint-Isolated-Data.cmd runs the same normal app with a separate
   persistent Store at %LOCALAPPDATA%\Dewpoint-Rune-Release-Test. Use this to
   evaluate physical connectivity while keeping your existing data untouched.
4. Optional: Device-Free-Preview.cmd opens the read-only UI without a Store,
   services, or real Bluetooth access. Simulator.cmd uses temporary in-memory
   data; connect the virtual device separately. Neither is the normal app.

The existing installation is not changed by extracting this ZIP. Do not run
multiple Dewpoint builds against the same data folder or physical device.

VERIFICATION
Windows x64 DX12 launch and graceful exit verified with isolated data. Device behavior still requires hardware testing.

HARDWARE & SERVICES
- This is a functional release candidate, not a device-free-only preview.
  Its actual physical hardware behavior still needs controlled user-device
  acceptance; software tests do not certify a heating appliance. Check the
  device state and its own indicators before using physical controls.
- Any currently unavailable or unverified device/settings controls are shown
  as such in the UI. No safety interlocks or protective checks are removed.
- The local API and microphone remain explicit owner choices, disabled unless
  requested and supported. Online dictation is not available in this build.
- CARTA 2/Sport support is read-only telemetry compatibility under evaluation;
  physical hardware has not been verified. No CARTA heater or firmware support
  is claimed.

DEPENDENCIES & INTEGRITY
- Native Rune frontend, pinned at Anomaly Rune fe9b5cfd5409a32d66958d3ecad4645197ae2c75,
  plus documented local compatibility fixes. Original Dewpoint core/API/voice
  code is reused. The ZIP includes applicable offline dependency/font notices.
- For a missing VCRUNTIME140 error, install the official Microsoft Visual C++
  x64 redistributable: https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist
- SHA256.txt records the exact executable checksum. No local Store, connected
  device data, session history, or personal logs are included.

