# StatPulse Performance Verification & Budgets

This document defines the measurement harness, current `v2.0.2` native Rune performance budgets and verified baselines, and recent Rune optimization history. (Earlier Tauri/WebKit baselines live in Git history.)

## Method

### Scenarios
1. **Lab CPU (`perf_probe`)**: Ignored host tests in [crates/statpulse-core/src/perf_probe.rs](../crates/statpulse-core/src/perf_probe.rs) driving collectors on a 500 ms scheduler (10 s warm-up, then `PERF_PROBE_SECS` default 60 s measured), accounting CPU via `libc::getrusage` (`RUSAGE_SELF` + `RUSAGE_CHILDREN`):
   - `island_collapsed`: `tray_telemetry_snapshot(false)` every 1.5 s, `collect_pill_extras()` every 3.5 s, `is_camera_or_mic_active()` every 6 s, `poll_island_bluetooth()` every 12 s.
   - `island_expanded_home`: `tray_telemetry_snapshot(true)` every 1.5 s, `collect_system_extras()` and `ports::list_listening_ports()` every 3.5 s, `is_camera_or_mic_active()` every 6 s, `poll_island_bluetooth()` every 12 s.
   - `collector_breakdown`: each collector isolated at its real cadence for 60 s (warm caches) to attribute CPU cost.
2. **Field GUI (`scripts/perf/field-run.sh`)**: Signed `StatPulse.app` launched against an isolated temporary `HOME` (`launch_at_login=false`, `telemetry_interval_ms=1500`). After warm-up, measures `ps -o time=` CPU delta and `vmmap --summary` physical footprint over `collapsed` (Dynamic Island) and `expanded` (`--open`) runs.
3. **Build & Binary Size (`scripts/perf/build-metrics.sh`)**: Warm rebuild timings and release executable sizes (`statpulse-rune`, `fan-actuation-daemon`).

### Keep / Revert Contract
- Change one variable per measurement; run 3 trials for stochastic timing and summarize as median `[min-max]`.
- **Keep** only if the median improves cleanly with non-overlapping ranges (or eliminates background child subprocesses / adds verified idle-screen savings) while all CI gates pass; otherwise **revert**.
- Never drop required correctness work (5 s fan/charge lease heartbeats, per-tick charge enforcement, history recording, alerts, Keep Awake rules, or live Dynamic Island freshness).
- **Profiling note**: Because `[profile.release]` sets `strip = true`, symbol profiling via `sample` requires building with `CARGO_PROFILE_RELEASE_STRIP=false`.

## Current Rune-Native Budgets (`v2.0.2`)

- **Release Binary Size**: `statpulse-rune` (`--release --bins`) `<= 24,000,000 bytes`, `fan-actuation-daemon <= 550,000 bytes` — guard: `scripts/perf/build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000`
- **Build Time**: Release warm rebuild `<= 180 s`, Dev warm rebuild `<= 3.5 s` — guard: `scripts/perf/build-metrics.sh`
- **Lab CPU (`statpulse-core` collectors, `scripts/perf/probe.sh`)**:
  - `island_collapsed` median `<= 0.8%` 1-core (`0.00s` children)
  - `island_expanded_home` median `<= 3.5%` 1-core
- **Field GUI (`scripts/perf/field-run.sh`)**:
  - `collapsed`: `statpulse_cpu_pct <= 1.5%`, end footprint `<= 32.0 MB` (`--max-cpu-pct 1.5 --max-footprint-mb 32.0`)
  - `expanded`: `statpulse_cpu_pct <= 3.5%`, end footprint `<= 45.0 MB` (`--max-cpu-pct 3.5 --max-footprint-mb 45.0`)

## Verified Progression (`v2.0.0` -> `v2.0.1` -> `v2.0.2`, Apple M1 Max)

| Metric | Source | `v2.0.0` (`66d2f65`) | `v2.0.1` (`e8638b7`) | `v2.0.2` Round 3 (`11126b8` base) | `v2.0.2` Final (`5034451`) | Total Change vs `66d2f65` |
| --- | --- | --- | --- | --- | --- | --- |
| `collapsed` Field CPU (awake) | `field-run.sh` (3×30s) | `22.34% [21.83–23.16]` | `3.73% [2.36–3.79]` | `1.20% [1.16–1.23]` (`1.32%` 120s) | **`0.80% [0.63–0.83]`** (`0.24%` 120s locked) | **`-96.4%`** (awake) / **`-98.9%`** (locked) |
| `collapsed` Field RAM (end / peak) | `field-run.sh` | `44.5 MB` / `45.9 MB` | `27.2 MB` / `28.4 MB` | `26.2 MB` / `28.5 MB` | **`21.2 MB`** / **`23.9 MB`** (`21.1 MB` 120s) | **`-52.4%`** end |
| `expanded` Field CPU | `field-run.sh` (Home) | `2.69%` (30s) | `2.93% [2.66–2.96]` (30s) | `3.31%` (120s) | **`2.99% [2.93–3.26]`** (30s awake) / `1.32%` (120s locked) | Within `3.5%` budget |
| `expanded` Field RAM (end / peak) | `field-run.sh` (Home) | `37.1 MB` / `52.2 MB` | `43.4 MB` / `45.4 MB` | `38.8 MB` / `46.2 MB` | **`29.1–30.0 MB`** / **`32.3–32.4 MB`** | **`-30.9%`** end vs `v2.0.1` |
| `island_collapsed` Lab CPU | `probe.sh 3` (1-core) | `1.275%` | `1.040%` (`0.201s` children) | `0.700%` (`0.062s` children) | **`0.480% [0.450–0.490]`** (**`0.000s` children**) | **`-62.4%`** (`-100%` child CPU) |
| `island_expanded_home` Lab CPU | `probe.sh 3` (1-core) | `2.640%` | `2.220%` | `1.930%` | **`2.450% [2.450–2.460]`** | `<= 3.5%` budget |
| `statpulse-rune` / `daemon` | `build-metrics.sh` | `22,863,920 B` / `500,496 B` | `22,863,952 B` / `500,496 B` | `22,880,576 B` / `500,496 B` | `22,882,960 B` / `500,496 B` (46.5s rebuild) | `+0.08%` (`<= 24 MB` budget) |

