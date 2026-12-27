# What the score can measure

Dewpoint reads the active state, elapsed time, heater power and chamber temperature. The draw field is an estimate. No dedicated airflow characteristic has been verified in the Peak Pro or Proxy field registry. The calculation has been checked with synthetic readings only. It cannot measure inhaled volume or distinguish airflow from every other source of heat loss.

## Signal checks

- The device must report Active. A missing power reading breaks the sequence. The power field is `/p/htr/pwr`, float32 on Peak Pro and signed int32 divided by 1,000 on Proxy.
- Consecutive samples must be 0.05 to 1.5 seconds apart. The target must move at most 0.5°F per sample, and the chamber must be within 30°F of the target.
- Four baseline samples must stay within 15% of average power and 2°F of average chamber temperature.
- A candidate needs three or more consecutive power readings over 118% of baseline and a chamber dip of at least 2°F. An uninterrupted run counts once. The estimate updates as more samples arrive.
- Consistency compares the mean absolute deviation of the extra power to its mean. The result is averaged across qualifying events. With no qualifying event, the API returns a null `draw_estimate` and the score uses thermal data alone.

## Regression checks

Run `cargo test -p dewpoint-core --lib scoring`. The tests include power changes without a temperature dip, interrupted readings, a target change, variation late in a sustained event, and an accurately followed moving target. The API integration test checks that recorded power samples reach the result. The simulator cannot establish whether a real inhalation caused a particular change in load.

To validate the estimate against hardware, compare independently annotated airflow intervals with saved power and temperature samples for each device and firmware. Include no-flow controls and target changes. Count missed events and false detections separately before treating the estimate as reliable.
