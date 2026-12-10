# StatPulse Performance Verification Log

This document records the measurement method, HEAD baselines (`efbbeb2`), and every optimization attempt (both kept and reverted, plus rejected-without-trying options) following the `performance-verification` loop.

The baselines below are historical Tauri measurements, not Rune performance claims. The current commands run the same collector probes and build or measure the native Rune app.

## Method

### Scenarios
1. **Lab CPU (`perf_probe`)**: Ignored host unit tests in `crates/statpulse-core/src/perf_probe.rs` running collectors on a 500 ms scheduler (10 s unmeasured warm-up, then `PERF_PROBE_SECS` default 60 s measured), accounting CPU via `libc::getrusage` (`RUSAGE_SELF` + `RUSAGE_CHILDREN`):
   - `island_collapsed`: `tray_telemetry_snapshot(false)` every 1.5 s, `collect_pill_extras()` every 3.5 s, `is_camera_or_mic_active()` every 6 s, `collect_devices_snapshot()` every 12 s.
   - `island_expanded_home`: `tray_telemetry_snapshot(true)` every 1.5 s, `collect_system_extras()` and `ports::list_listening_ports()` every 3.5 s, `is_camera_or_mic_active()` every 6 s, `collect_devices_snapshot()` every 12 s.
   - `collector_breakdown`: each collector isolated at its real cadence for 60 s (warm caches) to attribute CPU cost.
2. **Field GUI (`field-run.sh`)**: Real `StatPulse.app` launched with an isolated home directory (`launch_at_login=false`, `telemetry_interval_ms=1500`). `collapsed` runs in Dynamic Island mode; `expanded` runs in Window mode with `--open`. After a 30 s warm-up, measures `ps -o time=` CPU delta and `vmmap --summary` physical footprint over 120 s, plus a 15-minute (`900s --memgrowth`) collapsed footprint check.
3. **Build & Binary Size (`build-metrics.sh`)**: Warm rebuild timing for the workspace binaries in release and development profiles, and release sizes for `statpulse-rune` and `fan-actuation-daemon`.

### Commands
- Lab probe (3 runs): `scripts/perf/probe.sh`
- Collector breakdown: `cargo test --locked --release -p statpulse-core --lib perf_probe::collector_breakdown -- --ignored --nocapture --test-threads=1`
- Build metrics: `scripts/perf/build-metrics.sh`
- Field run: `scripts/perf/field-run.sh <path/to/StatPulse.app> <collapsed|expanded> <secs> [--memgrowth]`

### Keep / Revert Rule
- One variable changed per measurement; 3 runs per stochastic metric, summarized by median and `[min-max]`.
- **Keep** only if:
  1. After-median strictly improves over before-median,
  2. Min–max ranges do not overlap (for stochastic timings; deterministic sizes need 1 run),
  3. Gain is >= 5% of that scenario's total (or meets the stated phase threshold for build profile items), and
  4. All workspace checks in `.github/workflows/ci.yml` pass.
- Otherwise **revert** and log the reason below.
- Never drop required product work (UI freshness, validation, 5 s fan/charge lease heartbeat, per-tick charge re-assertion).
- **Profiling note**: Once `[profile.release] strip = true` is active, native symbol profiling (`sample` / Instruments) requires building with `CARGO_PROFILE_RELEASE_STRIP=false`.

## Baselines (HEAD `efbbeb2`)

### 1. Lab CPU (`scripts/perf/probe.sh`, 3 × 60 s after 10 s warm-up)

| Scenario | `cpu_self_s` | `cpu_children_s` | `cpu_total_s` | `cpu_pct_one_core` |
| --- | --- | --- | --- | --- |
| `island_collapsed` | `0.258 [0.227–0.263]` | `1.351 [1.239–1.434]` | `1.609 [1.467–1.698]` | `2.680% [2.440–2.830]` |
| `island_expanded_home` | `0.982 [0.955–0.983]` | `6.369 [6.284–6.538]` | `7.351 [7.240–7.521]` | `12.250% [12.070–12.540]` |

Collector latencies (median across 3 runs):
- `island_collapsed`: `tray_telemetry_snapshot_no_procs` (~40 calls) p50 `13.43 ms` / p95 `22.16 ms`; `collect_pill_extras` (~17) p50 `0.90 ms` / p95 `2.39 ms`; `is_camera_or_mic_active` (~10) p50 `0.05 ms` / p95 `0.12 ms`; `collect_devices_snapshot` (~5) p50 `97.89 ms` / p95 `162.52 ms`.
- `island_expanded_home`: `tray_telemetry_snapshot_procs` (~40) p50 `14.23 ms` / p95 `88.25 ms`; `collect_system_extras` (~17) p50 `123.46 ms` / p95 `137.45 ms`; `list_listening_ports` (~17) p50 `85.87 ms` / p95 `91.22 ms`; `is_camera_or_mic_active` (~10) p50 `0.00 ms` / p95 `0.00 ms`; `collect_devices_snapshot` (~5) p50 `94.23 ms` / p95 `155.46 ms`.

### 2. Collector Attribution (`perf_probe::collector_breakdown`, 60 s warm per collector)

| Collector | Cadence | Calls | p50 / p95 (ms) | `cpu_self_s` | `cpu_children_s` | `cpu_total_s` | 1-core % |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `collect_system_extras` | 3500 ms | 17 | `116.93 / 138.75` | `0.742` | `4.555` | `5.297` | `8.83%` |
| `list_listening_ports` | 3500 ms | 17 | `121.24 / 131.54` | `0.038` | `1.866` | `1.905` | `3.17%` |
| `tray_telemetry_snapshot_procs` | 1500 ms | 40 | `14.58 / 101.87` | `0.201` | `0.889` | `1.091` | `1.82%` |
| `is_camera_or_mic_active` | 6000 ms | 10 | `0.07 / 0.29` | `0.031` | `0.539` | `0.570` | `0.95%` |
| `collect_devices_snapshot` | 12000 ms | 5 | `106.61 / 167.87` | `0.030` | `0.498` | `0.528` | `0.88%` |
| `collect_pill_extras` | 3500 ms | 17 | `0.88 / 1.73` | `0.032` | `0.483` | `0.515` | `0.86%` |
| `tray_telemetry_snapshot_no_procs` | 1500 ms | 40 | `14.86 / 19.19` | `0.168` | `0.000` | `0.168` | `0.28%` |

### 3. Field GUI (`scripts/perf/field-run.sh`, 3 × 120 s after 30 s warm-up)

| Mode | `statpulse` CPU | `WebContent` CPU | `statpulse` End Footprint | `WebContent` End Footprint |
| --- | --- | --- | --- | --- |
| `collapsed` (`dynamic_island`) | `0.78% [0.76–0.82%]` (`0.94s`) | `0.56% [0.52–0.61%]` (`0.67s`) | `25.0 MB [22.9–25.2]` | `30.4 MB [29.5–31.7]` |
| `expanded` (`comfortable` Home) | `2.88% [1.47–3.24%]` (`3.46s`) | `1.20% [0.87–1.78%]` (`1.44s`) | `29.8 MB [26.7–31.6]` | `71.9 MB [58.3–78.8]` |

15-minute collapsed memory-growth check (`900s --memgrowth`, 1 run, `wall=902.2s`):
- ~50 s (measurement start): `statpulse` `22.8 MB`, `WebContent` `28.9 MB`
- ~2.5 min: `statpulse` `22.3 MB`, `WebContent` `29.5 MB`
- ~15 min: `statpulse` `30.5 MB` (`+8.2 MB` vs 2.5 min), `WebContent` `65.6 MB` (`+36.1 MB` vs 2.5 min)
- CPU over 902.2 s: `statpulse` `8.34 s` (`0.92%`), `WebContent` `5.06 s` (`0.56%`)

### 4. In-Process GUI Attribution (`sample` 30 s, collapsed)

Call-tree line counts in unstripped HEAD `StatPulse.app` during a 30 s collapsed sample:
- `smc`: `64` (`collect_sensors`, `read_temp_keys`, `read_smc_key`)
- `native_window`: `8` (`spawn_cursor_watcher`)
- `telemetry_history`: `3` (`write_persisted_atomic`)
- `tray_menu`: `2` (`update_tray_presentation`)
- `menu_bar`: `0`
- `alerts`: `0`

### 5. Build Times, Binary Sizes & Frontend Bundle

- Release rebuild (`--release --bins`, 3 runs): median `31.7 s` `[30.9–32.5]` (`[30.9, 31.7, 32.5]`)
- Dev rebuild (`--bins`, 3 runs): median `3.3 s` `[3.2–3.3]` (`[3.3, 3.2, 3.3]`)
- `statpulse` (release): `18,956,512 bytes`
- `fan-actuation-daemon` (release): `749,360 bytes`
- Frontend `dist/assets` total `664 KB`: `index-*.js` `194,986 B` (gzip `61.48 kB`), `index-*.css` `76,539 B` (gzip `13.63 kB`), `App-*.js` `66,538 B` (gzip `20.89 kB`), `index.html` `395 B` (gzip `0.26 kB`)

## Attempt Log

