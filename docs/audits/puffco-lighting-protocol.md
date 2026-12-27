# Puffco lantern and mood-light protocol

This updates the effect mapping in the earlier `docs/led-protocol.md` snapshot. Evidence: source inspection and simulated transport. No physical device was connected for this change.

## Wire format

Line numbers refer to the supplied `Puffco-Reverse-Engineering-Writeup/puffco.app_2.4.3_deobfuscated.js`.

- 40983, 41013, 41298–41435 and 41942–42098: LED3 `/p/app/ltrn/colr` accepts CBOR. A `solid` lamp has three RGB bytes. A `pikaled2` lamp has parameters `bright`, `speed`, `anim`, `plNum`, `plDenom`, 20 unsigned `offset` values, `color` as a byte string of 32 RGB triples, and `colorLen`. Legacy RGB tables lose the fourth padding byte from each entry. The projector bypasses the generic RGB encoder, which would collapse it to a single color.
- 41470–41504 and 41549–41615: the app checks `meta.userColors` for single-color patterns and `meta.name` / `meta.tag` for Party Mode. Dewpoint supplies these recognition fields. It omits library IDs, modification dates and scratchpad records.
- 15549–15558, 25515–25540, 30239–30276 and 30791–30865: open `0x20` with truncate flag `0x04` followed by the path without a terminator. Write `0x22` with a 16-bit handle, 16-bit byte offset and data. Close `0x26` with the handle. Handle and offset are little-endian. Dewpoint reserves three bytes for the command header and four for the write header. Each chunk waits for its reply. A failed chunk still triggers close.
- 15864 and 28892–28913: after staging color, write `1` to `/p/app/ltrn/cmd`, then 7200 seconds to `/p/app/ltrn/time`. Peak uses float32 seconds, Proxy uses 200 ticks per second. Stop writes `0` to `cmd`. Tuning and show steps change the program or frame without restarting the timer.
- `home-assistant-puffco/docs/LED_NOTES.md` reports a working compact logo color and unsuccessful base-ring experiments with V2 tables. In `[R,G,B,0,anim,0,0,0]`, the former Disco override `ff ff 00 00 01 00 00 00` means steady yellow. Dewpoint avoids persistent arrays, scratchpad, preview and active-output registers.

## Presets

Sources: 59290–59386 (legacy conversion), 75810–75865 (LED3 definitions), 41942–41958 (variant 1), 42010–42074 (pattern selection and tempo).

| Dewpoint selection | LED3 program |
| --- | --- |
| Static | No animation, variant 1 single-color offsets, speed 64, phase 0/1, length 32 |
| Disco without a palette | Party Mode, 32 original colors and 20 offsets at default tuning, speed 32, length **0** |
| Disco with a palette | Disco, spiral offsets multiplied by stop count |
| Rainbow Flow, Aurora | Fade with the spectrum or Aurora palette |
| Waterfall | Vertical Slideshow offsets |
| Meteor without an accent | Spin, animation 7, phase 1 / stop count |
| Breathing, Night Light | Animation 5, one repeated color; Night Light also adjusts temporary brightness |

Animated tables use five samples per stop, padded to 96 bytes, except Party Mode. Base speeds are 40 for Fade, Disco, Vertical Slideshow and Breathing, 64 for Spin. The speed multiplier scales these values. Brightness and intensity adjust RGB before upload. Zero intensity forces steady output.

Dewpoint follows the `lchycle` sampler in Puffco Connect 2.4.3 (lines 36306 and 59386 onward): cubic easing in CIE Luv, with HSLuv gamut limiting before conversion to sRGB. Fade and Spin reserve 30% of the interval for the end colors. Disco and Vertical Slideshow blend across the full interval. The tests check stop colors and timing differences; exact byte equivalence has not been established. Effect assignments and previews are approximations. Dynamic inhale, saved-mood sync, zone editing and `migrtn1` programs such as Lava Lamp and Confetti are not implemented.

## Compatibility and limits

- Peak reads the register prefix once per connection. A CBOR map beginning with `lamp` enables projector uploads. A compact RGB or table header selects compact RGB output. An unknown Peak header or failed read ends the start attempt. Proxy uses compact RGB.
- An accepted upload runs autonomously. A new show step or tuning change can replace it. The UI reports the playback path. An incomplete CBOR read is ignored instead of displaying its header as RGB.
- An explicit Lorax rejection disables projector attempts for that connection. Fallback uses short `solid` CBOR writes on LED3 or compact RGB on older devices. Compact breathing uses animation 5. Software effects send steady colors and skip duplicates. Transport failures propagate. An interrupted upload can leave a partial file; close and stop are best effort.
- Candle Flicker, Campfire, Pulse and Tide sample one complete loop into 30 colors for the Fade projector. These are Dewpoint effects. The speed mapping is approximate. Streamed playback targets 50 ms between samples, allowing for Bluetooth latency and telemetry. The preview samples independently of device replies.
- Strobe, Fireworks, Glitter and Meteor with an accent depend on the desktop connection. Shows require the desktop to advance steps. Firmware may override lighting during heating.
- A successful acknowledgment cannot detect firmware that silently substitutes a default pattern. The orb is a local preview. Physical LED placement, brightness, speed and base-ring rendering remain unverified.

## Frame timing check

Run the headless API with a separate data directory and port, enable the simulator and connect the virtual Proxy. Start Candle Flicker at default speed with #ffaa5a. For five seconds, sample /api/snapshot every 15 ms and count changes of lantern.frame_rgb after the first sample. This measures how frequently the engine publishes a different output color. It excludes the desktop renderer and the physical Bluetooth radio. A native projector does not publish one RGB value per rendered frame.

## Offline checks

`cargo test -p dewpoint-core` covers the yellow-frame regression, offsets and lengths, CBOR types, truncated readback, compact timing, show completion and brightness restoration. `lantern_uploads_once_and_recovers_from_rejected_projector` wraps a virtual Peak with a scripted file-handle responder. It checks packet boundaries, close after error, start order, no repeat upload on tick, speed changes and rejection caching. `cargo check -p dewpoint-desktop` checks page integration.
