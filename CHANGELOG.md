# Changelog

All notable changes to Dewpoint are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.6.5] - 2027-01-01

- Reduce idle GPU use across pages and the HUD. Repeated device readings now update in the background without redrawing unchanged content. Live diagnostics and device controls still refresh.
- Play a Mood Lights preview once when you select an effect. Active device effects keep animating.
- Show glass immediately with its controls, use a neutral tint for Clear glass by default, and preserve saved material choices. Remove the opaque hover background on the sidebar profile and the idle badge.
- Customize the toolbar’s Dynamic Island and choose Simple or Advanced notifications with adjustable placement, material and timing.
- Add optional sounds for confirmed saves, connection changes and errors. Sounds start muted and have separate volume and event controls.

## [1.6.4] - 2026-12-31

- Recover legacy null preference scopes without losing saved data; prevent invalid writes and show persistent save errors in Settings and the affected action.
- Restore default local backups, explain what is included and reveal verified saved backups in Explorer.
- Remove redundant telemetry disclaimers and explain each measured field directly.
- Open the mini-player on heating with the configured HUD position, preserve manually opened windows, and respect dismissal.
- Route optional Voice Coach speech through Pocket TTS while Hands-Free listens; keep explicit Stop requests usable without a recognized wake during a verified matching session.

## [1.6.3] - 2026-12-31

- Bring Flash Profiles, Achievements, Settings and profile sheets back to the common glass controls and typography. Tiled profiles show all four slots with a single selected draft; Five across uses genuinely compact badge cards.
- Add Device Care and Session Heat to dashboard layout editing, including offline layout previews; use one-step cleaning logs and optional reminders.
- Replace the retired challenge tile with daily, weekly and monthly creative and customization goals; keep cumulative badges and earned cosmetics, with no new session-count unlock thresholds. Restore previously earned cosmetics silently on relaunch and celebrate only new grants.
- Rebuild the profile dialog around a live avatar, local draft edits, collection and explicit Save/Cancel. Remove redundant Profiles & Recipes and Progress Settings pages; retain Progress under Achievements.
- Make Session Cards reachable from history with a visual preview, direct export-size choices and explicit review before file export. Simplify the Updates status and action.

## [1.6.2] - 2026-12-30

- Introduced tiled Flash Profiles, expanded achievement layouts, two-column Settings, unlockable cosmetics, profile customization, device care reminders and live HUD appearance preview.

## [1.6.1] - 2026-12-30

- Added continuous glass material controls, narrow History inspector, Appearance navigation and local speech/voice refinements.
- Add a device-free sample replay to the Control Deck and empty Session History, with playback, drag and keyboard seeking. Show recent saved sessions instead when available; the sample never writes history or sends device commands.
- Polish the dashboard and editors with shorter labels and clearer empty states, a five-shape Curve Studio starter gallery, and more usable compact layouts.
- Simplify Settings with grouped controls, directly selectable options, and search that reveals the matching control. Keep essential voice, HUD, device, data recovery and update controls accessible without changing saved preferences.
- Keep Session History's selected device, counts, record list and detail consistent; apply device filtering before the display limit and prevent deletion of a hidden selection.

## [1.6.0] - 2026-12-29

- Finish the 1.6 device-free compatibility milestone: retain terminal monitor cleanup ownership, reject stale-generation revival, preserve explicit manual/preset/standby/unknown selection and nullable charging/setting status, sanitize malformed advertisement identity hints, and keep monitor status visible on compact HUD and device panels. API contracts and device-free regressions are included; no new device commands or physical qualification.

- Begin 1.6 compatibility groundwork with honest CARTA battery readings (unavailable instead of fabricated 100%; valid zero/full preserved across API and UI), passive monitor freshness while health probes are pending, more precise name-only discovery, and explicit separation of advertised model hints from verified protocol family. CARTA remains monitor-only; no new hardware qualification or control commands.

## [1.5.1] - 2026-12-29