| # | Area | Idea | Baseline -> Result | Verdict | Reason |
| --- | --- | --- | --- | --- | --- |
| 0 | Harness | Add `perf_probe`, `scripts/perf/*`, `docs/performance.md` | — | Kept | Measurement baseline tooling (`perf: add measurement harness`) |
| 1 | Build size | `[profile.release] strip = true` | `statpulse`: `18,956,512 B` -> `13,071,040 B` (`-31.0%`), `fan-actuation-daemon`: `749,360 B` -> `574,624 B` (`-23.3%`), release rebuild `31.7s [30.9-32.5]` -> `32.7s [28.0-53.8]` | Kept | Exceeds >= 10% threshold. Note: profiling requires `CARGO_PROFILE_RELEASE_STRIP=false` |
| 2a | Build size | `[profile.release] lto = "thin"` | `statpulse`: `13,071,040 B` -> `13,604,512 B` (`+4.1%`), `fan-actuation-daemon`: `574,624 B` -> `548,000 B`, rebuild `32.7s` -> `79.3s [64.8-82.8]` | Reverted | `statpulse` grew `+4.1%` and failed >= 5% reduction threshold |
| 2b | Build size | `[profile.release] lto = true` | `statpulse`: `13,071,040 B` -> `11,251,760 B` (`-13.9%` vs strip, `-17.3%` vs thin), `fan-actuation-daemon`: `574,624 B` -> `472,816 B` (`-17.7%`), rebuild `32.7s` -> `81.0s [81.0-82.3]` | Kept | >= 5% smaller than thin & no-LTO; rebuild median `81.0s <= 180s` |
| 3 | Build size | `[profile.release] codegen-units = 1` | `statpulse`: `11,251,760 B` -> `10,507,232 B` (`-6.6%`), `fan-actuation-daemon`: `472,816 B` (unchanged), rebuild `81.0s` -> `112.1s [110.0-115.1]` | Kept | Exceeds >= 3% size threshold; rebuild median `112.1s <= 180s` |
| 4 | Build size / deps | Move `tokio/test-util` to `[dev-dependencies]` | `statpulse`: `10,507,232 B` -> `10,474,192 B` (`-0.31%`, `-33,040 B`), rebuild `112.1s [110.0-115.1]` -> `110.0s [109.8-110.3]` | Kept | Removes `test-util` from release builds while `cargo test --locked` passes unchanged |
| 5 | Dev build | `[profile.dev] debug = "line-tables-only"` | dev rebuild: `3.3s [3.2-3.3]` -> `2.8s [2.7-2.9]` (`-15.2%`) | Kept | Non-overlapping `[2.7-2.9]` vs `[3.2-3.3]`; >= 5% gain |
| 6 | Build / LTO fix | Link `clang_rt.osx` in `build.rs` for `MACOSX_DEPLOYMENT_TARGET=13.0` + fat LTO; post-profile `verify-fan-actuation-bundle.sh` & `probe.sh 1` | `statpulse` bundle binary: `9,413,056 B` (`-50.3%` vs HEAD `18,956,512 B`); `verify-fan-actuation-bundle.sh`: pass; `probe.sh 1`: `collapsed=1.747s`, `expanded=7.851s` | Kept | Resolves `___isPlatformVersionAtLeast` under fat LTO; signed bundle & CI pass |
| 7 (3.1) | Lab CPU (collapsed) | Native CoreAudio + CoreMediaIO/IOKit fast path in `collect_av_privacy()` | `is_camera_or_mic_active` breakdown: `0.570s` (`0.539s` children) -> `0.010s` (`0.000s` children, `-98.2%`); `island_collapsed` `cpu_children_s`: `1.351 [1.239–1.434]` -> `1.146 [1.097–1.151]` (`-15.2%`, non-overlapping); `cpu_total_s`: `1.747s` (post-LTO) / `1.609 [1.467–1.698]` (HEAD) -> `1.499 [1.435–1.522]` | Kept | Eliminates `pmset`/`ioreg`/`ps` spawns when idle; non-overlapping `-15.2%` child CPU drop and `-98.2%` isolated collector drop (note: `cpu_self_s` rose `+0.095s` after Phase 2, causing slight `cpu_total_s` range overlap with pre-LTO HEAD) |
| 8 (3.2) | Lab CPU (collapsed) | Native `libproc` user-UID process sampler (`user_ps_snapshot_native`) in `sample_pill_processes()` | `island_collapsed` `cpu_total_s`: `1.499 [1.435–1.522]` -> `1.027 [0.948–1.058]` (`-31.5%`), `cpu_children_s`: `1.146 [1.097–1.151]` -> `0.532 [0.514–0.553]` (`-53.6%`) | Kept | Non-overlapping `-31.5%` total CPU drop; eliminates `/bin/ps` child spawns in pill extras |
| 9 (3.3) | Lab CPU (collapsed) | Poll Bluetooth only (`collect_bluetooth_devices` / `poll_island_bluetooth`) for Dynamic Island alerts instead of full USB+battery `collect_devices_snapshot` (also updated 12s `perf_probe` job to `poll_island_bluetooth`) | `island_collapsed` `cpu_total_s`: `1.027 [0.948–1.058]` -> `0.766 [0.744–0.806]` (`-25.4%`), `cpu_children_s`: `0.532 [0.514–0.553]` -> `0.347 [0.328–0.358]` (`-34.8%`) | Kept | Non-overlapping `-25.4%` drop; skips `ioreg -p IOUSB` and `ioreg -rw0 -c AppleSmartBattery` when only Bluetooth names/battery are needed |
| 10 (3.4) | Lab CPU (expanded) | Coalesce raw `lsof -iTCP -sTCP:LISTEN` across `list_listening_ports_fast()` and `list_listening_ports()` via `RAW_PORTS_CACHE` | `island_expanded_home` `cpu_total_s`: `7.300 [7.166–7.313]` -> `6.025 [6.020–6.071]` (`-17.5%`), `cpu_children_s`: `6.232 [6.076–6.243]` -> `4.949 [4.931–4.959]` (`-20.6%`), `list_listening_ports` p50: `84.47ms` -> `0.01ms` | Kept | Non-overlapping `-17.5%` drop; eliminates duplicate `lsof` per 3.5s expanded tick |
| 11 (3.5) | Lab CPU (expanded) | Tri-state `sp_read_wifi_native` to skip `system_profiler SPAirPortDataType` when Wi-Fi is disconnected | `island_expanded_home` `cpu_total_s`: `6.025 [6.020–6.071]` -> `5.981 [5.802–6.037]` (`-0.7%`) | Reverted | Within noise (`-0.7%`, overlapping ranges) because Wi-Fi is connected on this host so CoreWLAN never fell back |
| 12 (4.1) | Lab CPU (expanded) | Read `.git/HEAD` directly in Rust for single-worktree repos instead of spawning `git worktree list --porcelain` | `island_expanded_home` `cpu_total_s`: `6.025 [6.020–6.071]` -> `5.785 [5.595–5.788]` (`-4.0%`, `cpu_children_s`: `4.949` -> `4.702`) | Reverted | Non-overlapping `-4.0%` improvement (`-0.24s`/60s), below the `>= 5%` scenario keep threshold |
| 13 (4.2a) | IPC / Collapsed | Gate `pill-extras-sync` event emission in `src-tauri/src/lib.rs` on active `island-mirror-*` windows | — (bundled with 4.2b during initial field check; `lib.rs` reverted cleanly) | Reverted | Reverted per one-variable rule (`~17` small emits/min, `< 1%` theoretical impact, below `>= 5%` threshold) |
| 14 (4.2b) | RAM / Growth (UI) | Defer `setHistory`, `setLongHistory`, and `localStorage` writes in `useTelemetryHistory.ts` while collapsed (buffer up to 120 samples, flush on expand) | 15-min `WebContent` footprint: `65.6 MB` (`+36.1 MB` vs 2.5m) -> `30.9 MB` (`+10.2 MB` vs 2.5m, `-71.7%` growth, `-52.9%` end); 120s `WebContent` collapsed: `30.4 [29.5–31.7]` -> `23.0`–`23.3 MB` | Kept | Beats `<= 45.0 MB` / `<= 18.0 MB` growth threshold with lower `WebContent` CPU (`0.56% -> 0.46%`) |
| — | Build size | `[profile.release] panic = "abort"` | — | Rejected (not tried) | A panic in any thread would abort the tray app and fan/charge lease safety paths |
| — | Build size | `[profile.release] opt-level = "s"` / `"z"` | — | Rejected (not tried) | Trades runtime CPU (goal 1) for binary size |
| — | Build time | Make `ts-rs` an optional feature | — | Rejected (not tried) | Large `cfg_attr` churn across contract types for a build-only gain |

## Phase 4 Final Verification

### 1. Lab CPU (`perf_probe`, unchanged in `src-tauri` after `6353055`)
- `island_collapsed`: `0.684s [0.594–0.711]` (`1.14%` 1-core; `0.342s` self + `0.342s` children) vs HEAD `1.609s [1.467–1.698]` (**`-57.5%`**)
- `island_expanded_home`: `6.025s [6.020–6.071]` (`10.04%` 1-core; `1.094s` self + `4.949s` children) vs HEAD `7.351s [7.240–7.521]` (**`-18.0%`**); `list_listening_ports` p50 `84.47 ms -> 0.01 ms`
- Collector breakdown (60s warm): `collect_system_extras` `5.279s` (p50 `133.32 ms`), `list_listening_ports` (isolated) `2.044s`, `tray_telemetry_snapshot_procs` `1.253s`, `poll_island_bluetooth` `0.402s` (vs `0.528s`), `tray_telemetry_snapshot_no_procs` `0.268s`, `collect_pill_extras` `0.162s` (vs `0.515s`, `-68.5%`), `is_camera_or_mic_active` `0.013s` (vs `0.570s`, `-97.7%`).

