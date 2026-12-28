# What the score can measure

Dewpoint reads the active state, elapsed time, heater power and chamber temperature. The draw field is an estimate. No dedicated airflow characteristic has been verified in the Peak Pro or Proxy field registry. The calculation has been checked with synthetic readings and recorded Dewpoint traces only. It cannot measure inhaled volume or distinguish airflow from every other source of heat loss.

## Score v2

New scores use `scoring_version: 2` and a 100-point total:

| Component | Points | Signal |
| --- | ---: | --- |
| Consistency | 45 | Estimated draw consistency when a draw estimate exists (`45 * (0.35 + 0.65 * consistency_pct/100)`); otherwise temperature consistency `45 * exp(-(stability_f / 26)^2)`. |
| Cloud pull | 25 | `25 * (1 - exp(-pull_f / 8))`, where `pull_f` is the mean under-target dip `max(target - actual, 0)` over steady warm samples at or above 430°F. |
| Stability | 5 | `5 * exp(-(stability_f / 26)^2)`, a small guard for temperature spread. |
| Extraction | 10 | Share of time spent between 430°F and 590°F. |
| Completion | 10 | `10 * (0.35 + 0.65 * sqrt(completion_pct / 100))`; finishing the plan raises the score without crushing short real sessions. |
| Smoothness | 5 | `5 * exp(-(overshoot_pen / 40 + jitter / 22))`; overshoot above target and zig-zag jitter reduce it. |

Under-target cooling while the chamber is in the vapor band is the pull signal: a harder, steady pull lowers the measured temperature and earns more Cloud pull points. A large, consistent under-target dip is not treated as a tracking error to avoid. Overshoot above target earns no Cloud pull and still lowers Smoothness. Consistency is the largest component: a steady pull scores well, while an erratic pull loses Consistency points even if its average dip is similar.

Steady samples start after the first sample within 35°F of target (or the first sample if none), skipping 15% of the remaining span up to 7 seconds of warmup. Cloud pull uses only steady samples with `actual_f >= 430`, so preheat or cooling below the vapor band is not rewarded as pull.

### Historical calibration

Twelve recorded local sessions (all stored with legacy v1 scores) were reviewed before finalizing v2. Their stored scores are not rewritten. An earlier v2 draft scored those same traces harshly: steady near-complete sessions landed around 70 (C), short high-temperature sessions and long slightly erratic sessions dropped to the mid-40s to low-50s (D), and high-temperature 575°F sessions lost almost all Extraction points because the band ended at 560°F.

The released curves were adjusted instead of lowering the top grade: temperature consistency uses a Gaussian spread curve so a steady 2-6°F spread scores near full Consistency, Cloud pull reaches useful points with an 8-15°F sustained dip, draw estimates keep a small consistency baseline rather than collapsing on one noisy event, Completion uses a square-root curve with a small floor, Smoothness uses gentler scales, and the vapor band includes 560-590°F. Re-scoring the same twelve traces with the final v2 curves gives 62.2-83.5 points: 3 C, 6 B, 3 A, and no D. Synthetic regression checks show the intended spread: a clean no-pull session scores B (76.5), a soft 5°F pull scores A, a steady 12°F pull scores S, a steady 18°F pull scores S+, and an erratic pulled session stays around C. There is no claim that every real session gets a top grade; S and S+ still require a strong, consistent pull.

Stored pre-v2 scores remain readable with their original fields and saved values. New records write `precision: 0`, `consistency`, `pull`, and `scoring_version: 2`; history and result views show the v2 breakdown for v2 records and keep the legacy breakdown for older records.

## Draw signal checks

- The device must report Active. A missing power reading breaks the sequence. The power field is `/p/htr/pwr`, float32 on Peak Pro and signed int32 divided by 1,000 on Proxy.
- Consecutive samples must be 0.05 to 1.5 seconds apart. The target must move at most 0.5°F per sample, and the chamber must be within 30°F of the target.
- Four baseline samples must stay within 15% of average power and 2°F of average chamber temperature.
- A candidate needs three or more consecutive power readings over 118% of baseline and a chamber dip of at least 2°F. An uninterrupted run counts once. The estimate updates as more samples arrive.
- Draw consistency compares the mean absolute deviation of the extra power to its mean. The result is averaged across qualifying events. With no qualifying event, the API returns a null `draw_estimate` and the score uses temperature consistency alone.

## Regression checks

Run `cargo test -p dewpoint-core --lib scoring`. The tests cover power changes without a temperature dip, interrupted readings, a target change, variation late in a sustained event, an accurately followed moving target, harder consistent pulls raising the score, overshoot and below-band cooling earning no pull, draw consistency dominating the total, thermal fallback consistency, the synthetic rank spread from flat B through steady S+ and rough C, high-temperature extraction, and legacy score deserialization. The API integration test checks that recorded power samples reach the result. The simulator cannot establish whether a real inhalation caused a particular change in load.

To validate the estimate against hardware, compare independently annotated airflow intervals with saved power and temperature samples for each device and firmware. Include no-flow controls and target changes. Count missed events and false detections separately before treating the estimate as reliable.