- Make Clear glass neutral and more transmissive without losing contrast or refractive edges; add keyboard-operable appearance sliders, including 25-250% workspace scale, discrete glass detents, and correct pointer-release opacity. Preserve existing appearance preferences and voice control bindings.
- Improve idle connection reliability: reset Lorax transport failure streak only for exact matching device replies (including rejected optional commands), clear intentional sleep after verified explicit Wake, and mark unknown operating state stale instead of connected-ready. Preserve opt-in reacquisition and mandatory physical guards.
- Fix remembered-device discovery and failed setup cleanup, Proxy curve terminal races and urgent Stop during setup, spoken-reply lifecycle and coherent wake status snapshots; restore complete synthetic updater package verification.

- Refine optical glass after owner feedback: restore luminous theme color, translucent material and dimensional edge highlights, strengthen the bounded functional-glass lens, keep high contrast opaque, add a material preview, and refine Apple-inspired typography and grouped controls across the dashboard and editors.

- Overhaul the whole Rune UI using Apple Human Interface Guidelines design principles adapted to Windows: distinct glass navigation and modal controls, calm content surfaces, semantic contrast and stable focus/hover, clearer dashboard and HUD, responsive studios, history and settings, and integrated readable overlays. Preserve existing themes, voice/device behavior and saved data.

- Simplify Settings and Appearance: keep essential microphone, device, and speech model controls visible, reveal advanced recognition, optional vision, practice, file management, device identifiers and HUD positioning on demand, and improve narrow-window layout. Settings search opens the matching disclosure; existing behavior and saved values are preserved.

- Retire diary-style session annotation controls and keep Session History focused on recorded device telemetry, replay, comparisons and sharing. Preserve previously saved private data, local backups, and safety recovery records; do not delete existing session history.
- Add a playful, forgiving device-temperature tracking grade with a reachable S+ on sufficiently observed, stable traces. No reward for longer heating or consumption; incomplete or unreliable observations remain ungraded. The grade does not infer draw strength, material extraction or personal skill. Existing scores, earned rewards and device safety constraints are unchanged. Device-free tests include ideal and imperfect tracking, missing observations and legacy compatibility; live acceptance remains separate.

- Introduce Progress V2 in Settings and a dedicated Achievements subtab, with useful device tracking, care and creative/cosmetic goals. Preserve historical badges and XP without new heating-duration or frequency milestones.
- Accept clear addressed natural heating phrases including "heat up the chamber" and "get the session going"; shorter actionable ambiguity feedback, existing physical and wake-word safeguards intact.

- Voice V2: typed local read/set/relative requests for 37 controls, including workspace scale, main/HUD glass and opacity, captions, coach, toast style, reminders and explicit General toggles using existing confirmed settings receipts; spoken absolute temperatures populate only the validated local target draft; natural addressed compound Start and Stop correction grammar, without bypassing wake, negation, review or physical admission. Separate text/ASR benchmark and verified model comparisons; retain Base Balanced.

- Extend the pinned, locally qualified resident Vulkan Whisper path to Small Accuracy with model-specific memory caps, real prewarm and exact placement checks. On the development Radeon, difficult synthetic speech matched Small CPU routing in all 24 cases at approximately 103 ms median resident decode; actual human speech and other GPUs remain unverified.

## [1.5.0] - 2026-12-29

- Adversarial remediation: exact device/session/temperature admission across producers, bounded normal command mailbox and reserved Stop, default-read-only loopback API with explicit per-listener write mode.
- Separate staged download from explicit safe restart; retain and precisely validate curve recovery journals, preserve independently edited device profiles, and resume interrupted local backup restoration without silently replacing unknown edits.
- Hands-Free guide, bounded navigation history, spoken settings lookup, safe repeat, keyboard access, precise captions and pause/recovery; no automatic microphone or device action from setup or help.
- Faster history projection, durable no-op saves, bounded exact-byte store witness and memoized replay/history filtering, with measured device-free safeguards and limited memory use.
- Keep discovery generation-safe and bounded, prevent isolated startup registration, redact and cap CARTA reports, and preserve recoverable history on schema/read errors.