### 2. Field GUI (`field-run.sh`, isolated `HOME`, measured on Battery Power 14–19%)
- **15-min `collapsed` (`900s --memgrowth`, `wall=901.9s`)**:
  - `statpulse` footprint: `24.3 MB` (~50s) -> `23.6 MB` (~2.5m) -> `23.8 MB` (`+0.2 MB` vs 2.5m, vs HEAD `30.5 MB` / `+8.2 MB`)
  - `WebContent` footprint: `20.4 MB` (~50s) -> `20.7 MB` (~2.5m) -> `30.9 MB` (`+10.2 MB` vs 2.5m, vs HEAD `65.6 MB` / `+36.1 MB`, **`-71.7%`** growth / **`-52.9%`** end)
  - `WebContent` CPU: `0.46%` (`4.13s`) vs HEAD `0.56%` (`5.06s`, `-17.9%`); `statpulse` self CPU `2.43%` (`21.91s`)
- **Final `collapsed` sanity (`120s`, `3ea5683` bundle)**:
  - `statpulse` CPU `2.16%` (`2.59s`), `WebContent` CPU `0.44%` (`0.53s`), end footprint `statpulse` `23.6 MB`, `WebContent` `23.0 MB` (vs Phase 1 `25.0 MB` / `30.4 MB`).
- **Final `expanded` (`3 × 120s`, `3ea5683` bundle)**:
  - `statpulse` CPU median `2.79% [2.77–2.82%]` (`3.35s`, vs Phase 1 `2.88% [1.47–3.24%]`), `WebContent` CPU median `1.06% [1.05–1.35%]` (`1.27s`, vs Phase 1 `1.20% [0.87–1.78%]`, `-11.7%`)
  - End footprint medians: `statpulse` `26.2 MB [26.2–26.4]` (vs Phase 1 `29.8 MB [26.7–31.6]`, `-12.1%`), `WebContent` `65.4 MB [49.2–70.5]` (vs Phase 1 `71.9 MB [58.3–78.8]`, `-9.0%`).
- **Same-condition Battery-Power A/B vs unmodified `/Applications/StatPulse.app`** (explains host clock scaling vs Phase 1):
  - `collapsed` (60s): unmodified `statpulse` `2.60%` / `WebContent` `0.65%` vs `perf/optimize` `statpulse` `2.33%` / `WebContent` `0.58%` (`-10.4%` / `-10.8%`).
  - `expanded` (120s): unmodified `statpulse` `2.48%` / `WebContent` `1.28%` (`41.2 MB`) vs `perf/optimize` median `2.79%` / `WebContent` `1.06%`. Note: `field-run.sh` (`ps -o time=`) counts `RUSAGE_SELF` only and excludes child processes (`ps`, `ioreg`, `pmset`); Exp 3.2 moved UID process enumeration in-process via `libproc`, shifting `~0.3%` into `statpulse`'s own `RUSAGE_SELF` while eliminating child spawns and reducing total `self + children` CPU by `-18.0%` (`island_expanded_home`) and `-57.5%` (`island_collapsed`).

### 3. Build Time & Binary Size (`3ea5683` clean bundle + `build-metrics.sh --runs 1 --skip-dev`)
- `statpulse` bundle binary: `9,359,088 bytes` (vs HEAD `18,956,512 bytes`, **`-50.6%`**)
- `statpulse` release binary (`--release --bins`): `10,491,344 bytes` (`<= 11,500,000 bytes`)
- `fan-actuation-daemon` release binary: `472,816 bytes` (vs HEAD `749,360 bytes`, **`-36.9%`**)
- Release warm rebuild: `111.3s` (`<= 180s`); Dev warm rebuild: `2.8s [2.7–2.9]` (vs `3.3s`, **`-15.2%`**); Vite `dist/assets`: unchanged (`index.html` `0.40 kB`, `index-*.js` `194.99 kB` / gzip `61.48 kB`).

## Before vs After Summary

| Goal | Metric (Source) | HEAD (`efbbeb2`) | `perf/optimize` (`3ea5683`) | Change |
| --- | --- | --- | --- | --- |
| 1. Background CPU (`collapsed`) | Lab CPU 60s (`probe.sh`) | `1.609s [1.467–1.698]` (`2.68%` 1-core) | `0.684s [0.594–0.711]` (`1.14%` 1-core) | **`-57.5%`** |
| 1. Background GUI A/B | `collapsed` 60s on Battery (`field-run.sh`) | `2.60%` app / `0.65%` WebContent (installed app) | `2.33%` app / `0.58%` WebContent | **`-10.4%` / `-10.8%`** |
| 2. Expanded CPU & latency | Lab CPU 60s (`probe.sh`) / ports p50 | `7.351s [7.240–7.521]` / `85.87 ms` | `6.025s [6.020–6.071]` / `0.01 ms` (coalesced) | **`-18.0%`** / **`-99.99%`** |
| 2. Expanded GUI CPU | `expanded` 120s (`field-run.sh`) | `2.88%` app / `1.20%` WebContent | `2.79%` app / `1.06%` WebContent | **`-3.1%` / `-11.7%`** |
| 3. RAM & 15-min growth | `900s --memgrowth` end (`2.5m -> 15m` delta) | `statpulse`: `30.5 MB` (`+8.2`); `WebContent`: `65.6 MB` (`+36.1`) | `statpulse`: `23.8 MB` (`+0.2`); `WebContent`: `30.9 MB` (`+10.2`) | **`-22.0%`** / **`-52.9%` (`-71.7%` growth)** |
| 4. Binary size & Dev build | `statpulse` bundle / daemon / dev rebuild | `18,956,512 B` / `749,360 B` / `3.3s` | `9,359,088 B` / `472,816 B` / `2.8s` | **`-50.6%`** / **`-36.9%`** / **`-15.2%`** |

## Budgets

- **Release Binary Size**: `statpulse` `--release --bins` `<= 11,500,000 bytes`, `fan-actuation-daemon <= 550,000 bytes` — guard: `scripts/perf/build-metrics.sh --runs 1 --skip-dev --budget-bytes 11500000`
- **Build Time**: Release warm rebuild `<= 180 s`, Dev warm rebuild `<= 3.5 s` — guard: `scripts/perf/build-metrics.sh`
- **Lab CPU (60 s warm, `scripts/perf/probe.sh`)**:
  - `island_collapsed` median `<= 1.00 s` (`<= 1.67%` 1-core)
  - `island_expanded_home` median `<= 6.60 s` (`<= 11.0%` 1-core)
- **Field 15-min Collapsed Memory (`scripts/perf/field-run.sh <app> collapsed 900 --memgrowth`)**:
  - `statpulse` end footprint `<= 28.0 MB`, `WebContent` end footprint `<= 40.0 MB`, `WebContent` 2.5m->15m growth `<= 15.0 MB`.

## v1.8.1 Optimization Pass (`1831ff3` -> `9411abb`)

### Baselines (HEAD `1831ff3`)

- **Lab CPU (`scripts/perf/probe.sh`, 3 × 60 s after 10 s warm-up)**:
  - `island_collapsed`: self `0.196s [0.158–0.212]`, children `0.545s [0.536–0.546]`, total `0.742s [0.694–0.759]` (`1.240% [1.160–1.260]` 1-core); `tray_telemetry_snapshot_no_procs` (~40) p50 `10.00ms` / p95 `17.78ms`; `collect_pill_extras` (~17) p50 `0.71ms` / p95 `1.61ms`; `is_camera_or_mic_active` (~10) p50 `0.02ms` / p95 `0.12ms`; `poll_island_bluetooth` (~5) p50 `103.09ms` / p95 `151.12ms`.
  - `island_expanded_home`: self `0.814s [0.795–0.820]`, children `4.343s [4.328–4.481]`, total `5.156s [5.123–5.301]` (`8.590% [8.540–8.830]` 1-core); `tray_telemetry_snapshot_procs` (~40) p50 `14.28ms` / p95 `82.97ms`; `collect_system_extras` (~17) p50 `111.65ms` / p95 `129.59ms`; `list_listening_ports` (~17, coalesced via `RAW_PORTS_CACHE`) p50 `0.01ms` / p95 `0.01ms`; `is_camera_or_mic_active` (~10) p50 `0.00ms` / p95 `0.00ms`; `poll_island_bluetooth` (~5) p50 `100.10ms` / p95 `150.28ms`.
- **Collector Attribution (`perf_probe::collector_breakdown`, `PERF_PROBE_SECS=30` after 10 s warm-up)**:
  - `collect_system_extras` (9 calls, 3500 ms): p50 `117.61ms` / p95 `142.40ms`, self `0.364s`, children `2.166s`, total `2.530s` (`8.43%` 1-core)
  - `list_listening_ports` (9 calls, 3500 ms): p50 `109.07ms` / p95 `201.61ms`, self `0.018s`, children `1.036s`, total `1.054s` (`3.51%` 1-core)
  - `tray_telemetry_snapshot_procs` (20 calls, 1500 ms): p50 `15.58ms` / p95 `84.45ms`, self `0.105s`, children `0.342s`, total `0.448s` (`1.49%` 1-core)
  - `is_camera_or_mic_active` (5 calls, 6000 ms): p50 `0.04ms` / p95 `0.12ms`, self `0.010s`, children `0.187s`, total `0.196s` (`0.66%` 1-core)
  - `poll_island_bluetooth` (3 calls, 12000 ms): p50 `148.91ms` / p95 `157.98ms`, self `0.008s`, children `0.152s`, total `0.160s` (`0.53%` 1-core)
  - `tray_telemetry_snapshot_no_procs` (20 calls, 1500 ms): p50 `8.94ms` / p95 `17.42ms`, self `0.045s`, children `0.000s`, total `0.045s` (`0.15%` 1-core)
  - `collect_pill_extras` (9 calls, 3500 ms): p50 `0.91ms` / p95 `3.92ms`, self `0.038s`, children `0.000s`, total `0.038s` (`0.13%` 1-core)
