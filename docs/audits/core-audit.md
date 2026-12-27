# Dewpoint core + api: public-release audit (read-only)

Scope: crates/dewpoint-core/src/* and crates/dewpoint-api/src/* plus crates/dewpoint-api/tests/api.rs. No files modified, no cargo build/test run.
State: another agent landed a daily-challenge feature in engine.rs, snapshot.rs, achievements.rs, daily.rs and server.rs while this audit ran. Line numbers are pinned to the file state at audit time and each item names its function so anchors survive drift (engine.rs is 2103 lines).
Legend: P0 = block public release, P1 = fix before release, P2 = follow-up. ASCII only.

## P0 blockers

- **P0 Local API is open to any web page** (server.rs:124 CorsLayer::permissive(), server.rs:144-152 WS upgrade, ws_loop server.rs:149-214). Any site the user visits can call http://127.0.0.1:8137/api/* (permissive CORS, no auth) and open ws://127.0.0.1:8137/api/ws (no Origin check) to start sessions, call quick-temp, set emergency_cutoff=false, or download /api/export (full history and traces). Binding to loopback does not stop browser requests or DNS rebinding. Fix: replace permissive CORS with an explicit allowlist (tauri://localhost, http://tauri.localhost, https://tauri.localhost, null only if the UI needs it); require an allowlisted Origin on WS upgrade and a loopback Host header on every route (middleware); ideally require a per-launch random token that the desktop shell injects into REST headers and the WS URL.

- **P0 Curve vault backup can permanently destroy user profile 4 and leave the device heating** (engine.rs:1135-1140 backup loop, restore_vault engine.rs:1868-1886, tick_curve engine.rs:1399-1422, drop_device engine.rs:1429-1432). Backup silently keeps only leaves that read OK, so a timed-out leaf is never restored while restore_vault returns Ok (errors==0). The backup exists only in RAM: three failed restores discard it (only an activity line), drop_device ignores the failure, and killing the app mid-curve leaves slot 4 holding "Dewpoint Curve" with /p/app/thc/temp at the last setpoint (device keeps heating until its own timer). Fix: start the curve only if all 7 leaves read cleanly; persist VaultBackup (serial, slot, leaves) in the store before writing the curve profile and clear it only after a verified restore; on next connect restore any pending backup before anything else; keep the error visible to the user until resolved.

## P1 core safety and correctness

- **P1 Emergency cutoff trusts one filtered sensor and never verifies the stop** (engine.rs:1733-1741, stop at :1735). It compares only live.temp_f (user_temp) against the cutoff, runs only inside a fully successful poll, ignores stop_session() errors (`let _ =`) and logs "session stopped" regardless, and the finalized session still scores/stores as a normal session. Fix: trigger on max(temp_f, heater_raw_f, heater_cmd_f); after stopping, require state to leave is_heating within a few seconds or retry/escalate (power_off) with backoff; log stop failures honestly; mark the recording as emergency-aborted; also evaluate on the poll-error/stale path.

- **P1 Thermal limits contradict each other** (fields.rs:301-313 with profile.rs:47-84). UI_TEMP_MAX_F is 644, SAFE_TEMP_MAX_F 590, EMERGENCY_TEMP_F 600. Profile::sanitized silently clamps an API-submitted 700 F profile to 644 and accepts it, so any profile set between 600 and 644 F always trips the emergency cutoff shortly after reaching temperature. Fix: make the profile UI max <= SAFE_TEMP_MAX_F (590 or 580), reject out-of-range values at the API boundary instead of silent clamp, and add a test asserting EMERGENCY_TEMP_F > UI_TEMP_MAX_F + overshoot margin.

- **P1 Stale telemetry while heating has no protective action** (poll_tick Err branch engine.rs:1752-1763, drop at :1756). A failed poll only sets live.stale after 4 s; no stop is attempted while heating, and after 3 failed polls drop_device takes curve_run and discards the vault backup even though the device is unreachable (restore fails). With 4.5 s request timeouts that is 13.5-27 s of blind heating. Fix: on the first failed poll while live.heating, try stop_session (retry next poll), persist a pending-restore flag before dropping the device, and keep it until a later connect restores the slot.

- **P1 Governor ends Stopping while still heating and then restores over a live session** (tick_curve Stopping engine.rs:1368-1384, grace at :1380, restore at :1399-1410, restore_vault idle check :1877). After 5 s grace the run finishes even if live.heating is still true; restore_vault then writes slot 4 while heating, skips re-selecting the original slot (idle=false), drops the run and never retries stop. Fix: stay in Stopping until state is not heating; retry stop_session every tick; on grace expiry escalate (power_off) and keep run plus vault pending; never restore while heating.

- **P1 Stop error leaves the curve governor running** (engine.rs:553-560). For Op::Stop, run.stop_requested is set only after dev.stop_session().await? succeeds, so a device error returns to the caller while the governor keeps driving the setpoint. Fix: set stop_requested (and the curve stop path via op_stop_curve) before awaiting, then return the error.

- **P1 Start interlocks are inconsistent** (op_start engine.rs:926-958, op_run_curve engine.rs:1101-1221). Start with slot 9 is silently clamped to slot 3 (:940); op_run_curve lacks the temp >= 580 check op_start has (:938); neither checks pending_start or rec, so two starts inside one poll window (280-600 ms) overwrite pending_start and mislabel the recorded session, and a curve can start on a hot chamber. Fix: validate slot instead of clamping; centralize pre-start checks (heating, state, battery, chamber temp, pending start, active curve) and call them from both.

- **P1 Single engine task blocks on sequential BLE reads with no time budget** (read_live engine.rs:1564-1645, slow_refresh :1647-1718, curve 150 ms poll override :515, with_store/RefreshAll/Connect inline in handle_op). read_live performs 19 sequential request/reply round trips every 280 ms while heating; slow_refresh adds about 20 more and load_profiles 28; every timed-out read costs up to REQUEST_TIMEOUT 4.5 s. A flaky device freezes the only engine task for 60-90 s, so Stop, StopCurve and Disconnect queue behind it; on real BLE 19 round trips cannot fit in 280 ms, so governor steps and telemetry degrade to 1-2 s. Fix: hot poll only user_temp, state, heater_cmd, elapsed (plus heater_raw for the cutoff); move battery/charge/lantern/counters to a background task or slow refresh with a per-cycle deadline; give poll_tick a total budget and stop reading once exceeded; never await profile loads or RefreshAll unbounded.

- **P1 Command errors are not published to snapshot subscribers** (run loop engine.rs:474-489 publishes only when res.is_ok()). op_connect error paths (:822-831) and op_scan BT-off (:794-798) mutate connection/scan then return Err, so WS and REST snapshot/telemetry clients keep seeing "connecting" or scanning=true. The loop has no tick while disconnected, so nothing fixes it until another command. Fix: always publish before replying (or set a dirty flag on error paths).

- **P1 Wall-clock time drives durations** (now_ms engine.rs:30; trace t :1820-1826; curve elapsed 1284-1327; lantern phase :1457 and :1519). NTP, DST or manual clock steps distort or freeze trace samples, can end or stretch a curve run, and jump lantern effects; backward steps make saturating_sub return 0 so traces stop until the clock catches up. Fix: use Instant-based baselines per recording, curve run and lantern start; keep wall clock only for started_at, ended_at and activity timestamps.

- **P1 One failed profile read replaces all four profiles with built-in defaults** (load_profiles engine.rs:901). A single slot timeout falls back to Profile::default_slot for every slot, so the UI shows wrong values and a later SaveProfile can write defaults over the real device profile. Fix: keep slots that read OK, retry failed slots, and mark unknown slots explicitly instead of inventing defaults.

- **P1 unique_curve_name can produce an over-long name and fail the save** (store.rs:150-157 with Curve::validate_and_fix :214). Appending " 2" to a 48-char name yields 50 chars, which validate rejects, so saving a curve whose name collides with an existing 48-char name fails with a validation error. Fix: build candidates as base[..CURVE_NAME_MAX - suffix.len()] + suffix.

- **P1 Curve validation accepts NaN times and duration** (curve.rs:162-212, sorted :114-118, validate_and_fix :214-227). Range checks and <= comparisons are false for NaN, partial_cmp sort treats NaN as Equal, and f64::clamp passes NaN through. JSON blocks NaN, but store edits, future import paths or library callers can inject it and sample()/metrics become undefined. Fix: reject non-finite t, temp_f and duration_s in validate(); check is_finite before every clamp.

## P1 protocol and BLE

- **P1 Lorax requests have no end-to-end timeout; cancellation leaks the link and races reconnects** (lorax.rs:98-105 awaits the oneshot forever, worker link.send at :53 has no timeout, shutdown :108-114). op_connect's 40 s timeout (engine.rs:813-832) drops PuffcoDevice without disconnecting the BLE link, and drop_device's 2 s shutdown timeout (:1437) leaves the worker alive; its delayed close request later calls link.disconnect() on the same peripheral and can tear down a connection the user just re-established. Fix: wrap link.send and rx.await in timeouts; disconnect explicitly on connect timeout; abort the worker task on shutdown and never let a stale worker call disconnect; add a connection generation check.

- **P1 Bonding gives up too fast and leaks the GATT connection** (ble.rs:215-228, call at :289). Four consecutive encryption-error polls end in NotPaired after about 1.5 s, too short for a Windows pairing prompt; non-encryption errors loop 24 polls (12 s) and then report a misleading "put in pairing mode"; the ensure_bonded error propagates without disconnecting, so retries hit an already-connected peripheral. Fix: use one overall pairing deadline (15-30 s), disconnect on every error exit (drop guard), and only return NotPaired when the probe actually reports an encryption/auth error.

- **P1 Event characteristic frames are mixed into the reply stream** (ble.rs:322-326 forwards CHAR_REPLY and CHAR_EVENT into one mpsc; lorax.rs:167-173 parses every frame as a reply and only checks seq). Non-matching frames are discarded, and an event frame whose first two bytes equal the request seq is accepted as the reply (wrong data or bogus Lorax status). OP_ACK_EVENTS (protocol.rs:22) is never sent, so device events are never acknowledged. Fix: carry the source characteristic UUID with each received frame, route events to a separate handler that acks them, and match replies only from CHAR_REPLY.

- **P1 Writes ignore MTU and are sent as one frame up to 241 bytes** (lorax.rs:140-146, ble.rs:247). Peak CBOR colours are 36 bytes, profile names up to 29, lantern frames up to 36; with a 23-byte ATT MTU those exceed 20 bytes and can fail or truncate depending on the stack, and nothing negotiates MTU or chunks. Fix: negotiate MTU or chunk writes to MTU-3, cap max_payload from the negotiated MTU, and verify long writes on hardware.

- **P1 Dead-link detection is slow and leaks a task** (ble.rs:330-343). The supervisor polls is_connected every 1.5 s and only drops its own sender clone; the notification forwarder holds the other clone until the stream ends, so recv() does not report closure promptly; engine declares a link dead only after 5 timeouts (22.5 s) and drops after 3 failed polls. Fix: on supervisor failure abort the forwarder and mark the client dead, lower the health-check timeout, and reconnect from the engine.

- **P1 max_read ignores small negotiated payloads** (lorax.rs:128-131). payload_cap.max(64) floors reads at 64 bytes even when the device reported max_payload 32-76, producing frames larger than allowed. Fix: floor at 16 only (payload_cap.max(16)).

- **P2 BLE registry grows without bound** (ble.rs:117, 130). clear_registry has zero callers; every scan inserts Peripheral handles and old entries are never removed. Fix: replace the registry contents on each scan or expire entries.

## P1 API

- **P1 REST quick-temp expects the wrong field name** (server.rs:479-484). quick_temp reuses DeltaReq and reads req.delta_f while OpenAPI says "temp_f" and WS device.quick_temp uses temp_f; a client following the docs gets 400 "temp_f is required". Fix: add QuickTempReq { temp_f: f64 } and test the documented body.

- **P1 WS numeric inputs truncate silently** (server.rs:242 slot as u8, :264 brightness as u8, :276 ready slot as u8, :358 api_port as u16). slot 256 becomes 0, brightness 300 becomes 44, port 70000 becomes 4464. Fix: use u8::try_from / u16::try_from and return Invalid on overflow.

- **P1 Settings patches are silently accepted or disable safety live** (engine.rs:718-743). api_port < 1024 is ignored but still returns Ok, so PATCH /api/settings {"api_port":80} answers 200 with no change; emergency_cutoff=false is accepted while heating or running a curve with no interlock or audit trail. Fix: return Invalid for rejected ports; reject disabling the cutoff while live.heating or curve_run is active (UI toggle only when idle) and log every cutoff change to activity.

- **P1 WS has no frame-size cap and stalls snapshot delivery during commands** (ws_loop server.rs:149-213, ws_command awaited inline at :187). Default axum limits are 64 MiB; a slow or malicious client can send large frames, and while a WS command awaits the engine (connect up to 40 s, RefreshAll, disconnect with restore) that client receives no snapshots. Fix: set max_message_size(64 KiB) and max_frame_size on WebSocketUpgrade, and run ws_command in a spawned task or separate select branch so snapshot updates keep flowing.

- **P1 Session totals disagree above 300 sessions** (stats_and_lists engine.rs:197, /api/sessions server.rs:601, /api/stats grade_distribution server.rs:661-665, store.rs:10). Snapshot.sessions is truncated to 300 while the store keeps 2000; /api/stats grade_distribution and recent averages only count those 300, while /api/export returns everything. Fix: paginate /api/sessions from the store (limit/offset) and compute grade counts from the full store.

- **P2 PUT /api/curves/{builtin-id} silently creates a copy** (update_curve server.rs:507-512 with op_save_curve). Overwriting "step-down" returns 200 and stores a new custom curve instead of 400/404. Fix: reject PUT when the path id is a builtin preset id.

- **P2 connect-demo unknown family falls back to Peak** (server.rs:407-409). Gate itself is correct (404 unless DEWPOINT_ENABLE_SIMULATOR=1); an unrecognized family should be 400 instead of silently Peak.

- **P2 duplicate_curve_endpoint maps validation errors to 404** (server.rs:783-786). Any CoreError::Invalid from SaveCurve is reported as "curve not found". Fix: map only the lookup error to 404.

## P2 concurrency, resource use and other defects

- **P2 Snapshot rebuild storm** (poll_tick publishes engine.rs:1765, run loop publishes again :517, curve override 150 ms :515, build_snapshot :407-458). Every publish runs daily::evaluate over all sessions (RFC3339 parse plus Local conversion per session), stats over all sessions, builds 300 SessionSummary items, regenerates 10 builtin curves and all achievement views while holding the store mutex, then each WS subscriber serializes the entire snapshot. At 150 ms curve ticks that is 2 full rebuilds per tick. Fix: one publish per tick, cache store-derived aggregates and invalidate on store mutation, cache the daily evaluation per date/store version, and send a small live/session delta on fast ticks.

- **P2 Synchronous store saves on the engine task** (refresh_unlocks engine.rs:354-374 marks dirty and saves even when nothing unlocked; with_store :340-345). Every mutation serializes the whole store (up to 2000 session traces) and fsyncs on the async engine task while holding a std Mutex that API handlers also lock. Fix: mark dirty only on real change, debounce saves in a dedicated writer task, and keep trace blobs out of the hot store file.

- **P2 History memory and file growth** (store.rs:10, 159-164; last_result trace cloned into every snapshot). 2000 full-trace sessions at roughly 400 points each means tens to over 100 MB of JSON rewritten on every save and built in memory for export. Fix: downsample stored traces (1-2 s spacing), cap points per session, keep aggregate metrics.

- **P2 Store write is not crash-safe on Windows** (store.rs:283-290; load :210-226). Fixed ".json.tmp" name collides between instances, fsync errors are ignored, and the copy fallback at :287 is non-atomic; a crash mid-copy corrupts the store and the next load silently resets to defaults with only a warn log. Fix: per-process temp name, keep one .bak of the last good store, retry rename before copy, and surface corruption recovery in the UI.

- **P2 codec::encode rejects all non-numeric kinds** (codec.rs:458-460). as_f64() runs before the match, so encoding Kind::Str, Mac, Bytes or Rgb always fails with "expected a number"; PuffcoDevice::write_value("device_name", ...) and write_bytes are broken library API (engine bypasses them with raw writes). Fix: do numeric conversion inside numeric arms; add a test per Kind.

- **P2 Rgb::from_hex panics on non-ASCII input** (codec.rs:189-198). Byte slicing &s[0..2] panics when the index is not a char boundary; from_str_radix also accepts "+f". Public API, currently unused internally. Fix: require ASCII length 6 (or 8) and all hex digits before slicing.

- **P2 CBOR reader can overflow on malformed length** (codec.rs:321-324). *pos + l overflows with a huge declared length (panic in debug, slice panic in release) and nesting depth is unlimited. Fix: checked_add or compare l > b.len() - *pos, add a depth limit.

- **P2 Daily challenge reward_xp is never granted** (daily.rs:18, engine evaluate_daily :378-396). Completing a challenge records the date and unlocks achievements, but no XP is added anywhere, so reward_xp shown by the API is never reflected in level or stats. Fix: grant a one-time XP bonus counter included in level_for/total_xp, or remove the field.

- **P2 Engine task has no supervisor and Engine::call has no timeout**. A panic or exit in Host::run leaves the engine dead until process restart (callers get 500 "engine dropped the request"); handlers await ops for their full duration (connect 40 s, disconnect with restore retries, RefreshAll). Fix: supervise and restart Host from the store, and add caller-side timeouts mapping to 504.

- **P2 Lantern failure path skips cleanup** (lantern_tick engine.rs:1519-1560). When the fail streak stops the lantern, lantern_restore_brightness is not restored (NightLight leaves brightness at 40) and frame state is left stale. Fix: run the same cleanup as op_lantern_stop on failure.

## Test gaps: top 8 high-value tests

1. Fault-injecting Link for the emergency cutoff: heater_raw above cutoff while user_temp is low, stop_session failure, still-hot after stop, cutoff toggled mid-session, stale telemetry while heating, session flagged as aborted.
2. Curve vault matrix: one leaf read fails, restore writes fail 3x, disconnect mid-curve, app restart with a pending backup, stop grace expiry while heating, preheat timeout, user abort in Running.
3. Lorax client with mock Link: seq mismatch and late reply, event frame seq collision, write over max_payload, 5 timeouts mark dead, shutdown during in-flight request, reconnect while an old worker is pending.
4. WebSocket end-to-end over a real socket: initial snapshot, ping/pong, JSON command, invalid JSON, oversized frame rejection, foreign Origin rejection, second slow subscriber, snapshots still arrive during a long command.
5. API contract: POST /api/device/quick-temp with {"temp_f":...} (fails today), WS slot/brightness/port overflow values, PATCH api_port=80, POST /api/session/start slot 9, connect-demo 404 with env unset and 400 on bad family.
6. Error visibility: failed connect followed by GET /api/snapshot shows status error (broken today), scan with Bluetooth unavailable shows scanning=false, no extra publish on success regression.
7. Codec coverage: encode/decode for every Kind (Str/Mac/Bytes/Rgb fail today), Rgb::from_hex on non-ASCII, malformed CBOR lengths; Peak CBOR colour end to end (virtual_dev stores 8-byte colours for Peak, so the Peak CBOR path is never exercised by engine tests).
8. Store durability: interrupted write between tmp and rename, corrupt store with an existing .corrupt file, failed save keeps dirty=true, 2000-session save/load size and latency.

## Top 10 fixes (priority order)

1. Lock down the local API: CORS allowlist, Origin and Host validation on REST and WS, per-launch token.
2. Make the curve vault durable and verified: all-or-nothing backup, persisted pending restore, retry on reconnect, never restore while heating.
3. Rework the emergency cutoff: max of user_temp/heater_raw, verified stop with escalation, aborted-session tagging, block disabling while heating; align profile max with SAFE_TEMP_MAX_F.
4. Keep the governor in Stopping until the device is not heating; retry/escalate stop; keep the vault pending if restore cannot run.
5. Slim the hot poll, move slow reads and RefreshAll/profile loads off the critical path, and put deadline budgets on every engine I/O cycle.
6. Fix Lorax/BLE lifecycle: request and send timeouts, disconnect on every error exit and connect timeout, separate event channel with ACK, realistic bonding deadline, stale-worker disconnect race.
7. Publish on command errors; one publish per tick with cached store aggregates and a single daily pass per publish.
8. Move store saves off the engine task, debounce, mark dirty only on change, downsample stored traces.
9. Fix API contract and validation bugs: quick-temp temp_f, try_from casts, api_port rejection, start slot validation, builtin PUT, paginate sessions and compute stats from the full store.
10. Codec hardening plus the test suite above: non-numeric encode, from_hex, CBOR bounds, finite checks in Curve::validate, fault-injecting Link tests, WS tests.