- Dewpoint Connect: improve Bluetooth host responsiveness, model detection and recovery, HUD presentation, local voice handling and connection diagnostics.
- Remove passive-card hover movement and bright flashes; unify single-line vertical alignment and multiline editor spacing; simplify picker model labels while retaining verification evidence.
- Heat Curve Studio v2: five generic shape starters, responsive custom-first chart editing and keyframe dragging, duration rescaling, and one-click code sharing. Preserve existing edited/custom curves and legacy share-code compatibility.
- Improve explicit addressed voice command punctuation, Coach setup/status, and visual cue priority. Keep Coach captions compatible with listening while requiring confirmed mic-off for spoken Coach output.
- Replace unsupported consumption, draw and elapsed-time scores for new recordings with measured telemetry and explicit missing-data status. Preserve legacy values/rewards and retire non-verifiable challenges. CSV exports distinguish measured values from absent legacy scores.
- Add automatic exact input selection, fresh-setup Base Balanced, bounded Tiny search-width improvement and optional pinned offline Kokoro voice with voice-specific English pronunciation. No model bundled; real human recognition and voice quality remain separate acceptance gates.
- Add owner-auditioned Pocket TTS 18M offline voice as the recommended new output provider, with explicit install and a separate legacy Kokoro selection. Natural spoken battery and temperature sentences, cancellation and lifecycle-scoped installed-file preverification; both shipped voice runtimes remain CPU-only. No silent model download or fallback.
- Preserve 200 ms more buffered speech onset and expose uncalibrated Whisper token diagnostics from the same inference. Confidence is descriptive, not physical-action authorization; ambiguous requests do not gain a heating route.
- Support a separately qualified resident Pocket TTS helper while voice is enabled and unmuted, with unload on mute and bounded PCM streaming. The public 1.5.0 package uses the same verified Pocket model on demand; the private resident helper and optional models are not bundled.
- Add Auto/CPU/GPU Whisper preference for a separately pinned, locally qualified Vulkan Tiny/Base runtime; verify physical adapter, dedicated budget, actual model placement and discarded synthetic prewarm before opening the microphone. Explicit GPU reports unavailable rather than substituting CPU. This is a local development qualification, not a supported broadly distributed GPU runtime yet.
- Enable connection as soon as a unique compatible device is streamed by the active scan. An explicit selection retires discovery, waits for confirmed adapter stop, and invalidates stale scan-generation events; active-session and device capability gates remain in place.
- Recognize exact addressed `heat up a dab` and an ordinary bounded lead-in hesitation before an explicit session request. Existing explicit wake, Direct preference, cancellation priority and physical admission remain unchanged; ambiguous or conflicting words are not promoted to a start.
- Device-free release gates passed; actual Bluetooth performance, supervised physical-device and microphone acceptance, signed installed-update migration, and wider GPU/helper qualification remain separate checks. See the Connect checklist.

## [1.4.1] - 2026-12-29

- Refine action notifications into compact, icon-free rows with exact acknowledgment and observed-state feedback, selectable Compact/Clear glass/Solid styles, and top-layer placement that remains above hovered navigation.
- Correct nested glass card hover ordering and reserve space for reflective edges; make slider feedback restrained and rounded.
- Show Start only when idle is verified, Stop during heating or uncertain/pending Start, retaining existing safety admission.
- Add bounded backdrop-based glass lens refraction, keeping card text and controls crisp, with a compatible fallback.
- Extend workspace scaling to 25-250% with live layout editing and recoverable controls.
- Reduce host-side Bluetooth delays through bounded grouped read-only transactions, earlier telemetry and deferred optional diagnostics; retain scoped write barriers, identity and safety checks. Physical latency of the new grouping remains hardware-dependent.

## [1.4.0] - Included in 1.4.1 (not separately published)

- Rotate Peak Pro, Proxy, CARTA 2 and CARTA Sport on the disconnected Control Deck. Show a static list with pairing help or reduced motion. The picker still requires an explicit selection.
- Move status messages to the upper left with a frosted surface, state icons and hover-to-read behavior.
- Split microphone controls, spoken replies and local AI into separate views. Collapse history filters, all-time totals and report details until needed. Respect Windows and app motion preferences.

- Reorganize Settings into ten sections with multiword search, compact navigation, a dedicated dashboard and HUD section, and a Data & updates section for recovery, backups and storage.
- Add full-library journal search, custom tags, a local calendar, device and chamber filters, and filtering by overall rating. The recent-session snapshot stays bounded.
- Compare up to four sessions with synchronized replay, overlay and split charts, saved groups, data quality and explanations of stored score differences. Review an anonymous temperature-only animated SVG before exporting it.
- Add weekly and monthly reports, a preceding 90-day baseline, linked daily charts, rating and care comparisons, opt-in usage summaries, break reminders and offline history questions with linked results.
- Record available chamber and battery context for new sessions without recalculating previous scores. Keep unavailable measurements distinct from zero.
- Retain the post-1.3.0-r2 voice phrasebook, accessibility and lighting controls. Voice navigation returns to recent history for score, filter and last-session commands.