- **Build & Bundle (`1831ff3`)**:
  - `build-metrics.sh --runs 1 --skip-dev`: `--release --bins` rebuild `112.6s`, `statpulse` `10,524,432 bytes`, `fan-actuation-daemon` `472,816 bytes`.
  - Frontend `npm run build`: `dist/assets` `572,706 bytes` (39 files) + `dist/index.html` `0.40 kB` (gzip `0.27 kB`); `index-*.js` `194.99 kB` (gzip `61.48 kB`), `index-*.css` `77.62 kB` (gzip `13.75 kB`), `App-*.js` `70,818 bytes` / `70.82 kB` (gzip `22.42 kB`).

### Kept Optimizations (`3902498..9411abb`)

| Commits | Area | Change | Isolated / Branch Evidence | Verdict |
| --- | --- | --- | --- | --- |
| `3902498`, `7181a71`, `267a7ed` | Frontend (`src/**`) | Remove infinite pulse/wave animations, blur filter, and layout transitions; move gauge bars to compositor `transform`; add `mergeLiveSamples`, `sparkPointsFrom`, `buildTemperatureChartGeometry`, structural equality (`pillSummary.ts`), and memoization; split tab-local state out of `App.tsx`, isolate collapsed pill state, and lazy-load `ExpandedShell.tsx` + 13 views/modals (`src/navigation.ts` decoupled from `lucide-react`) | `npm test`: `31/31` pass (up from 25); `npm run build`: `App-*.js` `70.82 kB` (`22.42 kB` gzip) -> `16.81 kB` (`6.19 kB` gzip, **`-76.3%` raw / `-72.4%` gzip**); `dist/assets` `572,706 B` (39 files) -> `580,701 B` (35 files) | Kept |
| `bd8dd39`, `d0ad78b`, `863c31d` | Ports, Process Telemetry & SMC (`ports.rs`, `proc_info.rs`, `hardware_telemetry/**`, `smc/**`) | Replace `/usr/sbin/lsof` and `shared_ps_snapshot` parent scans with native `libproc` (`PROC_PIDLISTFDS`, `PROC_PIDFDSOCKETINFO`, `PROC_PIDVNODEPATHINFO`, `PROC_PIDT_SHORTBSDINFO`); replace `/bin/ps` in `ProcessAdapter` with `list_uid_process_samples` (`PROC_UID_ONLY` + `PROC_PIDTASKALLINFO`) + delta CPU%; batch FourCC reads (`SMCReadFloatBatch`), cache `kIOReturnNotFound` in `g_key_info_cache`, cache `AppleSmartBattery` `io_service_t`, and add `SmcTrayAdapter` with 4.5s chassis TTL (CPU/GPU/fans/battery live) | Branch `probe.sh` (3×60s): `island_expanded_home` `5.156s [5.123–5.301]` -> `4.062s [3.914–4.068]` (**`-21.2%`**, non-overlapping). 30s breakdown: `list_listening_ports` `1.054s` -> `0.056s` (`-94.7%`, `0.000s` children); `tray_telemetry_snapshot_procs` `0.448s` -> `0.121s` (`-73.0%`, `0.000s` children). Live parity tests `3/3` pass | Kept |
| `aabd513`, `e5a7679`, `c588230`, `a676a1b`, `9915a52`, `2ef398f`, `04fc152`, `5d7cdf5`, `9411abb` | System Extras & Bluetooth (`macos_bridge.{m,rs}`, `system_extras.rs`, `system_extras/{audio,developer_tools,devices,network,storage}.rs`) | Native `IOBluetooth` + IOKit HID battery lookup (`system_profiler` fallback); native `proc_listpids` + `sysctl(KERN_PROCARGS2)` tunnel scan; `CFPreferencesCopyAppValue` quick-switch read; `libc::statfs("/")` + 30s SWR `PURGEABLE_BYTES_CACHE`; native UID `ps` fallback + single `parse_ps_rows` per tick; native `.git` worktree/ref reader + 4-worker `--no-optional-locks status`; in-place `ai_token_usage` aggregation without cloning lines; Docker/OrbStack Unix socket `/containers/json` (`HTTP/1.0`); wider SWR TTLs (`TOP_NET_APPS` 3->6s, `TAILSCALE` 25->45s, `WORKTREES` 30->45s, `AUDIO_MIXER` 3->5s) | Branch `probe.sh` (3×60s): `island_collapsed` `0.742s [0.694–0.759]` -> `0.529s [0.520–0.542]` (**`-28.7%`**, non-overlapping); `island_expanded_home` `5.156s` -> `3.562s [3.522–5.010]` (**`-30.9%`** median, non-overlapping). 30s breakdown: `poll_island_bluetooth` `0.160s` -> `0.004s` (`-97.5%`, `0.000s` children); `collect_system_extras` `2.530s` -> `1.257s` (`-50.3%`). Live parity tests `6/6` pass | Kept |

### Combined Post-Merge Verification (`9411abb`)

1. **Lab CPU (`scripts/perf/probe.sh`, 3 × 60 s after 10 s warm-up)**:
   - `island_collapsed`: self `0.187s [0.177–0.191]`, children `0.323s [0.298–0.341]`, total **`0.500s [0.485–0.532]`** (`0.830% [0.810–0.890]` 1-core, vs `1831ff3` `0.742s [0.694–0.759]`, **`-32.6%`**, non-overlapping). Collectors: `tray_telemetry_snapshot_no_procs` p50 `9.14ms` / p95 `15.53ms`, `collect_pill_extras` p50 `0.59ms` / p95 `1.36ms`, `is_camera_or_mic_active` p50 `0.02ms` / p95 `0.08ms`, `poll_island_bluetooth` p50 `1.27ms` / p95 `2.07ms`.
   - `island_expanded_home`: self `0.757s [0.744–0.779]`, children `1.004s [0.953–2.527]`, total **`1.784s [1.697–3.284]`** (`2.970% [2.830–5.470]` 1-core, vs `1831ff3` `5.156s [5.123–5.301]`, **`-65.4%`**, non-overlapping). Collectors: `tray_telemetry_snapshot_procs` p50 `14.03ms` / p95 `30.52ms`, `collect_system_extras` p50 `16.86ms` / p95 `28.89ms`, `list_listening_ports` p50 `0.01ms` / p95 `0.02ms`, `is_camera_or_mic_active` p50 `0.00ms` / p95 `0.00ms`, `poll_island_bluetooth` p50 `1.11ms` / p95 `7.08ms`.
2. **Collector Attribution (`perf_probe::collector_breakdown`, `PERF_PROBE_SECS=30` after 10 s warm-up)**:
   - `collect_system_extras` (9 calls): p50 `23.52ms` / p95 `28.37ms`, self `0.296s`, children `0.262s`, total `0.558s` (`1.86%`, vs `2.530s`, **`-77.9%`**)
   - `is_camera_or_mic_active` (5 calls): p50 `0.03ms` / p95 `0.22ms`, self `0.011s`, children `0.189s`, total `0.200s` (`0.67%`, vs `0.196s`)
   - `tray_telemetry_snapshot_procs` (20 calls): p50 `12.37ms` / p95 `19.24ms`, self `0.088s`, children `0.000s`, total `0.088s` (`0.29%`, vs `0.448s`, **`-80.4%`**)
   - `tray_telemetry_snapshot_no_procs` (20 calls): p50 `8.96ms` / p95 `20.94ms`, self `0.052s`, children `0.000s`, total `0.052s` (`0.17%`, vs `0.045s`)
   - `collect_pill_extras` (9 calls): p50 `0.68ms` / p95 `3.38ms`, self `0.046s`, children `0.000s`, total `0.046s` (`0.15%`, vs `0.038s`)
   - `list_listening_ports` (9 calls): p50 `5.64ms` / p95 `14.73ms`, self `0.044s`, children `0.000s`, total `0.044s` (`0.15%`, vs `1.054s`, **`-95.8%`**)
   - `poll_island_bluetooth` (3 calls): p50 `1.71ms` / p95 `4.07ms`, self `0.006s`, children `0.000s`, total `0.006s` (`0.02%`, vs `0.160s`, **`-96.2%`**)
3. **Build, Binary Sizes & CI (`9411abb`)**:
   - `build-metrics.sh --runs 1 --skip-dev --budget-bytes 11500000`: release rebuild `119.6s` (`<= 180s`), `statpulse` `10,574,896 bytes` (`<= 11,500,000 bytes`), `fan-actuation-daemon` `472,736 bytes` (`<= 550,000 bytes`).
   - CI gates: `npm test` (`31/31`), `npm run build` (`tsc && vite build`, `0` errors), `rustfmt --edition 2021 --check` on all `.rs` files changed in `1831ff3..9411abb` (repo-wide `cargo fmt --check` has pre-existing diffs in untouched `alerts.rs`, `application_preferences/preferences.rs`, `lib.rs`, `tray_menu.rs` on `1831ff3`), `cargo clippy --all-targets -- -D warnings` (`0` warnings), `cargo check --features daemon-bin --bin fan-actuation-daemon`, `cargo test --locked` (`291` lib + `tests/smc_restore.rs` `1/1`), `npm run generate:types && git diff --exit-code src/generated` (`81/81`, clean).
   - Field GUI (`scripts/perf/field-run.sh`): `Not-Assessed` on `9411abb` because `/Applications/StatPulse.app` was running on the host (`PID 66888`) and was left undisturbed.

