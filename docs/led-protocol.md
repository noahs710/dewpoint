# Dewpoint LED / lantern protocol: hardware truth and effect mapping

Scope: LEDs on the Puffco Peak Pro (Peak, apiSeries 0) and Puffco Proxy (toad, apiSeries 1) over BLE LORAX, and how Dewpoint's 15 LanternKind effects map onto them. Code state pinned 2026-12-26 19:38 local (lantern.rs 19:34:48, engine.rs 19:36:30, device.rs 19:32:55, server.rs 19:33:52, pages/lantern.rs 19:35:51).

Evidence labels:
- [REF] confirmed from reference code/docs under dabai-ref (path:line).
- [APP] from the decompiled official app (Puffco Connect 2.4.3 bundle) or the 3.13.47 field registry extracted to puffco-peak-control/js/fields.js.
- [HW] verified on real hardware by a reference author (Peak Pro only; no reference reports Proxy hardware LED results).
- [DP-HW] Dewpoint's own hardware contact: read-only probing plus one harmless LED write on a Peak Pro. Nothing else here was exercised on hardware.
- [INF] inferred from the above. [UNT] untested on hardware.

## 1. Paths and payload types

| Path | RW | Peak (series 0) | Proxy (series 1) | Source |
|---|---|---|---|---|
| /p/app/ltrn/cmd | w | uint8 0/1 | uint8 0/1 | [APP] fields.js:270-274, 691-695 |
| /p/app/ltrn/time | rw | float32 seconds | int32 / 200 seconds | [APP] fields.js:275-279, 696-701 |
| /p/app/ltrn/remt | r | float32 seconds | int32 / 200 seconds | [APP] fields.js:280-284, 702-706 |
| /p/app/ltrn/colr | rw | colour object (rgbtApi2 8 B, newer firmware CBOR) | rgbtApi2 8 B | [REF] PROTOCOL.md:156-158, PuffcoBLE puffcoble.py:458-463 |
| /p/app/ltrn/scpd | rw | 128-byte table-mode scratchpad | unknown | [REF] LED_NOTES.md:13-14, 40-47 |
| /u/app/ui/lbrt | rw | uint8 x4 (4 LED channels) | single value (encoding UNT) | [APP] fields.js:253-257; [REF] PROTOCOL.md:140 |
| /u/app/ui/stlm | rw | uint8 0/1 | uint8 0/1 | [APP] fields.js:244-252, 682-690 |
| /u/app/rdym/hc | rw | float32 slot, -1 disables | not in toad table | [APP] fields.js:258-269, 446-704 |
| /u/app/hc/{0..3}/colr | rw | profile colour (8 B or CBOR) | profile colour 8 B | [REF] PROTOCOL.md:52; device.rs:190-226 |

The toad (Proxy) registry in the 3.13.47 app contains no colour, brightness or ready-mode entries at all, only stealth plus lantern cmd/time/remt [APP] fields.js:678-706. Proxy lantern colour and brightness in the references come from community code (puff-studio), not from the official registry.

## 2. Colour objects

**rgbtApi2, 8 bytes** [REF] PROTOCOL.md:156-157, device.js:60-70, constants.py:61-65:
- RGB source, byte 3 = 0x00: `r, g, b, 0x00, lumaAnim, 0, 0, 0`. Confirmed on Peak hardware for /p/app/ltrn/colr (red steady = ff 00 00 00 01 00 00 00) [HW] PROTOCOL.md:63-66.
- Animation table, byte 3 = 0x01: `luma, speed, lumaAnim, 0x01, pllNum, pllDenom, (offsetIdx<<4)|colorIdx, colorLen`, rendered from NVM colour arrays (`/u/app/led/ca/0..7`, lantern index 5 = 0xDD) plus `/p/app/ltrn/scpd` [REF] PROTOCOL.md:157, LED_NOTES.md:20-47. On AW (peach) firmware table mode produced no base-ring activity; the base ring only renders a V3 CompiledMoodLight blob (raw, same colr path) and Peach AE+ replaces Api2 colours with LED3 raw [REF] LED_NOTES.md:49-63, PROTOCOL.md:158. Dewpoint does not emit table mode.
- Byte 3 = 0xFF means "none" [REF] PROTOCOL.md:156.