## [1.3.0-r2] - 2026-12-28

- Fix scoped Start and other physical controls failing with "stale or unverified telemetry" after slow real Bluetooth verification. Freshness is now anchored to the admission start instead of rejecting the observation because the Host's own read-only checks took longer than four seconds; the 5-second read budget and all identity, profile, slot and thermal checks remain.
- Make the wake phrase optional in Voice settings. Required and Optional choices persist; optional mode accepts direct commands in Local Whisper while physical actions stay reviewed and Direct Start still requires an exact bounded phrase.
- Carry the minimized Daily Challenge sidebar tab under Manage Puffco from revision 1.3.0-r1.

## [1.3.0-r1] - 2026-12-28

- Fix scoped Start, slot selection and curve verification timing out on working Bluetooth links under realistic latency. The bounded read-only admission budget is now 5 seconds instead of 1.5 seconds; profile, identity, thermal and readback safety checks are unchanged.
- Start Session Replay 2.0 in History: timeline scrubbing, 0.25x to 8x playback, zoom and pan, hover value inspection, warmup/active/interrupted/cooling phase bands, synchronized heater-power charting, and estimated draw markers with confidence. Draw markers are explicitly estimates from telemetry, not measured airflow.

## [1.3.0] - 2026-12-28

- Add the Dewpoint 1.3 "Rock Solid" update: resumable signed package and delta downloads with verified HTTP ranges, bounds and cleanup; resumed transfer size shown in update status.
- Add verified profile codec readback and original-slot setpoint reset across quick temp edits, with the strict device readback admission checks preserved.
- Add automatic local backups with configurable daily or weekly retention, selective preview and restore, storage inspection, and confirmed cleanup.
- Add a dedicated preview-first layout editor for scale, spacing, glass, atmosphere intensity, colors and page arrangements. Save writes preferences; Cancel or Escape discards. Dashboard drag, resize and hide controls appear only while editing.
- Enable GPU-first Rune rendering on Windows with a high-performance adapter preference, preserving explicit environment overrides and software fallback through Rune.
- Layer hovered glass cards above later cards and across column subtrees, reduce hover rise intensity, and remove the outer shadow band between adjacent cards.
- Polish the 1.2 desktop layout after release: hidden dashboard cards tray, dismissed daily challenge Show bar, responsive dashboard/sidebar at narrow widths, quieter plain-language toasts, and the reworked Mood Lights lower half, light-show grid, automation controls and History action spacing.
- Speed up release automation with stable SDK-keyed Cargo caches, cache reuse normalization, idempotent SDK compatibility patching, and parallel build, test and publish jobs.
- Verification: Rune application and runtime layer-order tests cover resumable downloads, backups, setpoint admission, layout editing, hover paint order and responsive pages; owner-supervised physical-device, microphone, long-session and installed-update checks remain listed in docs/1.3-checklist.md.

## [1.2.0] - 2026-12-28

