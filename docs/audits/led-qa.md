# Mood Lights verification

Dewpoint 0.3.0, Windows. The tests below use an in-process Lorax device. They check bytes, state transitions and API responses. Physical colour, brightness and animation timing need a device check.

| Area | What the automated checks cover |
|---|---|
| Effects and colour | Palette lookup, normalized parameters, frame generation, preview and colour-picker helpers |
| Scenes and shows | Scene IDs and categories, valid presets, timing boundaries, loop behaviour, total duration, validation and built-in protection |
| Playback | Live parameter updates, start and stop, brightness restoration, natural show completion, session glow and stealth |
| Schedule | Clock validation, same-day and overnight windows, preferences and startup in an active window |
| API | REST and WebSocket commands, partial parameter updates, custom shows, scene lookup and invalid requests |
| Desktop | Windows screenshot run with simulated Peak Pro: dashboard, profile editor, Mood Lights preview and settings |

Run `cargo test --workspace` for the full suite. To isolate the LED API run `cargo test -p dewpoint-api --test api led_` and `cargo test -p dewpoint-api --test api lantern_start`.

## Hardware checks still open

Use an idle, paired device. Record model, firmware and initial brightness. Start with a dim static colour. Do not use flashing effects around anyone sensitive to flashing lights.

1. Check RGB channel order and compare the device with the preview. Confirm stealth blocks playback.
2. Check that the lantern countdown starts near 7,200 seconds and decreases. Proxy uses 200 ticks per second; Peak uses floating-point seconds.
3. Confirm that Night Light dims the device. Set a new brightness manually, then stop. Verify the new value survives.
4. Run a short, non-flashing custom sequence once and in a loop. Record timing differences, including delays when telemetry is being read.
5. Verify manual stop, schedule rollover, sleep and reconnect. Confirm that no pending automation unexpectedly resumes in the same window.
6. Restore original brightness and stop the lantern. Check that the app and device agree.

A single earlier hardware LED write does not verify show playback. Profile colours, Proxy brightness, raw Disco behaviour and firmware control of lights during heating remain hardware-dependent. See the [protocol audit](../led-protocol.md).