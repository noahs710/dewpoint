DEWPOINT — NATIVE RUNE MIGRATION CANDIDATE
Windows x64 • Source-built • No installation required

This is the new Rune UI, not a skin over egui. It is a parallel experimental
build of Dewpoint. Your installed app has not been replaced.

START HERE
1. Extract the entire ZIP to a new folder.
2. Preview.cmd opens a device-free UI. It does not read your existing settings.
3. Simulator.cmd opens an explicitly isolated in-memory simulation. Connect
   the virtual device separately if you want to test the interface. Changes
   are temporary; no physical Bluetooth device is used.
4. Native-Transparency-Preview.cmd is an inert experimental native transparent
   window route. Actual Windows transparency/tray behavior remains unverified.
5. Experimental-Live-Isolated.cmd requests an actual live owner and uses a
   separate data directory under LocalAppData. This is the recommended route
   when evaluating physical connectivity without accessing your existing data.
6. Experimental-Live-Existing-Data.cmd uses Dewpoint's normal data directory
   (or your existing DEWPOINT_DATA_DIR override). This is not an installer.
   Back up your data and fully exit the original app before selecting it.
   Never run both builds against the same Store at the same time.

WHAT IS VERIFIED
@VERIFIED@

DEPENDENCIES
The frontend uses Anomaly Rune, pinned at
fe9b5cfd5409a32d66958d3ecad4645197ae2c75, with a local Cargo compatibility patch.
The original Dewpoint core/API/voice code is reused. The ZIP includes offline
license notices for the Windows Cargo dependency graph, Rune's embedded asset
notices, and original font licenses.

IMPORTANT LIMITATIONS
- The layout, typography, colors, glass, pages and much of the interaction map
  are carried forward. Exact pixel parity is not certified; the different
  text and raster backends can produce visible differences.
- Automated checks used headless rendering and explicit in-memory data. No
  physical Bluetooth device or live thermal session was used for acceptance.
- Native desktop alpha, tray registration, DPI behavior and all hardware
  controls require separate real-device/user acceptance. Don't rely on an
  untested beta to control a physical heating appliance.
- No real microphone or API listener was opened for acceptance. Services
  are explicit owner choices and should remain disabled unless needed.
- CARTA 2/Sport compatibility in the core is an experimental read-only
  telemetry path. Physical hardware support is unverified; no CARTA heating
  or firmware support is claimed.
- The previous application is kept for rollback. This ZIP contains no user
  config, device data, session history, cache, or personal logs.

Integrity: SHA256.txt contains the exact included program checksum.