- Add Dewpoint 1.2 "Flow & Story": optional Voice Coach with calm or playful cues, breathing pace, HUD captions and strict freshness, fault, mute and speaking guards.
- Add local Session Journal notes, tags, mood, effects and strain/concentrate labels, taste guide, Cloud Lab comparisons with sample/peer/range evidence, trends, personal records, profile collections and editable factory curve presets with Reset presets restoring factory defaults while keeping custom curves.
- Add local animated SVG and PNG share cards in square, widescreen and story sizes with optional graph, tags, custom background, privacy preview and no automatic uploads; add non-consumption challenge paths, inert reviewed profile recipes, theme studio presets, backup/restore center with preview and deferred restore, diagnostic snapshot with private-field exclusion, and update history/blocked reasons.
- Add chamber care, owner-confirmed maintenance history, battery estimates with run counts, thermal guardrail explanations, Connection Doctor timings and copyable report, filterable device timeline, multi-device workspace, conversation memory, quick correction previews, per-device voice profiles and vocabulary sync, and accessible hit targets and keyboard dashboard reorder controls.
- Simplify Settings into task-based sections with plain-language labels, readable Control Deck dial and current-profile card, reliable drag and keyboard reorder controls, and clearer voice setup wording.
- Add a Hidden Cards tray so collapsed dashboard modules can always be dragged, reordered, or shown again; let the dashboard use full width when the right column is empty and stack columns on narrow windows.
- Collapse the Daily Challenge card to a compact bar when dismissed, with a clear Show button; suppress noisy action toasts, skip toasts for dismiss/show, and rewrite remaining action feedback in plain language.
- Make the desktop window much more resizable (720x520 minimum) with a compact icon sidebar on narrow widths, responsive result modal, full-width stacked dashboard on small windows, and clear all application compiler warnings.
- Improve liquid-glass styling across panels, lenses, HUD and subtitles, Curve Studio visuals and chart readability, and simplify onboarding and settings copy.
- Improve long-session BLE stability: enable the Windows GATT keep-alive before bonding with background retry, request balanced connection parameters, recover the same connection and subscriptions in place after a link hiccup or PC resume, let writes wait briefly for recovery, and grant transient failures a bounded grace window before dropping the device session.
- Speed up release automation with stable SDK-keyed Cargo caches, idempotent SDK compatibility patching, prebuilt signing and delta helpers, and parallel build, regression test and publish jobs.
- Device-free verification: Rune 9 library and 418 application tests passed with 1 ignored; core 306, voice 143 with 6 ignored, API 30, installer 8; AI 64 library and 5 CLI tests passed with 1 ignored; Python release tests 16 passed. Real microphone, Bluetooth long-session, device heating and installed-update acceptance remain owner-supervised checks.
## [1.1.1] - 2026-12-28

- Fix update admission on 1.1.0 packages: the bundled whisper.cpp license notice is now an expected static package file instead of being rejected as an unlisted file, which had blocked the updater before it could check or install an update.
- Verified complete package admission with the whisper.cpp notice and preserved all existing path, receipt, notice-tree and protected-data checks. 1.1.0 installations still need the 1.1.1 installer once, because the already-installed 1.1.0 binary rejects its own package before checking updates; future updates use the fixed policy.

## [1.1.0] - 2026-12-28

- Add Session DNA insights and explainable tuning advice, flavor/clouds/smoothness/overall ratings, personal sweet-spot and profile recommendations, and same-family personal baseline comparisons in the result modal and history.
- Add read-only natural history questions, five-second contextual follow-ups, validated harmless command aliases, selectable SAPI voices with response length and humor styles, interruptible spoken replies, saved-slot vocabulary, and custom Whisper vocabulary hints without command bias.
- Add four prestige ranks, collectible Solar style, pinned achievements, four unlockable HUD designs, animated four-times replay with estimated draws, five-background SVG score cards, and technique-focused steady-hand notes.
- Add eased glass hover reflections, selectable gradient/tint themes, optional ambient particles, an animated cooling ring, direct dashboard drag/size/hide controls, a floating mini-player, and reusable A/B/C theme presets.
- Add persisted per-device connection quality timelines, battery discharge estimates with learned typical life, chamber inspection reminders and dated history, persisted connection/heating/charging events, multi-device history filtering, and category-specific error troubleshooting.
- Add an isolated persistent local Whisper worker with bounded PCM/vocabulary frames, verified pinned runtime/model, bounded cancellation and respawn; move AI inventory loading off the UI thread.
- Add signed incremental update generation with verified round-trip and smaller-only publication, existing full-package fallback and rollback restoration checks, plus Bluetooth GATT keep-alive and native decoder notices.
- Local verification: Rune 9 library and 387 application tests passed with 1 ignored; core 302, voice 142 plus one doc test with six hardware tests ignored, API 38, installer 8; AI 64 library and 5 CLI tests passed with 1 ignored; Python release tests 16 passed. Real microphone, Bluetooth, device heating and installed-update acceptance remain owner-supervised checks.

## [1.0.4] - 2026-12-27