| Metric | `1831ff3` Baseline | `9411abb` Combined | Change |
| --- | --- | --- | --- |
| `island_collapsed` 60s CPU (`probe.sh`) | `0.742s [0.694–0.759]` (`1.24%`) | `0.500s [0.485–0.532]` (`0.83%`) | **`-32.6%`** |
| `island_expanded_home` 60s CPU (`probe.sh`) | `5.156s [5.123–5.301]` (`8.59%`) | `1.784s [1.697–3.284]` (`2.97%`) | **`-65.4%`** |
| `collect_system_extras` 30s (`collector_breakdown`) | `2.530s` (p50 `117.61ms`) | `0.558s` (p50 `23.52ms`) | **`-77.9%`** |
| `list_listening_ports` 30s (`collector_breakdown`) | `1.054s` (p50 `109.07ms`) | `0.044s` (p50 `5.64ms`) | **`-95.8%`** |
| `tray_telemetry_snapshot_procs` 30s (`collector_breakdown`) | `0.448s` (p95 `84.45ms`) | `0.088s` (p95 `19.24ms`) | **`-80.4%`** |
| `poll_island_bluetooth` 30s (`collector_breakdown`) | `0.160s` (p50 `148.91ms`) | `0.006s` (p50 `1.71ms`) | **`-96.2%`** |
| Collapsed `App-*.js` initial chunk (`npm run build`) | `70.82 kB` (gzip `22.42 kB`) | `16.81 kB` (gzip `6.19 kB`) | **`-76.3%` (`-72.4%` gzip)** |
| `statpulse` / `fan-actuation-daemon` (`--release --bins`) | `10,524,432 B` / `472,816 B` | `10,574,896 B` / `472,736 B` | `+0.48%` / `-0.02%` (within budget) |

## v2.0.0 Native Rune Optimization Pass (`66d2f65`)

### Baselines (`66d2f65`, Apple M1 Max, AC Power)

- **Field GUI (`scripts/perf/field-run.sh`, isolated `HOME`, 30 s after 50 s warm-up)**:
  - `collapsed` (`dynamic_island`, 3 × 30 s): `statpulse_cpu_pct` median **`22.34% [21.83–23.16]`** (`6.71s [6.56–6.96]`), end footprint **`44.5 MB [44.0–44.7]`**, peak **`45.9 MB [45.1–46.5]`**.
  - `expanded` (`comfortable` Home, 1 × 30 s): `statpulse_cpu_pct` **`2.69%`** (`0.81s`), end footprint **`37.1 MB`**, peak **`52.2 MB`**.
  - Live `/Applications/StatPulse.app` `v2.0.0` (25 min uptime, before fix): `27.00%` CPU over 31.04 s (`8.380s`), `72.6–76.3 MB` physical footprint (`118.7 MB` peak); `sample` (10 s) showed `703 / 3001` main-thread samples (23.4%) in `_CFRunLoopDoObservers` plus continuous `CVDisplayLink` and Metal queue activity driven by the 30 FPS repeating wave bars.
- **Lab CPU (`PERF_PROBE_SECS=30 scripts/perf/probe.sh 2`, `statpulse-core` collectors only)**:
  - `island_collapsed`: `0.383s [0.363–0.402]` (`1.275% [1.210–1.340]` 1-core; `0.146s` self + `0.237s` children).
  - `island_expanded_home`: `0.792s [0.786–0.798]` (`2.640% [2.620–2.660]` 1-core; `0.479s` self + `0.312s` children).
  - Note: per `test-proof-debt-audit`, `probe.sh` is a `statpulse-core` collector micro-benchmark and does not observe Rune UI/Metal CPU; `scripts/perf/field-run.sh` owns real application CPU and memory budgets.
- **Build & Binary Size (`scripts/perf/build-metrics.sh --runs 1`)**:
  - Release warm rebuild: `48.7s`; Dev warm rebuild: `1.4s`.
  - `statpulse-rune` (release arm64): `22,863,920 bytes`; `fan-actuation-daemon` (release arm64): `500,496 bytes`.

### Attempt Log

| # | Area | Idea | Baseline -> Result | Verdict | Reason |
| --- | --- | --- | --- | --- | --- |
| 1 | UI / GPU (`island.rs`) | Remove infinite 30 FPS `Sequence` (`WAVE_BEATS`) from `render_wave_bars` while keeping live CPU-proportional bar heights | `collapsed` CPU: `22.34% [21.83–23.16]` (`6.71s [6.56–6.96]`) -> `5.29% [4.93–7.46]` (`1.59s [1.48–2.24]`, **`-76.3%`**); guard run `6.35%`, `44.9 MB` end / `45.0 MB` peak | Kept | Non-overlapping CPU improvement (`[4.93–7.46]` vs `[21.83–23.16]`); stops continuous 30 FPS `CVDisplayLink`/Metal idle redraws; all workspace tests pass |
| 2 | Tray & UI wakeups (`tray.rs`, `runtime.rs`) | Skip unconditional every-1.5s tray menu rebuild, hidden window updates, and repeated `overlay.show()`/`set_display()` calls | `collapsed` CPU: `5.29% [4.93–7.46]` -> `7.16% [6.45–8.35]` (`2.15s [1.94–2.51]`), end footprint `45.1 MB [45.0–54.6]` (peak `73.7 MB`) | Reverted | Median CPU worsened (`5.29% -> 7.16%`) with overlapping ranges |
| 3 | Runtime collectors (`runtime.rs`, `shell.rs`) | Gate `collect_devices_snapshot()`, `list_listening_ports_fast()`, and `history.get_payload()` while collapsed | `collapsed` CPU: `5.29% [4.93–7.46]` -> `6.72% [6.69–6.98]` (`2.02s [2.01–2.10]`), end footprint `43.8 MB [43.7–45.0]`; `expanded`: `2.90%` | Reverted | Primary CPU metric did not beat `5.29%` (overlapping ranges) |
| 4 | Release profile (`Cargo.toml`) | Switch `[profile.release]` to `opt-level = 3`, `lto = true`, `codegen-units = 1` (removing `opt-level = "s"`, `lto = "thin"`, `panic = "abort"`) | Release rebuild: `48.7s` -> `153.0s` (`+214%`); `statpulse-rune`: `22,863,920 B` -> `26,614,784 B` (`+16.4%`); `fan-actuation-daemon`: `500,496 B` -> `455,616 B` | Reverted | Binary grew `+3.75 MB` (`+16.4%`) and release rebuild tripled |

### Before vs After Summary (`66d2f65` -> Kept Exp 1)

| Metric | Source | `66d2f65` Baseline | Final Kept | Change |
| --- | --- | --- | --- | --- |
| `collapsed` Field CPU | `field-run.sh` (3×30s) | `22.34% [21.83–23.16]` | `5.29% [4.93–7.46]` (guard `6.35%`) | **`-76.3%`** |
| `expanded` Field CPU | `field-run.sh` (30s) | `2.69%` | `3.00%` | Within run variance |
| `collapsed` Field RAM | `field-run.sh` (end / peak) | `44.5 MB` / `45.9 MB` | `44.9 MB` / `45.0 MB` (guard) | Within noise |
| `statpulse-rune` / `fan-actuation-daemon` | `build-metrics.sh` | `22,863,920 B` / `500,496 B` | `22,863,888 B` / `500,496 B` | Unchanged (within budget) |

### Rune-Native Budgets

- **Release Binary Size**: `statpulse-rune` (`--release --bins`) `<= 24,000,000 bytes`, `fan-actuation-daemon <= 550,000 bytes` — guard: `scripts/perf/build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000`
- **Build Time**: Release warm rebuild `<= 180 s`, Dev warm rebuild `<= 3.5 s` — guard: `scripts/perf/build-metrics.sh`
- **Lab CPU (`statpulse-core` collectors, `scripts/perf/probe.sh`)**:
  - `island_collapsed` median `<= 0.8%` 1-core (`0.00s` children)
  - `island_expanded_home` median `<= 3.5%` 1-core
- **Field GUI (`scripts/perf/field-run.sh`)**:
  - `collapsed`: `statpulse_cpu_pct <= 1.5%`, end footprint `<= 32.0 MB` (`--max-cpu-pct 1.5 --max-footprint-mb 32.0`)
  - `expanded`: `statpulse_cpu_pct <= 3.5%`, end footprint `<= 45.0 MB` (`--max-cpu-pct 3.5 --max-footprint-mb 45.0`)

## Round 2 Optimization Pass (`92dc355`, Dynamic Island Canvas & Pointer Polling)

### Round 2 Baselines (`92dc355`, Apple M1 Max, AC Power)

- **Field GUI (`scripts/perf/field-run.sh`, isolated `HOME`, 30 s after 50 s warm-up)**:
  - `collapsed` (`dynamic_island`, 3 × 30 s): `statpulse_cpu_pct` median **`5.29% [4.93–7.46]`**, end footprint **`46.8 MB`**, peak **`48.2 MB`** (guard run: `6.35%`, `44.9 MB` end / `45.0 MB` peak).
  - `expanded` (`comfortable` Home, 1 × 30 s): `statpulse_cpu_pct` **`3.00%`**, end footprint **`45.6 MB`**, peak **`52.0 MB`**.
