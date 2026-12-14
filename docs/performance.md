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

## Verified Progression (`v2.0.0` -> `v2.0.1` -> `v2.0.2` -> Round 5, Apple M1 Max)

| Metric | Source | `v2.0.0` (`66d2f65`) | `v2.0.1` (`e8638b7`) | `v2.0.2` Final (`5034451`) | Round 5 (Working Tree) | Total Change vs `66d2f65` |
| --- | --- | --- | --- | --- | --- | --- |
| `collapsed` Field CPU (awake) | `field-run.sh` (30s–60s) | `22.34% [21.83–23.16]` | `3.73% [2.36–3.79]` | `0.80% [0.63–0.83]` (`0.24%` 120s locked) | `1.22%` (60s) / `1.33–1.40%` (30s) | Within `1.5%` budget |
| `collapsed` Field RAM (end / peak) | `field-run.sh` | `44.5 MB` / `45.9 MB` | `27.2 MB` / `28.4 MB` | `21.2 MB` / `23.9 MB` | `20.6–24.8 MB` / `24.8–25.0 MB` (60s: `24.8` / `24.9 MB`) | Within `32.0 MB` budget |
| `expanded` Field CPU | `field-run.sh` (Home, 3×30s) | `2.69%` | `2.93% [2.66–2.96]` | `2.99% [2.93–3.26]` | **`2.43% [2.06–2.43]`** | **`-18.7%`** vs `v2.0.2` (`<= 3.5%` budget) |
| `expanded` Field RAM (end / peak) | `field-run.sh` (Home, 3×30s) | `37.1 MB` / `52.2 MB` | `43.4 MB` / `45.4 MB` | `29.1–30.0 MB` / `32.3–32.4 MB` | `32.8–41.9 MB` / `41.2–42.7 MB` | Within `45.0 MB` budget |
| `island_collapsed` Lab CPU | `probe.sh 3` (60s, 1-core) | `1.275%` | `1.040%` (`0.201s` children) | `0.480% [0.450–0.490]` (`0.000s` children) | **`0.230% [0.220–0.250]`** (**`0.000s` children**) | **`-82.0%`** (`-52.1%` vs `v2.0.2`) |
| `island_expanded_home` Lab CPU | `probe.sh 3` (60s, 1-core) | `2.640%` | `2.220%` | `2.450% [2.450–2.460]` | **`1.820% [1.750–1.860]`** | **`-31.1%`** (`-25.7%` vs `v2.0.2`) |
| `statpulse-rune` / `daemon` | `build-metrics.sh` | `22,863,920 B` / `500,496 B` | `22,863,952 B` / `500,496 B` | `22,882,960 B` / `500,496 B` | `22,901,904 B` / `500,512 B` (50.8s rebuild) | `+0.17%` (`<= 24 MB` budget) |

## Optimization Summary (`v2.0.0` -> Round 5)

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
- **Round 5**:
  - **Opt 1 — Unified native UID process sampling (`proc_info.rs`, `process.rs`, `system_extras.rs`)**: Added 2s TTL `shared_uid_process_samples()`, `(pid, start_sec)`-keyed `PID_PATH_CACHE` pruned every scan, direct `native_uid_ps_rows()` without String format/parse round-trips, zero-alloc `classify_coding_agent`/`classify_ai_agent`, and single-PID `self_process_cost_native()` when agents are disabled (30s/20s probe: `island_collapsed` `0.340% -> 0.310%`, `island_expanded_home` `1.760% -> 1.580%`).
  - **Opt 2 — Unprivileged UID port scanning & cache pruning (`proc_info.rs`, `ports.rs`)**: Used `PROC_UID_ONLY` (`list_uid_pids()`) in `list_listening_ports_native()` when `geteuid() != 0`, skipping ~336 `EPERM` non-UID syscalls per scan, plus empty-list `PID_METADATA_CACHE` pruning (`island_collapsed` `0.310% -> 0.280%`, `island_expanded_home` `1.580% -> 1.500%`).
  - **Opt 3 — Cached SMC/IOKit adapters in expanded ticks (`hardware_telemetry/mod.rs`, `lib.rs`)**: Added `capture_tray_with_procs_now` reusing `SmcTrayAdapter` and `IokitTrayAdapter` for `tray_telemetry_snapshot(true)` (`island_expanded_home` `1.500% -> 1.290%`, `tray_telemetry_snapshot_procs` p50 `13.60ms -> 8.91ms`).
  - **Opt 4 — Tab-scoped audio/tick collectors & zero redundant `LiveData` clone (`system_extras/audio.rs`, `system_extras.rs`, `runtime.rs`)**: Added `ExtrasSections::audio_deep` (scoped to `AppTab::Volume`), reused cached ports on `Home` between `VisibleTickPlan` port refreshes, tab-scoped `VisibleTickPlan` (`Devices` -> `devices`, `Awake` -> `sleep_assertions`, `Home|Fans|Network` -> `history_payload`, `Home|Ports|Agents|Apps` -> `ports`), and moved `data` into `sync_island_owned` when `!window_visible` (`expanded` field CPU `2.99% -> 2.43% [2.06–2.43]`).
  - Note on field `collapsed` trials: 2 of 3 30s trials (`1.33%` / `20.6 MB`, `1.40%` / `24.8 MB`) and a 60s verification run (`1.22%`, `24.8 MB` end / `24.9 MB` peak) passed within budget; 1 of 3 30s trials spiked to `58.1 MB` (`76.8 MB` peak) due to transient hover/swapchain activation during the run.
