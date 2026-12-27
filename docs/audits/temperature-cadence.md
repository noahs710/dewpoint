# Temperature update cadence

## What Dewpoint does now

- The normal polling loop waits 280 ms during heating/recording and 600 ms while idle **after** the preceding poll completes. A running curve retains its existing 150 ms deadline cap.
- A live poll sends nine Bluetooth reads sequentially: user temperature, operating state, commanded and raw heater readings, power, session target, elapsed and total time, and lantern state. Periodic idle diagnostics may add another ten reads; slow refresh and other host work can add time as well.
- The first read supplies the displayed temperature, but the accepted snapshot is published after successful mandatory reads, thermal checks and applicable engine work. A 0.5 s observed UI update is consistent with the configured interval plus Bluetooth/host work; it is not evidence of a 2 Hz firmware limit.
- The desktop subscribes to snapshot changes and requests a repaint on each change. Its idle timer is a fallback, not the frequency of fresh device measurements.

## Observability added in this update

`GET /api/telemetry` and snapshots include the optional `live.temp_cadence` object. It is absent/null until an accepted read and resets when the connection is dropped or replaced.

| Field | Meaning |
| --- | --- |
| `received_unix_ms` | Wall clock when the temperature response reached the host; for display only. |
| `sample_interval_ms` | Monotonic time since the preceding accepted temperature response on this connection; null for the first. |
| `temp_request_ms` | Duration of the temperature read request/reply, including transport and queue time. |
| `read_batch_ms` | Duration of all live reads and fallbacks. |
| `poll_cycle_ms` | Successful poll work through just before publication, excluding publication and subsequent outer-loop work. |

The dashboard reports host sample cadence, not firmware sensor Hz. A stale sample is explicitly labeled stale, without showing an old cadence as current. No interpolated or invented temperature measurements are introduced. Heater setpoints, emergency cutoff, temperature limits, polling policy, governor and session recording remain unchanged.

## Earlier display without changing sampling or heater control

The dashboard and HUD can now receive the existing finite temperature response immediately after its mandatory operating-state read succeeds, before the remaining seven live reads finish. A separate, presentation-only watch carries the real response, monotonic receive time, connection epoch and sample sequence. A generation cut on disconnect/reconnect and a four-second monotonic expiry prevent stale temperatures from reappearing. The complete snapshot continues to commit at the original point; temperature targets, state, recording, safety checks and governor behavior do not use the preview. There are no extra Bluetooth transactions or simulated intermediate readings.

This reduces *display latency* by the time remaining in the read batch; it does not create more actual sensor samples per second. The existing `temp_cadence` describes the full accepted polling sequence, not a firmware rate.

## How to decide whether to pursue a faster path

Collect actual idle and active samples on the connected device during ordinary **user-controlled** operation. Compare sample interval, request time and read batch duration. Do not infer internal sensor frequency solely from repeated values at a stable temperature or from the interval between host replies. A device might return the same underlying measurement to multiple requests. If request work dominates, investigate documented supported batching or independently scheduled non-control diagnostics before changing the sampling loop; any change must preserve safety/control latency and protocol ordering, and be validated separately. There is no verified physical-device sample-rate measurement in this update.

## Verification

The pure monotonic-time arithmetic, legacy JSON compatibility, in-process simulated update/reset, REST cadence and desktop stale-caption tests passed. Actual device firmware rate and real wireless latency remain unverified. No physical heating, Bluetooth connection or microphone capture was initiated as part of these tests.