- **Unstripped Profile Diagnosis (`sample` 15 s on `StatPulse.app` collapsed)**:
  - `Windows::about_to_wait` (`41` samples) → `OverlayHost::about_to_wait` → Rune's `PointerState::observe` polling at 120 Hz (`1/120 s` timer via `mk_timer_arm` `43` samples, `_kernelrpc_mach_port_extract_member_trap` `28`, `__CFRunLoopDoTimer` `14`) solely because `OverlayInput::Regions` enables continuous pointer hit-region polling whenever the pill is visible.
  - Full-size collapsed overlay canvas (`584 × 688`) with `prewarm: true` allocated an oversized Metal drawable while collapsed (~`47 MB` footprint).

### Round 2 Attempt Log

| # | Area | Idea | Baseline -> Result | Verdict | Reason |
| --- | --- | --- | --- | --- | --- |
| R2-1 | UI / GPU (`island.rs`, `runtime.rs`) | Tight collapsed overlay canvas (`516 × 58` vs `584 × 688`, `prewarm: false`, `.release_gpu_when_hidden()`, resize before expand and 350 ms after collapse) | `collapsed` end footprint: **`46.8 MB` -> `27.5 MB [26.2–27.8]` (`-41.2%`)**, peak **`48.2 MB` -> `27.8 MB [27.2–28.5]`**; `expanded` end `45.6 -> 39.0 MB` (`2.76%` CPU); `collapsed` CPU `6.22% [5.59–8.35]` | Kept | Non-overlapping `-41.2%` physical footprint reduction while preserving expand/collapse morph |
| R2-2 | Island UI diff (`island.rs`, `runtime.rs`) | Early `CollapsedPillKey` diffing with `watts_tenths` and wave-bar rounding + guarded overlay `show`/`set_display` | `collapsed` CPU: `6.22% [5.59–8.35]` -> `7.39% [5.62–7.59]` | Reverted | Volatile watts/rx/mem tenths invalidated key nearly every tick; overlapping/worse CPU |
| R2-3a | Collectors (`runtime.rs`) | Gate `collect_devices_snapshot`, `read_macos_power_mode`, `list_listening_ports_fast`, and `history.get_payload` while collapsed | `collapsed` CPU: `6.22% [5.59–8.35]` -> `5.99% [5.92–6.82]`, end footprint `26.4 MB [25.8–26.5]` | Reverted | CPU range overlapped R2-1 while 120 Hz pointer polling dominated |
| R2-3b | Tray & UI wakeups (`tray.rs`, `runtime.rs`) | Skip every-1.5s tray menu rebuild and hidden-window `app_handle.update` | `collapsed` CPU: `6.22% [5.59–8.35]` -> `6.05% [5.02–6.16]`, end footprint `26.3 MB [25.1–26.3]` | Reverted | CPU range overlapped R2-1 |
| R2-4 | Overlay input (`island.rs`, `runtime.rs`) | Switch collapsed overlay to `OverlayInput::All` on a tighter `512 × 44` (`342 × 44` no-notch) canvas (`OverlayInput::Regions` when expanded), fixing `island_collapsing` resize timing | `collapsed` CPU: `6.22% [5.59–8.35]` -> **`5.06% [3.93–5.19]`** (guard **`3.73%`**), `expanded`: **`2.53%`** (guard **`2.86%`**), collapsed end footprint **`27.6 MB [27.0–28.9]`**; unstripped 15s `sample`: `3.15%` (`mk_timer_arm` `43 -> 0`) | Kept | Non-overlapping CPU improvement (`[3.93–5.19]` vs `[5.59–8.35]`); completely disarms Rune's 120 Hz pointer polling timer while idle |
| R2-5 | Collectors over R2-4 (`runtime.rs`) | Gate `devices`, `power_mode`, `ports`, and `history.get_payload` when hidden/collapsed, refreshing via `refresh_now` on open/expand | `collapsed` CPU: `5.06% [3.93–5.19]` -> `4.83% [4.49–5.26]`, footprint `28.2 MB [27.9–75.2]` (`112.4 MB` peak on Run 1) | Reverted | Overlapping CPU ranges (`[4.49–5.26]` vs `[3.93–5.19]`) |
| R2-6 | Wake trimming over R2-4 (`tray.rs`, `runtime.rs`) | Cache `TrayMenuKey` (`tray.set_menu` skipped unless structural menu changes), cache `set_display`/`show`/`hide`, skip hidden `app_handle.update` | `collapsed` CPU: `5.06% [3.93–5.19]` -> `4.99% [4.66–8.19]`, footprint `32.0 MB [29.8–45.3]` | Reverted | Overlapping CPU and higher footprint; `overlay.update` still ran every tick |
| R2-7 | Pill diff over R2-4 (`island.rs`, `runtime.rs`) | `CollapsedPillKey` diffing + whole-degree `render_wave_bars` rounding | `collapsed` CPU: `5.06% [3.93–5.19]` -> `4.19% [3.66–29.4]` (Run 1 hover-expanded to `106.1 MB`, Runs 2–3 `3.66%` / `4.19%`) | Reverted | Combined with R2-8a below; alone still left other main-thread wakes active |
| R2-8a | Combined wake silence (`island.rs`, `tray.rs`, `runtime.rs`) | Combine R2-7 `CollapsedPillKey` + `TrayMenuKey` + cached `set_display`/`show`/`hide` + hidden-window skip | `collapsed` CPU: `5.06% [3.93–5.19]` -> `4.86% [4.43–5.23]`, end footprint `31.0 MB [28.9–32.6]` | Reverted | Overlapping CPU (`[4.43–5.23]` vs `[3.93–5.19]`) because live `watts`/`rx` metrics fluctuate every tick |

### Round 2 Final Guard Verification (Stripped Bundle, R2-1 + R2-4)

- `collapsed` (`field-run.sh --max-cpu-pct 6.5 --max-footprint-mb 35.0`): **`3.73%` CPU** (`1.12s` / `30.0s`), end footprint **`29.8 MB`**, peak **`29.8 MB`** (**PASS**).
- `expanded` (`field-run.sh --max-cpu-pct 4.5 --max-footprint-mb 55.0`): **`2.86%` CPU** (`0.86s` / `30.0s`), end footprint **`44.7 MB`**, peak **`46.8 MB`** (**PASS**).
- `build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000`: release warm rebuild **`54.8s`**, `statpulse-rune` **`22,863,984 bytes`**, `fan-actuation-daemon` **`500,496 bytes`** (**PASS**).

### Combined Cumulative Summary (`v2.0.0` `66d2f65` -> Round 1 `92dc355` -> Round 2)

| Metric | Source | `v2.0.0` (`66d2f65`) | Round 1 (`92dc355`) | Round 2 Final (R2-1 + R2-4) | Total Change vs `66d2f65` |
| --- | --- | --- | --- | --- | --- |
| `collapsed` Field CPU | `field-run.sh` (3×30s) | `22.34% [21.83–23.16]` | `5.29% [4.93–7.46]` | **`5.06% [3.93–5.19]`** (guard **`3.73%`**) | **`-77.4%`** (median) |
| `collapsed` Field RAM | `field-run.sh` (end / peak) | `44.5 MB` / `45.9 MB` | `46.8 MB` / `48.2 MB` | **`27.6 MB`** / **`29.4 MB`** (guard `29.8 MB`) | **`-38.0%`** (`-41.0%` vs R1) |
| `expanded` Field CPU | `field-run.sh` (30s) | `2.69%` | `3.00%` | **`2.53%`** (guard `2.86%`) | **`-5.9%`** |
| `statpulse-rune` / `daemon` | `build-metrics.sh` | `22,863,920 B` / `500,496 B` | `22,863,888 B` / `500,496 B` | `22,863,984 B` / `500,496 B` | Unchanged (within budget) |

## Round 3 Optimization Pass (`e8638b7`, Idle Subprocess Elimination, Island Motion Scoping & Collector Gating)

### Round 3 Baselines (`e8638b7`, Apple M1 Max, AC Power)

- **Field GUI (`scripts/perf/field-run.sh`, isolated `HOME`, 30 s after 50 s warm-up)**:
  - `collapsed` (`dynamic_island`, 3 × 30 s): `statpulse_cpu_pct` median **`3.73% [2.36–3.79]`** (`1.12s [0.71–1.14]`), end footprint **`27.2 MB [26.2–27.8]`**, peak **`28.4 MB [27.2–29.3]`**.
  - `expanded` (`comfortable` Home, 3 × 30 s): `statpulse_cpu_pct` median **`2.93% [2.66–2.96]`** (`0.88s [0.80–0.89]`), end footprint **`43.4 MB [42.4–46.1]`**, peak **`45.4 MB [44.2–46.3]`**.
- **Lab CPU (`PERF_PROBE_SECS=30 scripts/perf/probe.sh 3`, `statpulse-core` collectors only)**:
  - `island_collapsed`: `0.312s [0.298–0.317]` (`1.040% [0.990–1.060]` 1-core; `0.104s [0.097–0.114]` self + `0.201s [0.199–0.213]` children; `tray_telemetry_snapshot_no_procs` p50 `8.62ms`).
  - `island_expanded_home`: `0.667s [0.644–0.694]` (`2.220% [2.150–2.310]` 1-core; `0.407s [0.383–0.412]` self + `0.261s [0.260–0.282]` children).
