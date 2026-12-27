# Dewpoint Rune candidate acceptance

This is a migration acceptance list, not a release claim. The original Dewpoint executable is preserved.

## Run modes
- No argument: inert Rune preview. No Store open, Bluetooth scan, microphone, network API listener, hardware commands or claimed actual device status.
- `--simulator-memory`: explicit isolated in-memory test mode, no physical Bluetooth. Virtual device connect must be a separate deliberate action; confirmed demoDevice identity is not used for physical transports. Settings and curve edits persist only for the lifetime of the temporary owned engine. No automatic heat or firmware operations.
- `--live`: intentional future owner entry for the user's local Dewpoint Store. Do not run this on the development computer during migration. The actual user-facing controls are not release-ready until scoped identity admission and remaining parity checks are complete.
- Headless `--snap` / scene flags: independent rendered fixtures, never mix with owned host launch flags. GPU headless verified on the AMD RX9060XT with app-local Windows debug validation-off policy; CPU fallback is diagnostic, not a native transparency proof.

## Visual acceptance
Review all eight pages, result/shortcut/command/connect overlays, all themes, native caption and eight resize grips, original-sized HUD tiers and opacity controls. Compare actual CPU/GPU renderer results at identical dimensions; test keyboard focus, input cancellation, small/large window, DPI, native transparent composition and tray behavior separately. The current preview remains intentionally labeled, and exact original appearance is not yet claimed.

## Functional acceptance
- Snapshot fields only; disconnected or stale temperatures stay unavailable, never synthesized. Early real response uses display-only sample and wake observer, no extra BLE reads or altered thermostat decisions.
- Explicit local/simulator actions: settings, themes, daily challenge, profile save/select supported with readback, lighting and curves, names/hex editing, result/history/achievements, HUD; check active source test results before claiming individual gates.
- Physical actions: require a verified current Puffco identity in explicit caller-owned Live mode AND serialized core scoped admission before validated handler. No reconstruction of unsupported device/firmware operations. CARTA preview remains read-only and separate from Puffco heater/control fields. Unknown/incompatible device formats or stale identity must fail closed.
- Local API & voice: real service only with explicit local owner opt in; verify actual worker/listener/WS release on shutdown. Local loopback may expose private data to other local processes; no unrestricted external bind or real microphone in test. Do not enable automatic services based solely on migrated defaults.

## Release gate
Production build must have only Rune frontend (no egui/eframe direct or transitive), tested exact source, scoped owner lifecycle, actual visual parity reviewed, explicit device compatibility limitations, no preferences overwritten during migration and original executable available for rollback. Package clean source-built executable with docs/licenses, never package private service/device logs or user configuration. Real hardware validation must be separately supplied by the owner, without agent-initiated physical actions.