**lumaAnim values** [REF] device.js:13, PROTOCOL.md:158, constants.py:52-59: 0 PRESERVE (keep current animation), 1 STEADY, 5 BREATHING, 6 RISING, 7 CIRCLING, 21 (0x15) CIRCLING_SLOW. The decompiled app 2.4.3 enum adds USER_0..USER_ALL = 240..246 [APP] puffco.app_2.4.3_deobfuscated.js:55743-55762; none of the newer references expose them and Dewpoint never writes them. PuffcoBLE AnimationCode values 3, 4, 8..20, 240..249 are a mode enum, not lumaAnim values; do not mix them in [REF] PuffcoBLE constants.py:89-119. Dewpoint's wire names for Peak CBOR are solid/breathing/rising/circling/circlingSlow, anything else falls back to "solid" [codec.rs:247-266].

**The Disco payload ff ff 00 00 01 00 00 00** [REF] constants.py:61-65, puffco-ble.js:2290-2293, lantern.rs:359-366, engine.rs:1853-1860:
- Decoded with the documented layout: r=255, g=255, b=0, byte 3=0x00 (RGB source, not an animation table), byte 4=1 (STEADY). Under the documented protocol it is a steady yellow colour, identical to any other RGB frame with lumaAnim 1. puff-studio's comment calls it "Lorax disco hardware mode", and home-assistant names it DISCO_MODE (its ROTATING and PULSING presets are the same yellow with lumaAnim 21 and 5). No reference shows a disco animation, opcode or table behind these bytes. Whether any firmware special-cases ff ff 00 is [UNT]; expect steady yellow until proven otherwise.
- Peak: Dewpoint never writes the raw 8 bytes; resolve_frame replaces Disco with software HSV circling frames (15 degree steps, 140 ms hold, lumaAnim 7, CBOR) [engine.rs:1853-1860]. Proxy: the raw 8 bytes go straight to /p/app/ltrn/colr [engine.rs:1909-1912, device.rs:343-359]. Disco ignores all LedParams [lantern.rs:394-397].

**Peak CBOR colour object** [INF, anchored by REF]:
- Reference-confirmed for profile colours on newer firmware: CBOR map `{"lamp":{"name":"solid","param":{"color": h'RRGGBB'}}}` written in chunks to /u/app/hc/{i}/colr [REF] PuffcoBLE puffcoble.py:322-328, 458-463, codec.py hexify; decoded back by decode_puffco_json [REF] rgbtApi2.py. Dewpoint's decode_color_cbor is tested against a real 35-byte sample [codec.rs:349-399, wire_tests].
- Dewpoint extends the same object to /p/app/ltrn/colr for Peak (35 bytes for "solid" up to 42 for "circlingSlow") [codec.rs:240-266, 268-283]. That extension is not directly confirmed in any reference: the HA notes show 8-byte RGB still working on the logo light of an AW Peak while the base ring needed the raw V3 blob [REF] LED_NOTES.md:9-16, 49-63. A Peak firmware may therefore reject or misread CBOR on ltrn/colr, or accept 8-byte RGB where Dewpoint sends CBOR. Needs a Peak hardware A/B test with a fallback to 8 bytes.

## 3. Brightness, stealth, ready mode

**Brightness /u/app/ui/lbrt**:
- Peak: uint8 x4, all channels, UI range 38.25..255 [APP] fields.js:253-257, device.js:21, 154-157; [HW] writes confirmed via web app [REF] PROTOCOL.md:67-68, 140. Channel order is reported differently by different sources (ring/under-glass/main/battery vs base/mid/glass/logo vs ring/glass/main/battery) [REF] README.md:113-117, puffcoble.py:399-410, ble_client.py:970-995; writing the same value to all four avoids depending on the order. Read-back `ff ff ff ff` = full [HW] PROTOCOL.md:53.
- Proxy: absent from the toad registry [APP] fields.js:446-704. puff-studio tries [v,0,0,0] for Proxy then falls back to [v,v,v,v] then [v,0,0,0] [REF] puffco-ble.js:2179-2193; PROTOCOL.md:148 says Toad brightness is 0.15..1.0; puffco-py targets "/u/app/ui/brt" instead of lbrt (different repo, do not copy). Dewpoint writes [level;4] on Peak and [level,0,0,0] on Proxy [device.rs:360-367], reads Proxy as a little-endian u32 [engine.rs:2061-2071]. [INF/UNT]
- Dewpoint clamps to 38 (not 38.25) in device.rs:361 and engine.rs:869-874, and sliders run 38..255 [pages/lantern.rs:996]. A 0 or "off" request therefore becomes 38, never off.