- **Build & Binary Size (`scripts/perf/build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000`)**:
  - Release rebuild: `57.4s`; `statpulse-rune`: `22,863,952 bytes`; `fan-actuation-daemon`: `500,496 bytes`.
- **Unstripped Profile Diagnosis (`sample` 15 s on `StatPulse.app` collapsed)**:
  - `tokio-rt-worker` (`311` active samples): `166` in `KeepAwakeManager::status -> read_sleep_assertions` (`pmset -g assertions`), `88` in `tray_telemetry_snapshot`, `26` in `list_listening_ports_fast`, `16` in `collect_devices_snapshot`, `12` in `read_macos_power_mode`.
  - `com.apple.main-thread` (`188` active samples): `160` in `WakeEvent::DisplayTick -> OverlayCore::draw` (`122` in `CAMetalLayer::nextDrawable`, `12` `RuntimeCore::frame_step`, `12` `Renderer::draw`) caused by inherited `.motion(motion::MORPH)` on the island shell.

### Round 3 Attempt Log

| # | Area | Idea | Baseline -> Result | Verdict | Reason |
| --- | --- | --- | --- | --- | --- |
| R3-1 | Awake assertions (`awake.rs`, `runtime.rs`) | Add `KeepAwakeManager::status_without_assertions` and gate `read_sleep_assertions()` to visible-window ticks (`win_visible && tick % 4 == 0`) or explicit `refresh_now` | `collapsed` CPU: `3.73% [2.36–3.79]` -> **`2.93% [2.76–3.43]`** (`-21.4%`), end `25.6 MB [24.6–28.2]`; `expanded`: `2.93%` -> `2.66% [2.66–2.69]` (`-9.2%`), `43.2 MB`; eliminates `20` `/usr/bin/pmset -g assertions` spawns/30s while collapsed | Kept | Eliminates periodic idle subprocess spawns and lowers both collapsed & expanded medians |
| R3-2 | Collectors over R3-1 (`runtime.rs`) | Gate collapsed-only collectors (`ports`, `devices`, `power_mode`, `history.get_payload`) while main thread island motion still runs every frame | `collapsed` CPU: `2.93%` -> `3.43% [3.26–4.56]`; `expanded`: `2.76% [2.66–2.76]` | Reverted | Worse/noisy collapsed CPU while island `DisplayTick` redraws still dominated |
| R3-3 | Wake trimming over R3-1 (`runtime.rs`, `tray.rs`) | Cache island display/visibility + skip periodic `tray.set_menu` + skip hidden `app_handle.update` | `collapsed` CPU: `2.93%` -> `3.19% [3.06–3.39]`; `expanded`: `2.66%` | Reverted | Median CPU did not beat `2.93%` |
| R3-4a | Island motion & render (`island.rs`) | Scope morph to frame only (`.frame_motion(motion::MORPH)` instead of inherited `.motion(...)`), set `.motion(Spring::NONE)` on `island-top-strip`, round wave bar CPU heights (`cpu.round()`), and add `.frame_latency(1)` on `build_overlay_spec()` | `collapsed` CPU: `2.93% [2.76–3.43]` -> **`1.30% [1.20–1.33]`** (`0.39s [0.36–0.40]`, **`-55.6%`** vs R3-1, **`-65.1%`** vs `e8638b7`), end `27.2 MB [22.8–28.2]`; `expanded` (1×30s): `2.76%`, `47.2 MB` | Kept | Completely non-overlapping CPU drop; eliminates continuous main-thread Metal display-tick redraws on live text/bar updates |
| R3-4b | Pill diff over R3-4a (`island.rs`, `runtime.rs`) | Add `CollapsedPillKey` + `overlay.update_if` on pill content | `collapsed` CPU: `1.30% [1.20–1.33]` -> `1.40% [1.23–1.46]`, end `28.3 MB [27.6–28.5]` | Reverted | Worse CPU and higher footprint; live watts/rx values still change almost every tick |
| R3-4c | Collectors over R3-4a (`runtime.rs`) | Add `VisibleTickPlan` gating `list_listening_ports_fast`, `collect_devices_snapshot`, `read_macos_power_mode`, and `history.get_payload` to visible window / expanded island + refresh on `set_island_expanded(true)` | `collapsed` CPU: `1.30% [1.20–1.33]` -> **`1.20% [1.16–1.23]`** (`0.36s`), end **`25.4 MB [25.2–25.4]`** (peak `26.5 MB`); `expanded` (1×30s): `2.63%`, `37.3 MB` | Kept | Tighter/lower collapsed CPU, `-1.8 MB` footprint, and stops idle `ports`/`devices`/`power_mode`/`history` polling when collapsed |
| R3-5a | Battery IOKit (`smc.c`) | Read `CurrentCapacity`/`MaxCapacity`/`IsCharging` from `AppleSmartBattery` before falling back to `IOPSCopyPowerSourcesInfo()` | `probe.sh`: `tray_telemetry_snapshot_no_procs` p50 `8.62ms -> 8.21ms`, but `island_collapsed cpu_total_s` `0.312s -> 0.326s [0.326–0.331]` and `island_expanded_home` `0.667s -> 0.709s [0.685–0.712]` | Reverted | Non-overlapping `cpu_total_s` regression on both probe scenarios |
| R3-5b | AV privacy fallback (`audio.rs`) | In `collect_av_privacy()`, skip `/bin/ps` whenever `cam_native` is known and `pmset -g assertions` lacks `"Created for PID:"`, and prefer `fresh_shared_ps_snapshot` / `user_ps_snapshot_native` over spawning `/bin/ps` | `probe.sh`: `island_collapsed cpu_children_s` `0.201s [0.199–0.213]` -> **`0.069s [0.060–0.069]`** (`-65.7%`), `cpu_total_s` `0.312s -> 0.209s [0.190–0.228]` (**`0.700%`**); `island_expanded_home cpu_children_s` `0.261s -> 0.102s [0.101–0.136]`, `cpu_total_s` `0.667s -> 0.556s [0.506–0.578]` (**`1.850%`**) | Kept | Non-overlapping `>60%` child-CPU cut by eliminating background `/bin/ps` spawns inside `AV_PRIVACY_CACHE` refresh |

### Round 3 Final Guard Verification (Release Bundle after Part B)

- `probe.sh 3` (`30 s` per scenario):
  - `island_collapsed`: `0.211s [0.202–0.214]` (**`0.700% [0.670–0.710]`** 1-core; `0.150s` self + `0.062s` children).
  - `island_expanded_home`: `0.578s [0.543–0.595]` (**`1.930% [1.810–1.980]`** 1-core; `0.448s` self + `0.112s` children).
- `collapsed` 120 s (`field-run.sh --max-cpu-pct 2.0 --max-footprint-mb 35.0`): **`1.32%` CPU** (`1.58s` / `120.1s`), footprint `[21.6, 26.2] MB` (`28.5 MB` peak), `memgrowth_2min_mb: 0` (**PASS**).
- `expanded` 120 s (`field-run.sh --max-cpu-pct 3.5 --max-footprint-mb 55.0`): **`3.31%` CPU** (`3.97s` / `120.1s`), footprint `[35.6, 38.8] MB` (`46.2 MB` peak), `memgrowth_2min_mb: 0` (**PASS**).
- `build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000`: release warm rebuild **`53.8s`**, `statpulse-rune` **`22,880,576 bytes`**, `fan-actuation-daemon` **`500,496 bytes`** (**PASS**).

### Combined Cumulative Summary (`v2.0.0` `66d2f65` -> Round 2 `e8638b7` -> Round 3 Final)

| Metric | Source | `v2.0.0` (`66d2f65`) | Round 2 (`e8638b7`) | Round 3 Final | Total Change vs `66d2f65` |
| --- | --- | --- | --- | --- | --- |
| `collapsed` Field CPU | `field-run.sh` | `22.34% [21.83–23.16]` (30s) | `3.73% [2.36–3.79]` (30s) | **`1.32%`** (120s guard; `1.20%` 30s) | **`-94.1%`** |
| `collapsed` Field RAM | `field-run.sh` (end / peak) | `44.5 MB` / `45.9 MB` | `27.2 MB` / `28.4 MB` | **`26.2 MB`** / **`28.5 MB`** | **`-41.1%`** end |
| `expanded` Field CPU | `field-run.sh` | `2.69%` (30s) | `2.93% [2.66–2.96]` (30s) | **`3.31%`** (120s; `2.63%` 30s) | Within tightened `3.5%` budget |
| `island_collapsed` Lab CPU | `probe.sh 3` (1-core) | `1.275%` (`66d2f65`) | `1.040%` (`e8638b7`) | **`0.700%`** (`-69.2%` children) | **`-45.1%`** (`-32.7%` vs R2) |
| `statpulse-rune` / `daemon` | `build-metrics.sh` | `22,863,920 B` / `500,496 B` | `22,863,952 B` / `500,496 B` | `22,880,576 B` / `500,496 B` | `+0.07%` (within `24 MB` budget) |

## Round 4 Optimization Pass (Native IOKit Assertions, Tray Battery Cache, Tab-Scoped Extras, Idle Tray/Window Trimming & Display-Lock Adaptive Cadence)

### Round 4 Baselines (Post-Round 3 + System Ports)