- Added voice practice, opt-in spoken status, read-only follow-ups, a hold-to-record shortcut and partial Whisper captions for longer speech.
- Added weekly recaps, score comparisons, animated results, offline report cards, Solar rewards and adaptive HUD customization.
- Added device diagnostics, per-device preferences, searchable Settings, tray navigation, update progress and version news.
- History keeps one previous session list locally, including recently deleted sessions. Recovery merges missing sessions at restart. See [the patch checklist](docs/next-patch.md) for live acceptance checks.

- Rework session scoring (v2): under-target cooling while the chamber is in the vapor band now earns Cloud Pull points instead of being treated as tracking error, Consistency is the main 45-point component (estimated draw rhythm when available, thermal tracking consistency otherwise), and harder consistent pulls raise the score. Overshoot above target earns no pull and still lowers Smoothness; erratic pulls lose Consistency. New 100-point weights: Consistency 45, Cloud Pull 25, Stability 5, Extraction 10, Completion 10, Smoothness 5. Calibrated against 12 recorded legacy sessions: the final curves keep steady flat sessions at B, soft pulls at A, steady 12-18°F pulls at S/S+, and rough sessions around C instead of D, while the vapor band extends to 430-590°F so high-temperature sessions keep Extraction points. The same historical traces score 62-84 (3 A, 6 B, 3 C, no D) instead of mid-40s to low-50s. Legacy pre-v2 records remain readable and keep their stored breakdown and grades.
- Update session history, the result card and the live HUD score bars for the v2 breakdown, replacing the old Precision metric and "tracking error" wording on new records while preserving legacy display for older records.
- Hold a Windows GATT session keep-alive for the lifetime of each BLE link, released on explicit disconnect, to reduce idle disconnects. Long-session Bluetooth stability and live microphone timing still need hardware validation.
- Make the top-bar updater control more dynamic: dedicated download, refresh and alert icons, a continuous spinner while checking, downloading or installing, a pulse when an update is ready or retryable, and stronger active styling.
- Show failed device-control requests in a clear popup instead of only a transient status toast. Device-reported or device-state failures are labeled "Device error"; requests stopped before reaching the device are labeled "Action blocked". Dismiss with the button, Escape, or clicking outside; no action is retried or changed.
- Fix Direct Start rejecting the in-app example "Puffco start". Direct Start now accepts a bounded exact wake plus "start", "start heating", "heat up", "heat it up" or "start it up" (with optional now and courtesy), alongside the existing dab/session phrases; voice settings show the exact matching examples. Negation, questions, numeric/timed requests, partial/fuzzy matches and mixed Start/Stop remain rejected or Stop-first.

## [1.0.3] - 2026-12-27

- Correct malformed HUD temperature/battery/trend symbols and reserve caption height for wrapped transcripts and replies without redundant top padding.
- Flash Profiles numbered slot clicks now use the verified selection path; show confirmed active slot and explicit unavailable reasons rather than only focusing a draft.
- Include the exact temperature register or saved slot in decode errors. No battery, thermal, or profile safety limits are relaxed.
- Explain missing wake words and unrecognized commands; keep voice command feedback visible across background polling, route supported navigation (including Appearance), and explain when a physical action must use manual controls.
- Make local AI installation, mode, explicit recording, early Finish, transcript review and status visible without scrolling past model tiers. Local AI mode is not automatic microphone capture.
- Verified previously completed isolated signed 0.9.0 to 1.0.2 update: correct manifest sequence and replacement package contents; visible GUI and user-install update remain separate checks.

- Hardened atomic history/settings saves and AI config/manifest commits: failed replacement never copies over the previous known file, and failed unreadable/corrupt-store recovery blocks saves rather than destroying original data. Show persistent recovery warnings in app.
- Prevent stale Flash Profile drafts from being silently rebased; preserve compact Proxy animation on hex color edits and require explicit review after conflicting changes.
- Persist last HUD position through Escape and close during resize; coalesce rapid spoken placement preferences without disarming recognition.
- Reduce observed active Windows voice poll cadence from 350 ms to 100 ms while listening; inactive/service-only behavior unchanged. This is scheduling, not measured end-to-end speech latency.
- Enforce the same 240-character AI prompt limit in app, CLI and native runtime, refuse silent truncation, avoid misleading successful-command fallback, and preserve installed model/config data across replacement failures.
- Require literal loopback HTTP and WebSocket authorities/origins when present; reject malformed or duplicate authority/origin headers.
- Installer refuses unrelated destinations and preexisting transaction folders, preserves changed/unknown files in a reported previous-installation backup, and leaves an identical reinstall untouched.