**Stealth /u/app/ui/stlm** (uint8 0/1): turns all LEDs off on the device [APP] fields.js:682-690. puff-studio stops the lantern before enabling stealth and disables stealth before starting the lantern [REF] puffco-ble.js:2129-2145. Dewpoint: SetStealth stops a running lantern/show first, then writes stlm [engine.rs:869-880]; lantern and show starts return "Stealth mode is on" [engine.rs:1965-1967, 1982-1984, 2059-2061]; schedule and session glow skip while stealth is on [engine.rs:2196-2198, 2239-2241]. The UI disables Start and shows a STEALTH pill [pages/lantern.rs:555-560]. What the device does if stlm=1 arrives while colour frames keep streaming is [UNT]; stopping the stream first is the safe order.

**Ready mode /u/app/rdym/hc** (float32 slot 0..3, -1 disables): Peak registry only [APP] fields.js:258-269. Written from Settings [pages/settings.rs:82-92], read back in slow_refresh. No documented LED interaction; [UNT] whether ready-mode lighting overrides the lantern.

## 4. Lantern lifecycle: time, sequences, session interplay

- Official app sequence: startLantern writes cmd=1 then time=7200 (serialized transaction); stopLantern writes cmd=0; power off writes cmd=0 then mc=0 [APP] puffco.app_2.4.3_deobfuscated.js:28881-28925, PROTOCOL.md:137-139. 7200 s = 2 h is the app constant [REF] device.js:24.
- Other clients: puffco-peak-control writes colr, cmd=1, time=7200 [HW] PROTOCOL.md:63-66; HA writes brightness (if changed), colour/preset, time (only when off), cmd=1 [REF] client.py:919-941; Dewpoint writes brightness when the frame asks for it, colr, cmd=1, time=7200 [engine.rs:1902-1922]. No reference sleeps between writes; the colr-vs-cmd order differs and all work on Peak hardware. Peak encodes 7200 as float32 LE 00 00 E1 40.
- Proxy time and remaining time use int32 at 200 ticks per second. Dewpoint writes 1,440,000 for 7200 seconds, matching fields.js:696-706. Physical read-back is pending.
- After the first frame Dewpoint only rewrites colr on hold timers; cmd/time are not resent [engine.rs:2272-2355]. The device counts down remt (read each poll at engine.rs:2043-2044) and switches the lantern off at 0 after ~2 h; Dewpoint keeps streaming colr and still reports active. Whether colr alone re-lights the lantern after that is [UNT] (likely needs cmd=1).
- Power off / sleep: official app sends ltrn/cmd=0 then mc=0 [REF] PROTOCOL.md:137; device.power_off does the same [device.rs:297-300]. Dewpoint's Op::PowerOff and Op::Sleep do not clear lantern/show state and never restore a NightLight brightness override [engine.rs:771-791]; the tick loop keeps streaming frames while the device is off or asleep.
- Session start/stop/boost: no reference shows the official app (2.4.3 bundle or 3.13.47 summaries) touching /p/app/ltrn/* on heat start, stop or boost. HA's lantern_on_heat_active is a user automation blueprint, not device behaviour. Dewpoint: op_start, Op::Stop and op_boost never stop or start the lantern [engine.rs:602-620, 1218-1263]; a manual lantern or show keeps streaming through a session. Session glow (when auto_session_led is on) starts Breathing at speed 1.6 on prefs.color once live.heating is true and nothing else is lit, and stops it when heating ends or the toggle is cleared [engine.rs:2221-2253]. The schedule skips starting while heating [engine.rs:2199-2201]. How the device's own heat-cycle LED animation interacts with incoming lantern colr writes during preheat/active/fade is [UNT]; test on hardware before promising that lantern survives a session.

## 5. Profile colours

- /u/app/hc/{slot}/colr: 8-byte rgbtApi2 on Proxy and older Peak firmware; CBOR colour object on newer Peak firmware (PuffcoBLE writes solid and pikaled2/animation-table CBOR plus a scratchpad for animated profiles) [REF] puffcoble.py:443-463, PuffcoBLE examples set_simple_led.py, set_advanced_led.py. The official app keeps the existing animation byte when only the colour changes [REF] app.js:451-453, 506.
- Dewpoint reads up to 96 bytes and falls back to the slot's default colour when the payload is longer than 8 bytes and not CBOR; writes use encode_rgb_for (CBOR on Peak, 8 bytes on Proxy) with anim=1 from the Profiles page [device.rs:190-226, 240-253; codec.rs:240-245; pages/profiles.rs:250]. Animated profile colours are decoded on Peak only when the CBOR name matches the five known luma names.

## 6. Fifteen LanternKind effects: hardware writes, hold times, Peak vs Proxy

All non-Disco frames are software-generated RGB + lumaAnim written to /p/app/ltrn/colr. Hold time = clamp(base / speed, 60..1500 ms) [lantern.rs:329-331]; speed also scales effect phase (effective time = t_ms * speed) [lantern.rs:405]. Peak sends CBOR (35-42 B); Proxy sends 8 bytes [codec.rs:240-266]. Peak raw animation payloads are unavailable, so Disco falls back to HSV circling frames at 140 ms [engine.rs:1853-1860]. Native hardware animation only modulates the one colour; every moving or multi-colour effect is streamed by Dewpoint over BLE at up to ~14 frames/s, sharing one engine task with polling [engine.rs:618-697].

| Effect (id) | Frame logic (lantern.rs) | lumaAnim | Base hold | Peak | Proxy |
|---|---|---|---|---|---|
| Static | steady colour or first palette colour, 1000 ms | STEADY 1 | 1000 ms | CBOR steady | 8 B steady |
| Breathing | device-native breathing curve on the colour, 1000 ms | BREATHING 5 | 1000 ms | CBOR breathing | 8 B anim 5 |
| NightLight | blend base to (255,150,70) by intensity; dims device brightness to 40*brightness | BREATHING 5 | 1200 ms | CBOR + lbrt 38..40 | 8 B + lbrt (UNT) |
| Flicker | warm white/amber hash jitter, 120-400 ms steps | STEADY 1 | 120-400 ms | CBOR steady | 8 B steady |
| Campfire | 1.9 s swell, default ember or palette, random 250-600 ms hold | RISING 6 | 250-600 ms | CBOR rising | 8 B anim 6 |
| Rainbow | default hue wheel +18 deg / 350 ms; palette cycles over 7 s | CIRCLING 7 | 350 ms | CBOR circling | 8 B anim 7 |
| Waterfall | 2.4 s cyan swell, default or palette-scaled | RISING 6 | 380 ms | CBOR rising | 8 B anim 6 |
| Disco | raw ff ff 00 00 01 00 00 00, 1000 ms; ignores params | raw (1) | 1000 ms | HSV circling frames, 140 ms | raw 8 B (steady yellow unless firmware special-cases) |
| Aurora | 8 s palette drift (default 4-colour aurora) + 3x pulse | CIRCLING_SLOW 21 | 600 ms | CBOR circlingSlow | 8 B anim 21 |
| Pulse | 2 s sine base <-> secondary (or dim 0.3..1.0) | BREATHING 5 | 80 ms | CBOR breathing | 8 B anim 5 |
| Strobe | 250 ms slots alternating base / secondary (or 12% base) | STEADY 1 | 250 ms | CBOR steady | 8 B steady |
| Fireworks | 1.2 s burst: 120 ms rise, 900 ms squared decay, 180 ms dark; sparks 70 ms | RISING 6 | 70 ms | CBOR rising | 8 B anim 6 |
| Meteor | 1.6 s cycle, base/secondary tail to palette or hue head | CIRCLING 7 | 90 ms | CBOR circling | 8 B anim 7 |
| Tide | 3.2 s sine between trough (4,70,92 or secondary) and crest | RISING 6 | 100 ms | CBOR rising | 8 B anim 6 |
| Glitter | 70 ms slots, 42% spark to palette/hue colour, else dim base | STEADY 1 | 70 ms | CBOR steady | 8 B steady |

Source for every row: lantern.rs:410-573 (frame_with) with timing and 60..1500 ms clamp at lantern.rs:329-357; Peak/Proxy emission at codec.rs:240-283 and device.rs:343-359; capabilities advertised as animations [1,5,6,7,21], Peak supports_raw_animation=false, Proxy true, brightness channels 4 vs 1 [device.rs:323-341, snapshot.rs:243-263]. At 70-100 ms holds (Fireworks, Glitter, Pulse, Meteor, Tide) a BLE round trip plus 280 ms poll cycles with 19 sequential reads [core-audit P1] will stretch holds on real hardware, so perceived speed will be slower than the table and vary with link quality [INF].

## 7. LedParams and palettes

- LedParams: speed 0.25..3.0 (×1.0), intensity 0..1 (×1.0), brightness 0.2..1.0 (×1.0), palette Option<id>, secondary Option<Rgb>; non-finite values fall back to 1.0, unknown palette ids become None, secondary is kept as given [lantern.rs:129-140]. Persisted in prefs; changing params pushes a fresh frame to a running single-effect lantern [engine.rs:2015-2038].
- brightness scales RGB; NightLight also asks for device brightness 40*brightness (8..40 in the frame) and engine floors it at 38 [lantern.rs:416-419, engine.rs:1874-1889]. intensity blends the effect colour toward the steady resting colour; 0.0 returns steady resting colour with lumaAnim STEADY for every non-Disco effect [lantern.rs:342-352].
- 12 palettes: aurora, sunset, ocean, forest, neon, ember, ice, candy, lavender, mono, tropical, galaxy [lantern.rs:151-206]. Palette-aware: Static, Breathing, Rainbow, Aurora, Waterfall, Campfire, Fireworks, Meteor, Tide, Glitter (Aurora defaults to the aurora palette). Palette ignored: Flicker, NightLight, Pulse, Strobe. secondary is used by Pulse, Strobe, Tide and Meteor (tail) [lantern.rs:375-392].
- Shows: each LedStep carries effect, colour, optional palette, speed, intensity, hold_s; brightness comes from global prefs and secondary is always None [led_show.rs:16-45, engine.rs:1868-1879]. Built-in shows are 8 (chill-vibe, party-mode, sunrise, deep-focus, ember-glow, ocean-drift, neon-pulse, midnight) [led_show.rs:330-441]; 24 scenes across 6 categories [led_scene.rs:20, 60-405].

## 8. Original audit findings

This table records the pre-fix review. The integration addressed R1 (family-specific timers), R5 (restore the latest manual brightness), R6 (stop lighting before sleep or power off) and part of R7 (end software playback at the two-hour timer). An earlier device-side stop may still go undetected. See [verification coverage](audits/led-qa.md).

| # | Finding | Evidence | Next step |
|---|---|---|---|
| R1 | Proxy lantern time/remt use float32 codec instead of int32/200; every Proxy lantern start sends a wrong /p/app/ltrn/time and remt reads garbage | fields.rs:159-160, device.rs:310-312, engine.rs:1907 vs fields.js:696-706 | Fix PROXY_FIELDS to I32{div:200} and resend on Proxy hardware |
| R2 | Disco raw payload is yellow steady under the documented layout; real "disco" behaviour unproven | constants.py:61-65, puffco-ble.js:2290-2293, PROTOCOL.md:156-157 | Hardware-test payload on Proxy; if steady yellow, rename/remove Disco or drive it in software on both families |
| R3 | Peak CBOR on /p/app/ltrn/colr is extrapolated from profile colours; AW notes show 8-byte RGB still working for the lantern and LED3 raw for base ring | codec.rs:268-283, LED_NOTES.md:9-16, 49-63, PROTOCOL.md:158 | A/B CBOR vs 8-byte RGB on real Peak firmware; keep decode tolerant and fall back on rejection |
| R4 | Proxy brightness encoding is a guess ([v,0,0,0] + LE u32 read); absent from official toad registry | fields.js:446-704, puffco-ble.js:2179-2193, device.rs:360-367 | Probe lbrt read/write on Proxy hardware before claiming Proxy brightness support |
| R5 | NightLight dim + restore edges: manual brightness change during NightLight is overwritten on stop; restore value captured before tuning | engine.rs:1874-1900, 869-878 | Re-capture on manual SetBrightness or disable manual slider while NightLight holds brightness; test |
| R6 | Power off / sleep leave lantern/show active and brightness dimmed in engine state | engine.rs:771-791, device.rs:297-300 | Stop lantern, clear show, restore brightness in PowerOff/Sleep; test |
| R7 | Lantern timer 7200 s is never renewed or checked; after device timeout Dewpoint keeps streaming colr and reports active | engine.rs:1907, 2272-2355, device.rs:210-212 | Watch live.lantern_remaining_s / lantern_on; refresh cmd=1 or stop engine state when the device turns off |
| R8 | Software streaming at 70-100 ms holds cannot hold timing over BLE while 19 sequential poll reads run in the same task | lantern.rs:329-331, 505-573, engine.rs:618-697 | Raise holds for the fastest effects, or move polling off the LED path; measure on hardware |
| R9 | Brightness clamp is 38 not 38.25, and 0 becomes 38 instead of off | fields.rs:308, device.rs:361, engine.rs:1876 | Document; reject 0 or add an explicit off path |
| R10 | Session/heat-cycle LED arbitration on the device is undocumented | Section 4 | Hardware-test manual lantern + show + session glow through a full heat cycle on Peak and Proxy |