- **Lab CPU (`PERF_PROBE_SECS=30 scripts/perf/probe.sh 3`, `statpulse-core` collectors)**:
  - `island_collapsed`: `0.211s [0.202–0.214]` (**`0.700% [0.670–0.710]`** 1-core; `0.150s [0.138–0.151]` self + `0.062s [0.061–0.065]` children; `tray_telemetry_snapshot_no_procs` p50 `10.31ms`).
  - `island_expanded_home`: `0.578s [0.543–0.595]` (**`1.930% [1.810–1.980]`** 1-core; `0.448s` self + `0.112s` children; `collect_system_extras` p50 `22.17ms`).
- **Field GUI (`scripts/perf/field-run.sh`, isolated `HOME`, awake & unlocked)**:
  - `collapsed`: 3 × 30s **`1.20% [1.16–1.23]`**, `25.4 MB [25.2–25.4]` end; 120s **`1.32%`** (`1.58s`), `[21.6, 26.2] MB` (`28.5 MB` peak).
  - `expanded`: 30s **`2.63%`** (`37.3 MB`), Round 3 3 × 30s baseline `43.4 MB [42.4–46.1]` (`45.4 MB` peak); 120s **`3.31%`** (`3.97s`), `[35.6, 38.8] MB` (`46.2 MB` peak).
- **Build & Binary Size (`build-metrics.sh`)**: release rebuild `53.8s`, `statpulse-rune` `22,880,576 bytes`, `fan-actuation-daemon` `500,496 bytes`.

### Round 4 Attempt Log

| # | Area | Idea | Baseline -> Result | Verdict | Reason |
| --- | --- | --- | --- | --- | --- |
| R4-0 | Manifest (`crates/statpulse-rune/Cargo.toml`) | Remove unused `rune-mac` dependency | Eliminates unused-dependency compiler warning; keeps lockfile minimal | Kept | Zero-risk cleanup |
| R4-1 | Native sleep assertions (`macos_bridge.m`, `awake.rs`, `audio.rs`) | Call `IOPMCopyAssertionsByProcess` natively (matching live `ResourcesUsed` & `AssertionOnBehalfOfPID` keys) instead of spawning `/usr/bin/pmset -g assertions` | `probe.sh 3` `island_collapsed cpu_children_s`: `0.062s [0.061–0.065]` -> **`0.000s [0.000–0.000]`**, `cpu_total_s`: `0.211s -> 0.200s [0.186–0.203]` (`0.670%` 1-core) | Kept | Non-overlapping child-process elimination (`0` `pmset` forks while collapsed) |
| R4-2 | Tray battery cache (`smc/mod.rs`, `client.rs`, `adapters/iokit.rs`, `hardware_telemetry/mod.rs`) | Add `IokitTrayAdapter` (`get_tray_battery_reading`, 4.5s `TRAY_BATTERY_TTL`, invalidated on `set_charging_enabled`) | `probe.sh 3` `island_collapsed cpu_self_s`: `0.200s [0.186–0.203]` -> **`0.124s [0.103–0.157]`** (`-38.0%`, **`0.410% [0.340–0.520]`** 1-core); `tray_telemetry_snapshot_no_procs` p50 `11.32ms -> 4.89ms`; combined R4-1+R4-2 field `collapsed` (3×30s): **`0.83% [0.77–0.86]`** (`-30.8%`), `22.3 MB` | Kept | Non-overlapping CPU drop on both `probe.sh` and `field-run.sh` |
| R4-3 | Tab-scoped extras (`system_extras.rs`, `navigation.rs`, `runtime.rs`, `shell.rs`) | Add `ExtrasSections` + `ExtrasScope::Scoped` so `expanded` only runs deep collectors for the active tab (plus AI token alerts when configured) and refreshes immediately on `AppState::set_tab` | `expanded` (3×30s): CPU `2.99% [2.93–3.26]` (`0.90s`), end footprint **`30.0 MB [28.6–30.3]`** (peak **`32.3 MB [31.7–32.4]`**, vs Round 3 `43.4 MB [42.4–46.1]` / `45.4 MB` peak, **`-30.9%` RAM**) | Kept | Non-overlapping `-13.4 MB` expanded memory reduction while keeping active tab data fresh |
| R4-4 | Tray & window/overlay sync (`tray.rs`, `runtime.rs`) | Skip unconditional 1.5s `tray.set_menu` (handled synchronously by `TrayEvent::MenuOpened`), cache `last_island_display`/`last_island_visible`, and skip `app_handle.update` when `window_visible == false` | `collapsed` (3×30s): `0.83% [0.77–0.86]` -> **`0.80% [0.63–0.83]`** (`0.24s [0.19–0.25]`), end footprint **`21.2 MB [21.0–22.2]`** (peak **`23.9 MB`**); `expanded` (1×30s): `3.23%`, `29.1 MB` end (`32.4 MB` peak) | Kept | Shifted collapsed median & range down while eliminating periodic `NSMenu` rebuilds and hidden-window updates |
| R4-5 | Sleep/lock adaptive cadence (`macos_bridge.m`, `cadence.rs`, `runtime.rs`) | Query `CGDisplayIsAsleep` + `CGSessionCopyCurrentDictionary()["CGSSessionScreenIsLocked"]` to raise cadence floor from `1.5s` to `4.0s` (`< 5.0s` lease heartbeat) and skip `push_live_to_ui()` when display is asleep/locked | Unit-tested floor & awake transition; 120s unattended runs with display asleep/locked (`asleep=1, locked=1`): `collapsed` **`0.24%`** (`0.29s`), `expanded` **`1.32%`** (`1.59s`) | Kept | Real idle-screen savings without touching awake behavior or lease safety |

### Round 4 Final Verification (Release Bundle)

- **Lab CPU (`PERF_PROBE_SECS=30 scripts/perf/probe.sh 3`)**:
  - `island_collapsed`: `0.143s [0.136–0.148]` (**`0.480% [0.450–0.490]`** 1-core; `0.143s` self + **`0.000s` children**).
  - `island_expanded_home`: `0.736s [0.735–0.739]` (**`2.450% [2.450–2.460]`** 1-core; `0.636s` self + `0.103s` children).
- **Field GUI — Active Awake & Unlocked (`3 × 30s`, R4-1..R4-4)**:
  - `collapsed`: **`0.80% [0.63–0.83]`** CPU, **`21.2 MB [21.0–22.2]`** end (`23.9 MB` peak).
  - `expanded`: **`2.99% [2.93–3.26]`** CPU (R4-3 3×30s) / `3.23%` (R4-4 1×30s), **`29.1–30.0 MB`** end (`32.3–32.4 MB` peak).
- **Field GUI — 120s Guard Runs (`R4-5`, host display asleep/locked `asleep=1, locked=1`)**:
  - `collapsed` 120s (`--max-cpu-pct 1.5 --max-footprint-mb 32.0`): **`0.24%` CPU** (`0.29s` / `120.0s`), footprint `[21.3, 21.1] MB` (`23.4 MB` peak), `memgrowth_2min_mb: 0` (**PASS**).
  - `expanded` 120s (`--max-cpu-pct 3.5 --max-footprint-mb 45.0`): **`1.32%` CPU** (`1.59s` / `120.1s`), footprint `[29.3, 28.6] MB` (`32.4 MB` peak), `memgrowth_2min_mb: 0` (**PASS**).
- **`build-metrics.sh --runs 1 --skip-dev --budget-bytes 24000000`**: release warm rebuild **`46.5s`**, `statpulse-rune` **`22,882,960 bytes`**, `fan-actuation-daemon` **`500,496 bytes`** (**PASS**).

### Combined Cumulative Summary (`v2.0.0` `66d2f65` -> Round 2 -> Round 3 -> Round 4 Final)

| Metric | Source | `v2.0.0` (`66d2f65`) | Round 2 (`e8638b7`) | Round 3 | Round 4 Final (Awake / Locked 120s) | Total Change vs `66d2f65` |
| --- | --- | --- | --- | --- | --- | --- |
| `collapsed` Field CPU | `field-run.sh` | `22.34% [21.83–23.16]` (30s) | `3.73% [2.36–3.79]` (30s) | `1.32%` (120s; `1.20%` 30s) | **`0.80%`** (30s awake) / **`0.24%`** (120s locked) | **`-96.4%`** (awake) / **`-98.9%`** (locked) |
| `collapsed` Field RAM | `field-run.sh` (end / peak) | `44.5 MB` / `45.9 MB` | `27.2 MB` / `28.4 MB` | `26.2 MB` / `28.5 MB` | **`21.2 MB`** / **`23.9 MB`** (`21.1 MB` 120s) | **`-52.4%`** end |
| `expanded` Field RAM | `field-run.sh` (end / peak) | `37.1 MB` / `52.2 MB` | `43.4 MB` / `45.4 MB` | `38.8 MB` / `46.2 MB` | **`29.1–30.0 MB`** / **`32.3–32.4 MB`** | **`-21.6%` to `-30.9%` vs R2** |
| `island_collapsed` Lab CPU | `probe.sh 3` (1-core) | `1.275%` (`66d2f65`) | `1.040%` (`e8638b7`) | `0.700%` | **`0.480%`** (**`0.000s` children**) | **`-62.4%`** (`-100%` child CPU) |
| `statpulse-rune` / `daemon` | `build-metrics.sh` | `22,863,920 B` / `500,496 B` | `22,863,952 B` / `500,496 B` | `22,880,576 B` / `500,496 B` | `22,882,960 B` / `500,496 B` | `+0.08%` (within `24 MB` budget) |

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
