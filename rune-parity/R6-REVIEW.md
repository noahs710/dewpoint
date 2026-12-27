# Dewpoint R6 • Windows x64 release review

**Ready for a supervised compatibility test. Hold public hardware claims.** This is the live Rune application built from the local DabAI source. The last identifiable baseline was Dot’s R5 release. The source directory had no Git history, so this is a review of the active application paths and their behavior, without a line-by-line historical diff. The installed application and R5 archive were preserved.

## What to send

Send only the full ZIP. Extract it and run **CARTA Test.cmd** for the friend test. Regular users can open **Dewpoint.cmd**. The friend route uses a separate local data folder and writes **CARTA-report.txt** beside the launcher. It never sends the report. Ask for the model, whether the battery matched, and the report. If the app fails before opening, get the exact Windows error too. No heat session is needed.

## Findings and fixes

| Area | Finding | R6 behavior |
| --- | --- | --- |
| Device picker | Live and simulated layouts appended a second inert picker. The CARTA close button could never obtain a Puffco identity. | Each mode has a single bounded picker. CARTA disconnect checks the selected ID and connection generation at click time and again in the engine. A click from an earlier connection cannot close a replacement. |
| Discovery | An early scan exit could miss a later advertisement. The original read could delay subscription. | Diagnostic scans allow six seconds. The monitor validates the exact channel, subscribes first, retries a transient link failure once and attempts a supported read after 1.5 seconds of silence. It does not take over an existing connection. |
| Status | First connection appeared stale. Stream closure could race the first snapshot. | Waiting, fresh, stale and disconnected states are distinct. Four seconds without fresh status hides measurements. Unexpected stream closure is handled, including before the first sample. |
| Dashboard | A CARTA connection exposed disabled flash slots and session actions. | A dedicated monitor presents only reported information. No CARTA heater, profile writes, clock changes or firmware updates. The device family controls headings and copy. User-provided names and historical records are preserved. |
| Settings | Enabled switches had a centered thumb. Fixed settings looked interactive. | A 22-point thumb moves 20 points on a 48-point track. Motion uses Rune springs. Confirmed data drives the state. Read-only rows use text. |
| Navigation and appearance | The selected row had a stripe, extra shortcut box and overlapping highlights. | Single rounded selection, compact brand block, theme-driven edges, gradient shading and a cached background. Rune layer effects implement in-app backdrop blur. Appearance offers Off, 12 and 26, three tint levels and three reflection levels. Main-window and HUD opacity remain independent. This does not implement optical refraction of the Windows desktop. |
| Rendering | Inactive pages were building view models during unrelated updates. | Dashboard, history, achievements and settings construct their models on their own pages. Retained paint and partial damage remain enabled. No egui entry appeared in the active normal dependency tree. |

## Evidence

The final runs passed **227 Rune tests** (226 binary and one library), **342 shared and legacy checks** and **five packaging checks**. Four microphone checks were skipped. The 15 CARTA-filtered tests are included in that total. They cover packet parsing, candidate selection, channel rejection, stream and read replay, early loss, stale data, recovery and scoped disconnect. No physical Bluetooth device was tested.

Rune exercised eight pages in 48 combinations of size, scale and fixture state. The device-family regression inspected rendered page text for both families. The Graphite layout tree placed off and on thumbs at x 1089 and 1109 and aligned the four dashboard links at y 557.63. The companion PNGs are Radeon DX12 **debug** renders at 1180 × 760. The CARTA values and mixed switch positions are synthetic. The release screenshot command stalled, including on R5. Optimized builds were checked separately by native launch and graceful shutdown.

## Cost on the RX 9060 XT

Three launches of each optimized binary on a private Windows desktop with fresh isolated data. Time measures first detected main window, sampled every 200 ms. It is too coarse to claim a startup improvement. Memory is process working set after the short CPU sample. These are startup observations without a device, not frame rate or connected-session battery measurements.

| Measurement | R5 | R6 |
| --- | ---: | ---: |
| ZIP bytes | 22,316,183 | 23,222,104 |
| Executable bytes | 50,612,224 | 53,004,288 |
| Main window detected, milliseconds | 215 / 215 / 214 | 219 / 226 / 215 |
| Working set, MiB | 82.96 / 82.90 / 82.90 | 131.52 / 86.66 / 86.73 |
| Process CPU, percent of one core over seconds 2–5 | 0 / 0.5 / 0 | 94.3 / 0 / 0 |

All six exited with code zero. One R5 run failed the foreground-unchanged check. All three R6 runs passed it. The high first R6 sample is unresolved. In a separate launch through the extracted CARTA script, the app used 86.54 MiB and measured 0.0% CPU over seconds 6–12. That test verified the actual child executable hash, live flag, isolated folder, log destination, report header and graceful close. It did not start a scan. There are still 59 app binary compiler warnings, including unused code. Profiling a connected session and reducing the cold-start cost are still warranted.

## How to read a CARTA report

| Last event or pattern | Interpretation |
| --- | --- |
| ScanRequested then AdapterUnavailable | Windows adapter unavailable or Bluetooth off. |
| NoAdvertisements, NoCartaFound or UnrecognizedVendorData | Discovery did not identify a supported candidate. Record the exact model. |
| CartaAdvertisement but no Selected | Scan saw a candidate. Check that the scan finished and Monitor was clicked. |
| LinkBusy, LinkFailed or DiscoveryFailed | Close other connected apps, wake the unit and retry once. |
| ChannelRejected or SubscribeFailed | The expected service or subscription was unavailable. Do not try unrelated control channels. |
| Subscribed then StatusExpired | Link opened but there was no sustained verified status. |
| ReadStatus only | One read succeeded. Continuous updates remain unproven. |
| FirstStatus then Streaming | At least two valid notifications arrived. Check for later StatusExpired or LinkLost and compare the displayed battery. |

The [OpenCarta protocol reference](https://github.com/stefexec/OpenCarta/blob/master/PROTOCOL.md) describes the CARTA Sport and 2 status packets. [OpenCarta’s web implementation](https://github.com/stefexec/OpenCarta/blob/master/index.html) also sends a clock sync. Passive notifications without that write remain the central firmware uncertainty. The monitor intentionally makes no application-level control writes. Bluetooth subscription itself configures notifications.

## Integrity

ZIP SHA-256  5E92BBDAC177493DE2EF33FAE2F374BC27FB2DE57408508C2D8651D5EDDAE783

Executable SHA-256  B0E8F0682718A5E4D2D5710E93CAF452CA230EE7209EDC64098B319330C710BA

291 entries, 170 dependency notice groups. Archive CRC, duplicate paths, launcher text and executable hash verified. This build has not been signed or distributed by this review.