## Optimization Summary (`v2.0.0` -> `v2.0.2`)

### Key Changes Kept
- **Remove idle 30 FPS island animations (`66d2f65` -> `92dc355`)**: Replaced repeating 30 FPS wave `Sequence` animations with live CPU-proportional bar heights (`22.34% -> 5.29%` collapsed CPU).
- **Tight collapsed canvas & `OverlayInput::All` (`bca06b0`)**: Shrunk collapsed overlay to pill bounds (`prewarm: false`, `.release_gpu_when_hidden()`, `512 × 44` / `342 × 44`), disarming Rune's 120 Hz pointer polling timer while idle (`collapsed` RAM `46.8 -> 27.6 MB`, CPU `5.29% -> 3.73%`).
- **Round 3 (`e8638b7` -> `11126b8`)**:
  - `KeepAwakeManager::status_without_assertions` gating sleep-assertion fetches while collapsed (`3.73% -> 2.93%`).
  - Scoped island morph to `.frame_motion(motion::MORPH)` + `.motion(Spring::NONE)` on `island-top-strip` + rounded wave bars + `.frame_latency(1)` (`2.93% -> 1.30% [1.20–1.33]`).
  - `VisibleTickPlan` gating collapsed-only collectors (`ports`, `devices`, `power_mode`, `history.get_payload`) + `set_island_expanded(true)` refresh (`1.30% -> 1.20%`, `25.4 MB`).
  - Eliminated `/bin/ps` spawns inside `collect_av_privacy()` when camera state is natively known and `pmset` lacks `"Created for PID:"` (`probe.sh` `cpu_children_s` `0.201s -> 0.069s`).
- **Round 4 (`11126b8` -> `5034451`)**:
  - Removed unused `rune-mac` dependency from `crates/statpulse-rune/Cargo.toml`.
  - Replaced `/usr/bin/pmset -g assertions` with native IOKit `IOPMCopyAssertionsByProcess` in `macos_bridge.m` (`probe.sh` `island_collapsed` `cpu_children_s`: `0.062s -> 0.000s`).
  - Added `IokitTrayAdapter` (`4.5s` `TRAY_BATTERY_TTL`, invalidated on charge-control writes) for background tray snapshots (`probe.sh` `island_collapsed`: `0.670% -> 0.410%`; field `collapsed`: `1.20% -> 0.83% [0.77–0.86]`).
  - Added tab-scoped `ExtrasSections` (`collect_system_extras_scoped`) so `expanded` dashboards collect deep host/storage/container/network extras only for the active tab or configured AI alerts (`expanded` RAM `43.4 MB -> 30.0 MB [28.6–30.3]`, peak `32.3 MB`).
  - Removed unconditional every-1.5s `tray.set_menu` rebuilds (handled synchronously by `TrayEvent::MenuOpened`), cached `last_island_display`/`last_island_visible`, and skipped `app_handle.update` when hidden (`collapsed` awake `0.80% [0.63–0.83]`, `21.2 MB`).
  - Added `is_display_asleep_or_locked()` adaptive `4s` cadence floor (`< 5s` lease heartbeat) and UI push gating during display sleep or screen lock (`0.24%` collapsed / `1.32%` expanded over 120s with `asleep=1, locked=1`).

### Reverted / Rejected Experiments (Logged)
- **Round 1–2**: Fat LTO + `opt-level = 3` (`statpulse-rune` `+16.4%`, release rebuild `3x`), early `CollapsedPillKey` diffing (metrics churn nearly every tick; revisited cleanly after motion scoping in R3-4b and still regressed `1.30% -> 1.40%`).
- **Round 3**: Collector gating & wake trimming before island `.frame_motion` scoping (`R3-2` `3.43%`, `R3-3` `3.19%`), `AppleSmartBattery`-first IOKit probe (`R3-5a`: regressed `probe.sh` `cpu_total_s` `0.312 -> 0.326s`).

## How to Re-run

```bash
# 1. Lab CPU (3x60s per scenario)
scripts/perf/probe.sh

# 2. Collector attribution breakdown
cargo test --locked --release -p statpulse-core --lib perf_probe::collector_breakdown -- --ignored --nocapture --test-threads=1

# 3. Build time & binary sizes
scripts/perf/build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000

# 4. Field run with budget guards (quit installed StatPulse.app first, relaunch afterwards)
osascript -e 'quit app "StatPulse"'
scripts/perf/field-run.sh target/release/bundle-rune/macos/StatPulse.app collapsed 120 --max-cpu-pct 1.5 --max-footprint-mb 32.0
scripts/perf/field-run.sh target/release/bundle-rune/macos/StatPulse.app expanded 120 --max-cpu-pct 3.5 --max-footprint-mb 45.0
open -a /Applications/StatPulse.app
```
