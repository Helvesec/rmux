# Benchmarks

The [RMUX 0.11.0 campaign](https://github.com/Helvesec/rmux-packages/releases/tag/benchmarks-0.11.0-20261201)
contains the Linux, macOS and Windows results, CSVs and source JSON.

- [Download the complete campaign](https://github.com/Helvesec/rmux-packages/releases/download/benchmarks-0.11.0-20261201/rmux-0.11.0-benchmarks-20261201.zip)
- [Compare 0.10.0 and 0.11.0 on Linux and macOS](https://github.com/Helvesec/rmux-packages/releases/download/benchmarks-0.11.0-20261201/annexe-0.10.0-contre-0.11.0.md)

## Versions Measured

- Measurement scripts: `b640f340201fcd77f2317d9fcd285fd19f4c604b`.
- Binaries: the published [v0.11.0 archives](https://github.com/Helvesec/rmux/releases/tag/v0.11.0),
  built from `d9f8563c07478319ed595c56cbe4cbeba1d483a7`.

The script revision is not public yet. The campaign includes the collected
measurements; it does not measure a new build of RMUX.

## Reading the Results

Measurements were taken on December 1, 2026, on each machine locally:
Linux x86_64, a Mac mini with Apple Silicon, and Windows 11 x64.
Unix runs use 15 iterations; Windows uses 5. Lower p50 latency is better.

`≈ same speed` spans 0.80x to 1.25x. Missing or unavailable operations are shown
as `-`, never estimated. Zellij and GNU screen rows cover exact equivalents
or close approximations.

Windows has no native comparator in this campaign, so no speed ratio is shown.
The 0.10.0 Windows binary did not start in this measurement setup; the separate
0.10/0.11 comparison covers Linux and macOS only.

Linux timings cluster near the measurement driver's resolution, which can hide
small differences. Results describe these machines and workloads, not a general
speed ranking. On macOS, the scripts left shells running; these were stopped
after each run.

## Verify the Download

The ZIP contains `SHA256SUMS` for its report, CSVs and JSON files.
The ZIP's SHA256 is:

```text
56eff322b757a4f754f3d86ec47c293e133056b14db2f7ef2767e9fa5c527f6f
```