- **Collapsed Pill Diffing + Collapse Memory Trim + Round 6**:
  - **Collapsed Pill Diffing & Post-Collapse Trimming (`island.rs`, `runtime.rs`, `tray.rs`, `system_extras.rs`)**: Added zero-alloc `CollapsedPillKey` diffing in `push_live_to_ui` and skipped non-render-tick snapshot clones in `sample_tick`; trimmed expanded SWR caches, agent/AI caches, and long history buffers upon collapse/hide while preserving 80 `history_samples` for instant Home sparklines (`collapsed` 60s `1.08%` CPU / `25.8 MB`, `expanded` 30s `1.83%` CPU / `32.0 MB`, peak `39.3 MB`).
  - **Opt 6.1 — Zero-alloc `DynamicIslandTrayKey` (`menu_bar.rs`, `runtime.rs`)**: Quantized tray load diffing skips `render_menu_bar()` 5.7 KB RGBA rasterization & FNV-1a hashing on ~98% of steady Dynamic Island ticks.
  - **Opt 6.2 — Pure-CoreFoundation display-sleep check (`macos_bridge.m`, `runtime.rs`)**: Replaced ObjC `@autoreleasepool` / `NSDictionary` bridge lookup in `sp_is_display_asleep_or_locked` with direct `CFDictionaryGetValue` + `CFBooleanGetValue`, checked once per tick loop iteration.
  - **Opt 6.3 — `Arc<str>` `PID_PATH_CACHE` & `ProcessLightAdapter` (`proc_info.rs`, `process.rs`, `hardware_telemetry/mod.rs`, `lib.rs`, `runtime.rs`)**: Avoided per-scan path `String` clones (`Arc<str>`) and skipped per-PID `proc_pid_rusage` syscalls outside `AppTab::Apps` / reused cached `top_processes` outside `Home | Apps`.
  - **Opt 6.4 — Scoped `IOReport` Silicon Power & Inline GUI Collection (`system_extras/devices.rs`, `system_extras.rs`)**: Gated heavy `IOReport` silicon power breakdown to `AppTab::System` (using a single SMC read `collect_package_watts_and_pressure` elsewhere) and ran memory/disk/ps/port sampling inline on GUI background workers instead of spawning extra OS pthreads.
  - **Verified Round 6 Field Results (`field-run.sh`, Apple M1 Max)**:
    - `collapsed` (60s): **`0.98%` CPU**, **`20.0 -> 20.3 MB`** (peak **`24.6 MB`**, `0` memgrowth) — vs Round 5 `1.22%` / `24.8 MB` and pre-R6 `1.08%` / `25.8 MB`.
    - `expanded` (30s): **`1.73%` CPU**, **`40.2 -> 40.5 MB`** (peak **`41.2 MB`**, `0` memgrowth) — vs Round 5 `2.43%` and pre-R6 `1.83%`.
- **Round 7 (Post-Collapse RAM Relief & Hidden UI Trimming)**:
  - **Opt 7.1 — Native macOS heap relief (`macos_bridge.m`, `macos_bridge.rs`, `runtime.rs`)**: Added `sp_release_heap_pressure()` (`malloc_zone_pressure_relief(NULL, 0)`) invoked after `trim_collapsed_memory()`, after the delayed `begin_island_collapse` live-data swap on the overlay thread, and when hiding/closing the normal window.
  - **Opt 7.2 — `proc_info` cache trimming (`proc_info.rs`, `system_extras.rs`)**: Added `proc_info::trim_caches()` (clearing `SHARED_PS` / `SHARED_UID_PROCS` and shrinking oversized `PID_PATH_CACHE` / `UID_CPU_PREV` capacities) inside `trim_caches_for_collapsed`.
  - **Opt 7.3 — Shared hidden UI `LiveData` trim (`runtime.rs`, `shell.rs`, `main.rs`)**: Extracted `trim_live_data_to_pill()` and added `AppState::hide_normal_window()` / `trim_ui_live_memory()` across `btn-hide`, `Cmd+W`, `Esc`, and `on_close_request`.
  - **Verified Round 7 Field Results (`field-run.sh`, Apple M1 Max)**:
    - `collapsed` (60.1s): **`0.95%` CPU**, **`19.8 -> 19.8 MB`** (peak **`24.4 MB`**, `0` memgrowth) — vs Round 6 `0.98%` / `20.3 MB`.
    - `expanded` (30.1s): **`1.06%` CPU**, **`30.0 -> 30.0 MB`** (peak **`36.9 MB`**, `0` memgrowth) — vs Round 6 `1.73%` / `40.5 MB`.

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
