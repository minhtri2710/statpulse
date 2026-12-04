# StatPulse Performance Verification Log

This document records the measurement method, HEAD baselines (`efbbeb2`), and every optimization attempt (both kept and reverted, plus rejected-without-trying options) following the `performance-verification` loop.

## Method

### Scenarios
1. **Lab CPU (`perf_probe`)**: Ignored host unit tests in `src-tauri/src/perf_probe.rs` running collectors at real application cadences on a 500 ms scheduler (10 s unmeasured warm-up, then `PERF_PROBE_SECS` default 60 s measured), accounting CPU via `libc::getrusage` (`RUSAGE_SELF` + `RUSAGE_CHILDREN`):
   - `island_collapsed`: `tray_telemetry_snapshot(false)` every 1.5 s, `collect_pill_extras()` every 3.5 s, `is_camera_or_mic_active()` every 6 s, `collect_devices_snapshot()` every 12 s.
   - `island_expanded_home`: `tray_telemetry_snapshot(true)` every 1.5 s, `collect_system_extras()` and `ports::list_listening_ports()` every 3.5 s, `is_camera_or_mic_active()` every 6 s, `collect_devices_snapshot()` every 12 s.
   - `collector_breakdown`: each collector isolated at its real cadence for 60 s (warm caches) to attribute CPU cost.
2. **Field GUI (`field-run.sh`)**: Real `StatPulse.app` launched with isolated `HOME=$TMPDIR/statpulse-perf-home` (`launch_at_login=false`, `layout_density="dynamic_island"`, `telemetry_interval_ms=1500`). After a 30 s warm-up, measures `ps -o time=` CPU delta and `vmmap --summary` physical footprint over 120 s in `collapsed` and `expanded` (`statpulse://open/home`) modes, plus a 15-minute (`900s --memgrowth`) footprint check.
3. **Build & Binary Size (`build-metrics.sh`)**: Warm `touch src-tauri/src/lib.rs` rebuild timing (3 runs) for `--release --bins` and `--bins`, release binary byte sizes (`statpulse`, `fan-actuation-daemon`), and Vite frontend bundle sizes (`npm run build`).

### Commands
- Lab probe (3 runs): `scripts/perf/probe.sh`
- Collector breakdown: `cargo test --release --manifest-path src-tauri/Cargo.toml --lib perf_probe::collector_breakdown -- --ignored --nocapture --test-threads=1`
- Build metrics: `scripts/perf/build-metrics.sh`
- Field run: `scripts/perf/field-run.sh <path/to/StatPulse.app> <collapsed|expanded> <secs> [--memgrowth]`

### Keep / Revert Rule
- One variable changed per measurement; 3 runs per stochastic metric, summarized by median and `[min-max]`.
- **Keep** only if:
  1. After-median strictly improves over before-median,
  2. Min–max ranges do not overlap (for stochastic timings; deterministic sizes need 1 run),
  3. Gain is >= 5% of that scenario's total (or meets the stated phase threshold for build profile items), and
  4. All CI checks pass (`npm test`, `npm run build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, `npm run generate:types && git diff --exit-code src/generated`).
- Otherwise **revert** and log the reason below.
- Never drop required product work (UI freshness, validation, 5 s fan/charge lease heartbeat, per-tick charge re-assertion).
- **Profiling note**: Once `[profile.release] strip = true` is active, native symbol profiling (`sample` / Instruments) requires building with `CARGO_PROFILE_RELEASE_STRIP=false`.

## Baselines (HEAD `efbbeb2`)

_To be populated in Phase 1._

## Attempt Log

| # | Area | Idea | Baseline -> Result | Verdict | Reason |
| --- | --- | --- | --- | --- | --- |
| 0 | Harness | Add `perf_probe`, `scripts/perf/*`, `docs/performance.md` | — | Kept | Measurement baseline tooling (`perf: add measurement harness`) |

## Budgets

_To be established from Phase 1/2 measurements._

## How to Re-run

```bash
# 1. Lab CPU (3x60s per scenario)
scripts/perf/probe.sh

# 2. Collector attribution breakdown
cargo test --release --manifest-path src-tauri/Cargo.toml --lib perf_probe::collector_breakdown -- --ignored --nocapture --test-threads=1

# 3. Build time & binary sizes
scripts/perf/build-metrics.sh

# 4. Field run (quit installed StatPulse.app first, relaunch afterwards)
osascript -e 'quit app "StatPulse"'
scripts/perf/field-run.sh src-tauri/target/release/bundle/macos/StatPulse.app collapsed 120
scripts/perf/field-run.sh src-tauri/target/release/bundle/macos/StatPulse.app expanded 120
open -a /Applications/StatPulse.app
```