- Correct Peak Pro saved XL intensity: exact manufacturer 1.5 is preserved, selectable and displayed as XL; a newly authored XL setting or activation requires a verified compatible 3DXL chamber. Proxy bounds remain unchanged.
- Report the raw secondary heater sample accurately as measured/null plus explicit status. The exact reserved Proxy sentinel is distinct from malformed or failed telemetry; fresh primary chamber telemetry remains required, and measured secondary readings remain subject to the configured cutoff. No guessed temperature is produced.
- Remember-device decline survives same-device reconnect during the current app run without replaying a write across connection epochs; another device still prompts.

- Voice is exclusively local Whisper, prepared only on explicit Enable voice; remove Windows speech and online dictation from live admission and settings. Pinned model/runtime and requested endpoint verified before capture, exact wake gating, bounded UI-only follow-ups, typed device-command review, scoped direct Stop and idle slot selection, optional Confirm confirmation, stale/cancelled transcript rejection.
- Make the live microphone list recoverable during capture failures; enumerate active WASAPI endpoints with verified Windows default and preserve compatible saved SAPI identities.
- Fresh installs default to Direct start, while explicit Confirm remains optional. Direct mode accepts a bounded clear wake + Start request (leading hey/hi/ok/okay/yo/please, start/begin, optional a/the/my/new/fresh, dab/sesh/session/dab session, trailing now/please/thanks/thank you) through the same device, profile, thermal, duplicate-start and visible-surface admission with no countdown or second phrase. Corrected, negated, quoted, partial, timed/numeric, mixed Start/Stop, hesitation-filled or uncertain phrases never heat; mixed Stop takes priority. An eight-second one-use Stop grace is scoped to the admitted start.
- Expand natural voice aliases, read-only status answers, numeric/unit parsing, and explicit temperature/duration request review; repair the custom wake editor so its centered empty placeholder and draft survive background service polling.
- Polish HUD subtitles and responses with layered glass, accent rails and dots, stronger title/body hierarchy and clearer distinction between heard text and route responses while keeping captions fully inside the card and viewport.
- Voice settings now show plain-language next steps in every preview, setup, listening, muted, and capture-failure state, wake-aware phrase examples for Direct and Confirm modes, and live custom-wake validation; muted/off/failed states no longer show misleading "Say" captions, and Confirm offers an exact cancel-start phrase.
- Observe local Whisper child completion through the Windows process handle instead of a fixed sleep. Synthetic pinned-runtime Tiny runs improved from 310 ms to 285 ms median across five fixtures; this is a synthetic benchmark, not a claimed live-microphone latency.
- Reduce scoped command path overhead: admission reads each profile leaf once (7 BLE reads for Start and slot selection instead of 10-12), engine timer ticks publish at most one snapshot, and accepted loopback API sockets disable Nagle. Verified with virtual/loopback tests only; no hardware timing is claimed.
- Speed up release packaging with single-pass ZIP verification, streamed final ZIP hashing, and level-4 deflate. Synthetic packaging benchmark improved from 1.258 s to 0.991 s (~21%) with a 1.26% larger ZIP.
- Fix dashboard profile tiles and daily streak badge overflow in resized windows; isolate AI configuration/model data in portable test launchers.
- Tune local speech domain prompt for Puffco/CARTA, preserve timestamped text and numerical signs, reject constant-offset silence. Cap Windows audio gain on transient peaks and reject low-confidence built-in wake substitutions.
- Hydrate voice preferences once before editing, show HUD heard/result separately and reset captions with the worker generation. Reject legacy live provider requests instead of falling back.
- Publish connection errors and require fresh first-poll state; block device switches during active/pending sessions.
- Require a complete dedicated update root and recheck after prior app exit under the updater lock. Store CARTA test reports outside the replaceable directory.

Automated and owner-supervised checks cover the device-free paths and the recorded synthetic benchmarks above. Real microphone recognition, live command-to-device timing and every hardware/speech combination still require owner-controlled acceptance; no new live hardware heating claim is made by this release.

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
