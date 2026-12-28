# Dewpoint next patch

Local implementation checklist. Checks cover code and device-free verification. Live acceptance is listed separately.

## Voice
- [x] One read-only status follow-up within five seconds. Physical commands still require their own admission.
- [x] Practice with a microphone recording or transcript without executing the recognized command.
- [x] Show what Whisper heard, the interpretation, or a specific retry suggestion.
- [x] Optional minimal, friendly, professional and playful spoken battery and temperature replies.
- [x] Global practice shortcut: hold Ctrl+Shift+F8, F9 or F10. Off by default. Stop live voice first.

## Sessions
- [x] Compare the selected score to the best and mean of other scored sessions in History.
- [x] Count up points and reveal the grade and achievement list.
- [x] Save a standalone HTML report with a temperature graph and badges under the data folder's `reports` directory.
- [x] Rolling seven-day recap: favorite, high score, session count and average temperature spread. History uses the latest 300 summaries.
- [x] Unlock Solar with the first achievement. The palette applies to the app, profile accents and HUD.

## HUD and appearance
- [x] Adaptive full HUD switches to compact content at idle and briefly shows results. Active telemetry takes priority.
- [x] Longer speech gets best-effort partial captions. Only the final whole utterance enters command processing.
- [x] Hex accent with color preview, Apply and Reset.
- [x] Drag to resize temperature and score, swap their order, hide score or breakdown.
- [x] Optional ambient gradient changes with device activity.

## Devices
- [x] Connection time, last scan signal when available and recent disconnect details from the app.
- [x] Firmware, chamber, change in battery since connection and low-charge warning.
- [x] Chamber-specific troubleshooting in device error popups.
- [x] Serial-specific appearance, widget, spoken response and practice shortcut preferences. Wake and heating policy stay separate.

## App
- [x] Version-specific What's New dialog.
- [x] Download percentage when total size is known, loading state otherwise.
- [x] Search Settings by section or keyword and jump to the match.
- [x] Tray shortcuts to History and Settings alongside HUD and Quit.
- [x] Keep the previous session list in `store.history.json` when history changes. Recovery queues a merge on restart and keeps current records. Deleted records may remain in that local backup until replaced.

## Live acceptance still required

- [ ] On Windows, check shortcut capture and release from another app, actual spoken replies, partial caption timing and CPU use on each Whisper tier.
- [ ] Check native HUD resizing and motion, tray navigation, What's New after an upgrade and percentage during a signed download.
- [ ] Compare diagnostics and preferences across two physical devices and observe a prolonged Bluetooth connection. Never induce a chamber fault.
- [ ] With a disposable data directory, inspect an exported card and confirm restart recovery through the installed UI.