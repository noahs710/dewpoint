# Dewpoint R7: CARTA connectivity and Rune rewrite review (read-only)

Scope: Carta path in `crates/dewpoint-core` (carta_transport, carta_protocol, carta_log, ble, engine, snapshot), `rune-preview/src/**`, `rune-preview/Cargo.toml`, `rune-parity/*` (R6-REVIEW, R6-README, PARITY, USER-ACCEPTANCE, MIGRATION, NATIVE_ALPHA, package_rune_preview.py), Rune SDK feature/tooling gates, btleplug 0.13.7 WinRT backend source, and public Carta protocol sources. No source files, Cargo files, scripts or git state were modified.

State: 2026-12-27 ~08:10 EST. Concurrent updater/release work was editing `rune-preview/src/{updater.rs,main.rs}`, `binding_drafts/settings.rs`, `Cargo.toml` and adding `installer/` while this review ran (R6 freeze was 07:39; R6-REVIEW has no updater). No cargo build/test was run, to avoid racing those builds. Carta parser behaviour was checked against the real capture vectors in OpenCarta's `CartaParserTest.kt`. Line numbers are pinned to the file state at review time; function names are included so anchors survive drift.

External reference: [OpenCarta](https://github.com/stefexec/OpenCarta) (`PROTOCOL.md`, `index.html`, `CartaBleManager.kt`, `CartaProtocol.kt`, `CartaParserTest.kt`). It is the only public Carta BLE implementation found, and its README reports it tested on Carta Sport and Carta 2. No other Carta BLE implementation (dab-rig or similar) was found. Focus V's 2026 Carta 3 line is not covered by this protocol.

---

## Verdict

**CARTA: not first-try safe as currently coded. Estimated 45-55% for first-try connect + first reading.** The transport mechanics are largely correct: UUIDs match OpenCarta, channel validation is strict, btleplug 0.13.7 WinRT `subscribe()` does write the CCCD, and the notification stream is created before subscribing. What is missing is the `0xdd` handshake that every known working client (OpenCarta Android, OpenCarta Web, official app captures) sends immediately after enabling notifications. OpenCarta's PROTOCOL.md 3.1 says that frame "triggers the Carta to dump its configuration and preset tables (0xce, 0x99, ...)". Passive streaming without it is unproven, and the single read fallback is the only other path to a first reading. Two strict parsers add avoidable failure modes: the fixed-offset advertisement parser and whole-frame rejection on unexpected status enum values. First-try **connect** is much stronger than first-try **reading**. Adding the `0xdd` handshake and relaxing the two parsers should raise first-try confidence to roughly 80-85%.

**Rune rewrite: strong foundation, not yet polished release quality.** Rune is genuinely the frontend (native window, retained paint, partial damage, layer effects, accessibility, TextEdit, Shape, tray, shared HUD, native updater) and R6 fixed real defects. Remaining gaps are evidence and finish: no shipped-binary visual captures since R6 (newest PNGs in the repo are pre-R6), no connected-session frame/CPU measurements, dev-only Rune features (`devtools`, `headless`, `png`) compiled into the 53 MB release with no release LTO/strip profile, release `--snap` captures impossible by construction, a hand-rolled command palette input, unbounded wide layouts, ad-hoc radius/spacing values, raw Rust Debug strings in user toasts, and an in-flux updater panel that hides version/error detail and pending states.

---

## Prioritized findings

Severity: blocker = will likely break the first hardware test or a release gate; high = likely user-visible failure or large cost; medium = polish or robustness gap worth fixing before release; low = follow-up.

| ID | Sev | Area | Finding | Anchor | Fix |
| --- | --- | --- | --- | --- | --- |
| C1 | Blocker | CARTA transport | No `0xdd` UTC handshake is sent after subscribe. Every working client sends it right after enabling notifications; OpenCarta says it triggers the 0x99 dump. Status is currently passive-only plus one read. | `carta_transport.rs:281-370` (`connect`), `:322-329` (subscribe only), `:343-358` (one read after 1.5 s) | Discover write char `1011123e-8535-b5a0-7140-a304d2495cb9` (props 0x06, write-without-response), send 12-byte `dd 0c YYYYhi YYYYlo MM DD HH MM 00 00 00 dd` in UTC after subscribe. No heat/settings/LED writes. Log `HandshakeSent` / `HandshakeFailed` and continue passively on failure. |
| C2 | High | CARTA discovery | Advertisement parser requires exactly 20 bytes, 4-char alphanumeric model at 1..5, 9-char alphanumeric serial at 6..15, battery <= 100. Carta 2 model/serial format is only proven for the `S3BL` example; any other length or punctuation drops the device (or hides it unless the service UUID is also advertised). | `carta_protocol.rs:57-62` (`parse_advertisement`), `ble.rs:77-89, 113-117` (`classify`) | Use OpenCarta's delimiter parser: require `{`..`}`, find `|`, `~`, `^`, battery one byte before `^` (optional if > 100), trim model/serial without fixed positions or alnum-only. Keep service-UUID path. Add an event when company 0x0211 is present but parsing failed (length only). |
| C3 | High | CARTA protocol | Whole status frame is rejected if unit is not 0x11/0x22, battery > 100, or charging byte is not 0/1. One unexpected firmware value means zero readings and 4 s later "stale". OpenCarta's working parser accepts these values. | `carta_protocol.rs:30-49` (`parse_status`, lines 34-36) | Reject only bad framing (length 20, opcode 0x99, trailer 0x99). Accept unknown enum values: charging = byte != 0; battery clamped to 0..=100 (or Option); unknown unit treated as unavailable rather than dropping the frame. Add real capture vectors from OpenCarta tests as unit tests. |
| C4 | Medium | CARTA transport | Read fallback fires once at 1.5 s. If that read fails (GATT busy, timeout) or returns non-status bytes, there is no retry; if no notifications ever come, the session is permanently stale. | `carta_transport.rs:263-272`, `:344-351` | Retry the read up to 3 times (about every 2 s) while no status has arrived and the link is up; record ReadFallback/ReadFailed/ReadNoStatus per attempt. |
| C5 | Medium | CARTA / engine | Connect and disconnect block the single serialized Host task: up to 2 x 12 s connect + 0.7 s + 12 s discovery + 5 s per op; cleanup can take 10 s; there is no Cancel. Shutdown's 2 s budget then reports NotSubmitted. WinRT CCCD write is bounded at 5 s, which is tight if Windows shows a pairing prompt. | `engine.rs:2167-2198` (`op_connect_carta`), `:2159-2165` (`close_carta`), `carta_transport.rs:286-338`; `engine_session.rs:441-548` | Do connect/cleanup outside the Host loop (or add Cancel), raise subscribe timeout to 10 s, do not await cleanup inside the Host task, keep total attempt bounded under ~20 s. |
| C6 | Medium | CARTA / UI | Link loss calls `set_connection(Error, ...)`, which clears `connection.device_id`. The picker then hides "Disconnect CARTA" and the read-only hint; `can_close_carta` also requires `connected`. Recovery only works by clicking Monitor on the stale scan row. | `engine.rs:1187-1189` (`set_connection`), `:1364-1367`; `live_device_picker_view.rs:34-44, 226-272` | Keep the Carta id on the Carta info (or restore device_id after set_connection). Show Disconnect/Retry for a disconnected Carta and keep the hint visible. |
| C7 | Medium | CARTA test flow | `CARTA Test.cmd` hardcodes "R6" and data dir `...R6`; multiple runs append into one report with no timestamp/version separator; LinkFailed records no reason; all-device scan is not enabled for diagnostics. | `package_rune_preview.py:61-76`; `carta_log.rs:43-70` | Bump to R7, add a version/date separator line per run, add errors (short, no device ids), and set `DEWPOINT_SHOW_ALL_BLE=1` in the test launcher so a misclassified Carta is still visible as an unsupported row. |
| C8 | Low | CARTA UI | CARTA monitor reuses the Puffco gauge, which labels its centre "CHAMBER" and "degF"; standby vector (byte 4 = 0x11) decodes as Preset 1. | `binding_drafts/dashboard.rs:190-259` (`gauge`), `:1019-1060` (`carta_monitor`); `carta_protocol.rs:38` | Use "ATOMIZER" for Carta (or neutral label); treat low nibble 1..5 as a preset only when high nibble is 0x00. |
| C9 | Low | Scan | Normal (non-log) builds stop scanning 1.5 s after the first compatible device; a Puffco seen first can end the scan before a Carta is reported. Test-log mode uses 6 s, so the friend test is unaffected. | `engine.rs:2105-2109` (`op_scan`) | Keep the full 6 s whenever any device is found or at least 3 s settle. |
| R1 | High | Release size/startup | Shipped release compiles dev-only Rune features `headless`, `devtools`, `png`; rune-preview is its own workspace with no `[profile.release]` (root profile does not apply). Result: 53.0 MB exe, 23.2 MB ZIP, 170 notice groups. Release also cannot run Rune CLI capture flags because `tooling` is off, which explains R6's stalled release screenshot. | `rune-preview/Cargo.toml:7-11`; root `Cargo.toml:30-35`; `sdk/crates/rune-host/src/app/flags.rs:8-11`; `sdk/crates/rune/Cargo.toml:112-160` | Split features: release = full-runtime, text-full, text-edit, cpu-boot, accessibility, retained-paint, partial-damage, layer-effects (+ desktop-shell for tray); dev/test feature = headless, devtools, png, tooling (enable via dev-dependencies or a named feature). Add `[profile.release] lto="thin", codegen-units=4, strip=true` (do NOT set panic="abort": Rune catches handler panics per frame, `rune-runtime/src/runtime/frame.rs:509`). Measure exe/ZIP/cold start before and after. |
| R2 | High | Evidence | No shipped-binary visual evidence for R6/R7. Newest PNGs under rune-preview are 2026-12-26 23:22 (pre-R6); R6 companion PNGs are not in the workspace or W:. R6 states release capture stalled. | `rune-preview/shots-*`; `rune-parity/R6-REVIEW.md` | Run captures from debug (or a `tooling` capture build), store R7 captures in the repo, and do at least one real-DWM screenshot on a non-black desktop. |
| R3 | Medium | Perf evidence | No frame/CPU data for any connected session; R6's high first CPU sample (94.3% of a core) is unresolved. Default Glass is sigma 12 (on), so every `panel()` and `lens()` adds a backdrop-blur layer pass. | `glass_surface_candidate.rs:9, 46-89, 91-132`; `R6-REVIEW.md` cost table | Build a profiling binary with Rune `frame-profile` and `RUNE_FRAME_LOG`; measure idle, heating (280 ms updates), and Glass Off/12/26 on the weakest target GPU before choosing the default. |
| R4 | Medium | Perf | Wallpaper is CPU-generated at 384x240 per theme on the UI thread, single-entry cache, stretched to full window (about 7.5x at 125% DPI), recomputed on every theme switch and switch-back. | `background.rs:6, 17-53, 55-72` | Precompute per palette or cache all 16 (about 5.8 MB) or render with Rune gradients/layer effects at native resolution. Removes theme-switch hitch and upscale softness/banding. |
| R5 | Medium | Perf / CPU | Every engine snapshot (600 ms idle, 280 ms heating, 2 Hz Carta) and every hover/press rebuilds the entire view; refresh does model syncs each new Arc; History formats up to 80 rows per build; service poll runs at 350 ms while API/voice run. Retained paint/partial damage help painting, not view construction. | `main.rs:511-648` (`refresh`), `:1472-1722` (`view`); `dashboard_view_model.rs:36-96`; `read_views.rs:70-104`; `service_controls.rs:265-277` | Memoize page models on Arc pointer + filter state; move formatting out of view; confirm cost with frame profile before optimizing. |
| R6 | Medium | UX / input | Command palette search is a plain label plus `on_key` Text/Backspace. No caret, selection, paste, IME, or textbox accessibility role; long queries are not clipped. Rune `TextEdit` is already used elsewhere. | `overlays.rs:177-253` (field 220-241); `main.rs:681-756` (`on_key` 697-713) | Replace with Rune `TextEdit` + `text_input` (as in `preference_ui.rs:377+`, `curve_text_input_candidate.rs`, `curve_transfer.rs`). |
| R7 | Medium | UX copy | User-facing toasts show Rust Debug enum names via `{e:?}`, e.g. "Device action unavailable: StaleIdentity", "Control not applied: SessionActive". | `main.rs:282, 359, 388, 429, 454`; `simulator_state.rs:60, 78`; `service_controls.rs:195, 211, 217`; `curve_text_input_candidate.rs:151`; `live_binding_candidates/studio.rs:150, 182, 185` | Map gates/denials to short human text; keep Debug for logs only. |
| R8 | Medium | Visual / design system | No spacing/radius scale: observed radii span 2.5 to 90 (3,4,5,7,8,9,10,11,12,13,14,15,16,18,20,22,24,25,28,36...), gaps 1 to 38. Glass hierarchy is 28 sidebar / 24 panel / 18 plain panel / 13-16 cards / 10-12 controls / pill. Sidebar width is 220 pt vs PARITY 244 pt. | `main.rs:850-1034` (`side`), `glass_surface_candidate.rs:46-132`; all page modules | Define shared constants (radius: slab 28, panel 24, inner 14, control 12, pill; spacing: 4/8/12/16/24) and apply them; document any deliberate drift from PARITY. |
| R9 | Medium | Visual / resize | Content width is `window - 296` with no maximum; no `.max_w()` exists anywhere. Layout tests cover only 1180x760, 1440x900 and 1720x900. On 1440p/ultrawide/fullscreen, cards, text lines and the 580-unit chart viewBox stretch edge-to-edge. | `main.rs:1469-1471` (`content_width`), `:2453` (test sizes); `binding_drafts/dashboard.rs:477-482` (chart `view_box`) | Add a max content width (about 1280-1400 pt, centred) or a wider multi-column layout; add 1920x1080, 2560x1080, 3840x2160 and maximized/fullscreen layout tests. |
| R10 | Medium | Updater (in flux) | Updater panel discards version strings and error detail, keeps the button active during Checking/Downloading/Installing, gives `DownloadRequired` no install/download action (only `Ready` gets Install), sits at the bottom of the About card below six other cards at minimum size, and has no toast feedback. `DEWPOINT_UPDATE_E2E=1` auto-installs for tests. | `updater.rs:25-28, 48-52, 69-113`; `binding_drafts/settings.rs:611` | Show version and sanitized error text; disable button while busy; add explicit action for DownloadRequired (or document that Check performs it); move to its own card near the top of the right column or sidebar; document the env knob as test-only. Re-verify after the concurrent agent lands. |
| R11 | Low | Motion | Only one Rune spring exists (switch thumb). Hover/press/focus are instant paint states; pages, modals, toasts and gauge values change with no transition. | `binding_drafts/settings.rs:174`; `main.rs:811-822` | Use Rune animated values/springs for gauge temperature smoothing, toast/modal enter-exit and page crossfade; partial damage keeps idle cost low. |
| R12 | Low | Maintainability | Dead or duplicate scaffolding remains under `rune-preview/src`: `pages/` (8 files) is unreferenced, `simulator_binding_candidates/` and `profile_parity_candidates/` are unreferenced, `core_bridge_evidence_candidate.rs` and `hud_control_candidate.rs` are not module-declared, and active pages are split between `binding_drafts/` and `live_binding_candidates/` via `#[path]` in `bound_pages.rs`. R6 reported 59 app-binary warnings. | `bound_pages.rs:1-12`; `rune-preview/src/` | Remove uncompiled files, rename active modules to final names, clear app warnings before release. |
| R13 | Low | Accessibility | Roles/labels are mostly present (99 on_press vs 102 role, 90 focusable), but some press handlers lack roles/labels (curve_transfer 4 vs 1; service_controls 4 vs 2), and the palette field has no textbox role. | `curve_transfer.rs`, `service_controls.rs`, `overlays.rs:220-241` | Dump Rune's accessibility tree for each page and close the gaps; replace palette field with TextEdit. |

---

## 1. CARTA connectivity deep review

### 1.1 What is already right (verified against source and protocol)

- UUIDs match OpenCarta exactly: service `1011123e-8535-b5a0-7140-a304d2495cb7`, notify `...cb8` (handle 0x1b, Notify + Read), Telink company id 0x0211. (`carta_protocol.rs:4-6`; PROTOCOL.md 1.)
- Status decoding matches PROTOCOL.md 4.1 for every field Dewpoint uses: atomizer bit 0x40 in byte 2, unit byte 3 (0x22 C / 0x11 F), preset low nibble byte 4, remaining byte 5, current temp big-endian bytes 6-7, concentrate target bytes 10-11, battery byte 12, charging byte 16. All three real capture vectors in OpenCarta's `CartaParserTest.kt` (plus the 20-byte `{S3BL|...}` advertisement) pass Dewpoint's parsers as written.
- `exact_channel` (`carta_transport.rs:155-199`) requires the exact service and notify characteristic, rejects a notify UUID under a foreign service, rejects write-only properties, and refuses service tables containing Puffco UUIDs. A false positive candidate cannot be driven as a Puffco.
- Windows subscription is real: btleplug 0.13.7 `winrtble/characteristic.rs:114-172` validates NOTIFY/INDICATE and calls `WriteClientCharacteristicConfigurationDescriptorAsync` (CCCD). No manual CCCD write is missing.
- The notification stream is opened before `subscribe` (`carta_transport.rs:322-328`), so the first frame after CCCD enable is buffered, not lost.
- Windows scanning is active and parses scan responses: btleplug `winrtble/watcher.rs` enables Active mode and `peripheral.rs:300-330` merges manufacturer data from scan responses; `classify` accepts service UUID or vendor payload (`ble.rs:87-89`).
- Staleness and disconnect handling are sound: 4 s expiry, waiting/fresh/stale/disconnected distinct, measurements hidden when stale or disconnected, link-loss detected after two failed 1.5 s checks (`carta_transport.rs:216-238`, `engine.rs:2123-2151`).
- `forward_carta` handles a dropped sender even before the first change (`engine.rs:946-960`), and `op_connect_carta` captures the latest state at subscribe time, so a status arriving during setup is not lost (`engine.rs:2179-2195`).
- CARTA is read-only end to end: no write characteristic is looked up, no command is sent, all control intents deny CARTA (`control_intents.rs:78-80`, tests in dashboard/HUD/engine).
- `CARTA Test.cmd` isolates data via `DEWPOINT_DATA_DIR`, writes `CARTA-report.txt` next to the launcher, checks the header write with errorlevel, and launches `--live` (`package_rune_preview.py:61-76`). The log writer appends with an unbuffered File (each line reaches the OS) and never logs device names, addresses, serials or readings (`carta_log.rs`).

### 1.2 Ranked hardware risks (probability x impact)

| Rank | Risk | Prob. | Effect on friend test | Evidence and fix |
| --- | --- | --- | --- | --- |
| 1 | No `0xdd` handshake, so no `0x99` stream; read fallback also fails or returns non-status | ~40-50% | Connect and subscribe look fine (`Subscribed`), then `ReadFallback`, `ReadFailed` or `ReadNoStatus`, then `StatusExpired`; UI stays "Status paused" with no readings. | C1. OpenCarta sends `0xdd` immediately after CCCD enable; PROTOCOL.md 3.1 lists 0x99 among the frames it triggers. Fix: send handshake after subscribe, add `HandshakeSent`. |
| 2 | Strict fixed-offset advertisement parser misses the friend's unit (Carta 2 model differs, renamed device without service UUID in advertisement) | ~10-15% | Carta never appears as compatible; report shows `UnrecognizedVendorData` (company 0x0211 seen) or `NoCartaFound`. | C2. Fix: variable-length delimiter parser as in OpenCarta `parseCartaAdvertisement`; add `DEWPOINT_SHOW_ALL_BLE=1` to test launcher. |
| 3 | Strict status validation drops frames on a firmware variant (charging byte 2, battery > 100, unexpected unit) | ~5-10% | `MalformedStatus` once, then stale, even though the frame is otherwise valid. | C3. Fix: tolerant field decoding; keep framing checks. |
| 4 | WinRT GATT discovery or CCCD write exceeds timeouts on a slow/odd adapter; link busy | ~5-10% | `DiscoveryFailed` or `SubscribeFailed`; UI shows timeout or already-connected text. | C5. Discovery enumerates every service, characteristic and descriptor uncached; subscribe is bounded at 5 s. Raise subscribe to 10 s, optionally discover only the Carta service UUID, add a retry note. |
| 5 | Phone app or Windows still holds the Carta, so it does not advertise or refuses a second link | moderate, user-fixable | Empty list or LinkFailed. | README already tells the friend to close other apps. Windows pairing: no bonding is used by OpenCarta Android or Web Bluetooth, so no evidence of encryption requirements. |
| 6 | Read fallback succeeds once (`ReadStatus`) but no notifications follow | residual | One reading then stale; looks alive for seconds then pauses. | Expected if 0x99 only streams after handshake; handled by C1. |

### 1.3 Engine and UI issues on the CARTA path (detail for C5-C9)

- **Host blocking and shutdown (C5).** `op_connect_carta` awaits `connect_carta_monitor` inside the serialized Host task (`engine.rs:2175`). Worst case before failure is roughly 12 + 0.7 + 12 + 12 + 10 s (connect retry, discovery, subscribe, cleanup). During that time all other Host commands, including a disconnect or quit cleanup, queue behind it; the UI shows "Waiting for a response..." and disables picker actions. `EngineSession::shutdown(2 s)` will return `DisconnectReceipt::NotSubmitted` if the app is closed during a connect attempt. This is bounded and not a crash, but it makes a stuck adapter feel frozen with no Cancel.
- **Link-loss state (C6).** `Internal::CartaStatus` with `connected == false` takes the monitor, calls `set_connection(ConnStatus::Error, "CARTA disconnected")`, and `set_connection` rebuilds `ConnectionInfo` with `device_id: None` (`engine.rs:1187-1189, 1360-1368`). Because the picker's actions row is gated on `s.connection.device_id` (`live_device_picker_view.rs:226`), "Disconnect CARTA" disappears exactly when the user might want it. The dashboard still shows the disconnected Carta panel with "Wake your CARTA, open Device and scan again", and the old scan row's Monitor button still works (intent allows Connect when not connected), so recovery exists but is not obvious.
- **Gauge label (C8).** `carta_monitor` calls the shared `gauge()` whose centre caption is hard-coded "CHAMBER" with "degF" (`binding_drafts/dashboard.rs:232-246`). Values shown are correct (Fahrenheit conversion of current atomizer temp, reported concentrate setting, battery, charging, remaining time, atomizer state, preset).
- **Test launcher and report (C7).** The launcher is correct and robust for paths with spaces (quoted `set`, `cd /d`, `%~dp0`), and the report is written incrementally, so the friend can copy it after the test even if the app is still running. Caveat: default `minimize_to_tray` is true (`store.rs:102`), and the tray is registered in live mode (`tray_lifecycle_candidate.rs:48-96`). If the tray icon is visible, clicking X hides the window rather than quitting. The friend may think Dewpoint closed and relaunch; the single-instance guard then blocks the second launch. Tell the friend to Quit from the tray, or turn off "Minimize to tray when closed" before closing, or simply copy the report without closing first.

### 1.4 Calibrated confidence

Estimates, not measurements; based on code review, OpenCarta's tested behaviour, and btleplug 0.13.7 WinRT source.

| Stage | Now | With C1+C2+C3 (+C4) | Basis |
| --- | --- | --- | --- |
| Windows sees the Carta and Dewpoint lists it as "CARTA - read only" | ~85-88% | ~93% | Service UUID filter or vendor payload; active scan parses scan responses; parser strictness is main loss. |
| Connect + discover + subscribe on first click | ~88-90% conditional | ~90% | btleplug WinRT connect/discovery/CCCD verified in source; timeouts are the residual. |
| First valid reading arrives and keeps updating | ~55-60% conditional | ~88-92% | Main unknown is whether 0x99 streams without 0xdd; read fallback is the only backup today. |
| **First-try connect + first reading (overall)** | **~45-55%** | **~80-85%** | Product of the above. |
| Sustained 15 s of live readings and matching battery/setting | ~40-50% | ~80-85% | Adds unknown sleep/auto-off timing and firmware differences. |

Not verifiable without hardware: whether 0x99 streams before 0xdd on the friend's firmware; whether the 0x99 characteristic read returns a real packet; the Carta 2 scan-response model/serial layout; real WinRT timing on the friend's adapter.

### 1.5 What is verifiable without hardware

1. **Real capture vectors as unit tests.** Copy OpenCarta's three captured 0x99 frames, the 20-byte `{S3BL|...}` advertisement, and (optionally) the published `0xdd` frame bytes into `carta_protocol` tests. They pass today; adding them guards the tolerant parser and documents the source.
2. **New failure-path vectors.** Advertisement with a 2-char model, a space or dash, a 9-char model, and battery 0xFF; status with charging byte 2, battery 101, unit 0x33. Expected: advertised candidate still accepted; frame accepted with unknown fields neutralised, not dropped.
3. **Handshake ordering in a mock transport.** Extend the existing `monitor_replay_tests` with a recording fake write target: assert subscribe -> handshake write exact 12 bytes with UTC fields and trailer 0xdd -> stream handling; assert a write error logs HandshakeFailed and does not end monitoring.
4. **Read fallback retries.** Fake read failing twice then succeeding; assert ReadStatus eventually arrives; fake read returning zeros four times; assert three attempts only and no busy loop.
5. **Report/launcher contract.** Extend `test_package_rune_release.py` for the new header/data dir/env; run `CARTA Test.cmd` on a machine with Bluetooth off and assert `ScanRequested` then `AdapterUnavailable` in the report.
6. **Misclassification visibility.** Run the launcher with `DEWPOINT_SHOW_ALL_BLE=1` near any BLE device to confirm unsupported rows render and cannot be connected.

---

## 2. CARTA first-try checklist for the friend's build

### Before sending (owner)

- [ ] Land C1 (0xdd handshake), C2 (delimiter advertisement parser), C3 (tolerant status fields), C4 (read retries). Without C1, expect coin-flip results and plan for a second test round.
- [ ] Add the real 0x99 and advertisement capture vectors as tests; run the full Rune + shared suites.
- [ ] Bump `CARTA Test.cmd` to R7: header with app version and run date/time, data dir name, and `set "DEWPOINT_SHOW_ALL_BLE=1"`. Keep the 6 s scan, the writable-path errorlevel pause, and the privacy rules (no names, addresses, serials, readings, packet bytes).
- [ ] Update R6-README: add "Closing X may only hide Dewpoint to the tray; use Quit in the tray (or turn off Minimize to tray) before relaunching", and the SmartScreen/Unblock note.
- [ ] Smoke the packaged ZIP on a clean folder: (a) Bluetooth off -> report shows ScanRequested then AdapterUnavailable and the app shows the Bluetooth-off error; (b) Bluetooth on, no Carta -> report shows NoAdvertisements/NoCartaFound/UnrecognizedVendorData; (c) second launch while first is running -> single-instance message; (d) close via tray Quit -> report complete, exit 0.
- [ ] Record the final ZIP and exe SHA-256 and send the friend the exact ZIP; do not send only the exe.

### Friend steps (short, copy into the README if useful)

1. Right-click the ZIP -> Properties -> Unblock (if shown), then extract the whole folder to a writable local path (Desktop or Documents is fine; do not run from inside the ZIP).
2. Turn Windows Bluetooth on. Close the Focus V app on the phone and on any other PC. Wake the Carta and keep it within about 1 m. No heat session is needed.
3. Double-click `CARTA Test.cmd`. If Windows shows "Windows protected your PC", choose More info -> Run anyway. It is an unsigned source build.
4. In Dewpoint click "Open device picker" (or "Connect device" in the sidebar) -> Scan and wait 6 seconds. Look for a row ending in "CARTA - read only". If the Carta appears but says "Other Bluetooth device - Unsupported", take a screenshot; that is a classifier miss, not a device problem.
5. Click "Monitor", wait up to 25 seconds. When the row shows Connected, click Done to close the picker.
6. Leave the Control Deck open for 15-20 seconds. Compare with the Carta: battery %, Charging/Battery, Reported setting, Selection (preset/manual), Remaining, Atomizer attached/absent, and Live temperature if an atomizer is attached. Do not start a heat session.
7. If it stays on "Waiting for status" or "Status paused" for more than 5 seconds, or shows "Disconnected", stop here; the report is what is needed.
8. Copy `CARTA-report.txt` from beside the launcher (it updates live; you can copy it before closing). To exit, use Quit in the tray icon, or turn off Minimize to tray first, then close the window.
9. Send back: Carta model (Carta 2 or Carta Sport; Carta 3 is not supported), Windows version, whether battery and charging matched, whether preset/setting/atomizer matched, and the report file.

### Reading the report

| Report pattern | Meaning |
| --- | --- |
| `ScanRequested` -> `AdapterUnavailable` | Windows Bluetooth off or no adapter. |
| `NoAdvertisements` / `NoCartaFound` | Scan ran; no BLE devices or no compatible candidate seen. |
| `UnrecognizedVendorData` | Company 0x0211 seen, but the 20-byte payload failed the strict parser (C2). |
| `CartaAdvertisement` but no `Selected` | Device was listed; Monitor was not clicked or the click was gated. |
| `LinkBusy`, `LinkFailed`, `DiscoveryFailed` | Link refused, timed out, or GATT discovery exceeded 12 s. |
| `ChannelRejected` / `SubscribeFailed` | Service/characteristic shape differed or CCCD write failed. |
| `Subscribed` then `ReadFallback` + `ReadFailed`/`ReadNoStatus`, then `StatusExpired` | No status reached the app: matches the missing-handshake failure (C1). |
| `ReadStatus` only | One read succeeded; notifications never arrived. |
| `FirstStatus` -> `Streaming` then later `StatusExpired`/`LinkLost` | Live stream worked and then stopped; check distance, sleep, other apps. |

---

## 3. Rune rewrite review

### 3.1 Rune leverage map

| Rune capability | Used? | Evidence | Gap / opportunity |
| --- | --- | --- | --- |
| Retained paint + partial damage | Yes | `rune` features in `Cargo.toml:11`; R6 notes retained paint enabled | Not measured; add frame profile evidence (R3). |
| Layer effects (backdrop blur) | Yes | `BackdropBlur` in `glass_surface_candidate.rs:85, 129`; glass Off/12/26 saved in `glass.json` | Default is sigma 12 on every panel/lens; cost unmeasured on weak GPUs (R3). |
| Native gradients, borders, shadows | Yes | `linear_gradient`, `border_linear_gradient`, `box_shadow`, `shadow` in glass panels and gauge | Wallpaper still a stretched CPU bitmap (R4); consider native gradients or cached high-res texture. |
| Shapes / vector charts | Yes | `Shape` viewBox gauge (`dashboard.rs:190-259`), live trace chart (`:477-486`), history/curve charts | Chart stretches with unbounded width (R9). |
| Text + TextEdit | Mostly | Embedded fonts, `text()`, Rune `TextEdit` in profiles, curves, import, API port, mic picker | Command palette search is hand-rolled (R6). |
| Accessibility | Mostly | `role`, `label`, `checked`, `focusable`, focus rings, `accessibility` feature | A few role gaps and no textbox role on palette (R13); use Rune a11y tree dump as a gate. |
| Motion / springs | Barely | `animated_width(..., Spring::new(0.20, 0.0))` only (`settings.rs:174`) | Instant hover/press states, no page/modal/toast/gauge motion (R11). |
| Input / keyboard / shortcuts | Yes | `on_key` Ctrl+K, Ctrl+1..8, Ctrl+Alt+H, ?; command palette; modal Esc | Palette input lacks caret/paste/IME (R6). |
| Native window shell | Yes | Borderless transparent window, thresholded caption drag, 8 resize grips, `request_user_close`, `keep_running`, tray, shared HUD window | Wide/fullscreen layout unbounded (R9); tray close trap for the friend test (section 1.3). |
| Rune updater | Yes (in flux) | `rune_update` service + Windows platform in `updater.rs` | UI state gaps (R10). |
| DevTools / CLI tooling | Debug only | Debug + `devtools` parses `--snap`/`--tree` (`flags.rs:8-11`); R6 captures were debug renders | Release includes `devtools`/`headless`/`png` but not `tooling`, so release capture is impossible and binary is heavier (R1, R2). |

### 3.2 Performance findings

- **Release shape (R1).** `rune-preview` is a separate workspace, so the root `[profile.release]` (thin LTO, strip, codegen-units 4) does not apply. R6 measured 53,004,288-byte exe, 23,222,104-byte ZIP, 219-226 ms to first window, 86.7-131.5 MiB working set, and one 94.3% CPU first sample that was never explained. Dropping dev-only features and adding thin LTO + strip + codegen-units 4 is the cheapest size/startup win; verify with the same 3-launch protocol R6 used.
- **Glass cost (R3).** `Glass::DEFAULT = [1, 1, 2]` means sigma 12, tint 0.20, light 1.0 for every user. `panel()` and `lens()` each call `backdrop_blur`; a Settings page has about seven panels, Dashboard about six, plus the active nav lens. Rune batches effect backdrops, but there is no measurement on integrated graphics. Do not change the default blind; measure and then decide.
- **Per-snapshot rebuild (R5).** The wake path is efficient (no busy polling: engine notifications wake the frontend, service poll only while running, toast uses `wake_after`). The cost is in `refresh()` + `view()` on every change. History caps rows at 80, which bounds the worst case, but `SettingsView::from_snapshot`, `DeckView::from_snapshot`, `history()`, and `achievements()` still rebuild on every view call, including hover-only repaints. Memoizing on `Arc::ptr_eq` plus local filter state is low-risk.
- **Wallpaper (R4).** 384 x 240 x 4 bytes = 360 KB per theme, generated with 3 blooms per pixel; theme switching is rare, so this is a polish fix, not a blocker.
- **Dead weight (R12).** Uncompiled page/candidate files do not ship in the binary (not module-declared) but inflate builds/reviews and cause wrong files to be edited. The 59 warnings R6 reported are mostly unused imports in the SDK plus unused app code.

### 3.3 Visual and UX polish findings

- **Layout scale (R8, R9).** The Liquid Glass hierarchy is recognizable, but radii and gaps are ad hoc and there is no wide-screen breakpoint or max width. The only layout tests are 1180x760, 1440x900 and 1720x900. Add width caps and large-window tests.
- **Command palette (R6).** The search box is text painted as a label; it has no caret, no selection, no paste, and no IME. It is the most visible "custom input" left in the app.
- **Toast copy (R7).** Debug enum names ("StaleIdentity", "SessionActive") appear in toasts. This is the first thing a user sees when a gated click is denied.
- **CARTA panel (C8).** "CHAMBER" is Puffco vocabulary; use "ATOMIZER" for the Carta gauge.
- **Updater (R10, in flux).** Version and error detail are thrown away (`let _ = version`; `Error(_)`). During Checking/Downloading/Installing the button remains enabled and unchanged. `DownloadRequired` shows "Update available from GitHub Releases" with a "Check now" button and no install action, while only `Ready` gets "Install and restart". At 1180x760 the About card is the seventh card in a single-column scroll. The panel is a good start on Rune's native updater; it needs state-complete copy and a better location.
- **Tray close during CARTA test.** Default `minimize_to_tray = true` plus a working tray means X hides the window. The R6 README says "Close Dewpoint"; clarify Quit from tray or provide a test-launch override.
- **Capture evidence (R2).** The repo has no R6/R7 visual set. R6's companion PNGs (1180x760 debug DX12) are not present in the workspace or W:. The visual claims in R6-REVIEW cannot be re-checked from the repo.

### 3.4 R6 open items status

| R6 item | Status now |
| --- | --- |
| Release screenshot command stalled | Explained: release build lacks `tooling` (R1); no R6/R7 captures exist in repo (R2). |
| 59 app binary warnings | Not addressed in source; dead scaffolding still present (R12). |
| High first CPU sample 94.3% unresolved | Still unresolved; no profiling feature enabled (R3). |
| Profiling a connected session still warranted | Still not done; still no frame/CPU data (R3). |
| Central firmware uncertainty (0xdd handshake) | Unchanged and still the top hardware risk (C1). |
| CARTA read-only, no writes | Still true; adding 0xdd is the one write to weigh (clock sync/dump only, no heat/settings). |
| CARTA 15 tests / 342 shared checks | Unchanged in scope; real capture vectors and tolerant-field tests still missing (C2, C3). |
| Native alpha/glass | Mechanism unchanged; no new real-DWM capture evidence. |

### 3.5 Updater panel (in flux)

While this review ran, the concurrent updater/release agent replaced the `__RELEASE_PUBLIC_KEY__` placeholder with a hard-coded Ed25519 key (comment at `updater.rs:17-22`), added `DEWPOINT_UPDATE_E2E` (`updater.rs:25-28, 48-52`), and added a headless render test (`updater.rs:116-156`). Findings R10 are against that 08:07 state and should be re-checked after that work lands. Setup only starts the updater when `live_launch && windows` (`main.rs:496-500`), so preview and simulator builds show fallback copy and make no network call, which is correct. The 12 s initial delay and 12 h interval are reasonable. The E2E env knob auto-installs on ready; keep it undocumented for users and verify no release script sets it.

---

## 4. Top fixes before public release

1. **Send the `0xdd` handshake in the CARTA monitor (C1)** and add real capture vectors plus handshake-ordering tests. This is the single change most likely to decide whether the friend test succeeds.
2. **Relax the Carta advertisement and status parsers (C2, C3)** to OpenCarta's delimiter/tolerant behaviour, and make the test launcher show all BLE devices so a misclassified Carta is visible.
3. **Fix CARTA link-loss state and Host blocking (C5, C6):** keep device_id for the disconnected Carta, show Disconnect/Retry, move connect/cleanup off the Host loop or add Cancel, raise the subscribe timeout, retry the read fallback (C4).
4. **Refresh the friend build and README (C7):** R7 header/version/date in report, tray-quit instruction, Unblock/SmartScreen note, exact ZIP hash; smoke the three no-hardware paths before sending.
5. **Trim the release and add a release profile (R1):** drop `devtools`/`headless`/`png` from the shipped binary (keep them for tests/tooling builds), add thin LTO, codegen-units 4, strip; measure size, startup and working set before/after with R6's protocol.
6. **Restore reproducible captures and measure performance (R2, R3):** capture from a tooling/debug build, store R7 PNGs in the repo, profile idle + heating + CARTA 2 Hz with Glass Off/12/26 on the weakest GPU.
7. **Finish updater and command-palette UX (R6, R10):** show versions and sanitized errors, pending/disabled button states, an action for DownloadRequired, better placement; replace the hand-rolled palette input with Rune `TextEdit`.
8. **Polish pass (R4, R7, R8, R9, R11, R12, R13):** friendly error copy instead of Debug enums, one radius/spacing scale, max content width + 1440p/ultrawide tests, cached or native wallpaper, remove uncompiled scaffolding and clear app warnings, dump the Rune a11y tree as a gate.

---

Not verified by this review: any build or test run (concurrent builds in progress), real Carta hardware, real Windows DWM capture of current source, updater end-to-end network/install, or frame timings.
