use crate::hardware_telemetry::contract::{Availability, ProcessReading};
use crate::proc_info::{canonical_process_name_str, round1};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(3);
const MAX_TOP_PROCESSES: usize = 24;

type ProcessCacheEntry = Option<(Instant, bool, Availability<Vec<ProcessReading>>)>;
type RusagePrevMap = HashMap<u32, (Instant, u64, u64)>;
#[cfg(any(test, target_os = "macos"))]
type CpuPrevMap = HashMap<u32, (Instant, u64)>;

static PROCESS_CACHE: OnceLock<Mutex<ProcessCacheEntry>> = OnceLock::new();
static RUSAGE_PREV: OnceLock<Mutex<RusagePrevMap>> = OnceLock::new();
#[cfg(target_os = "macos")]
static CPU_PREV: OnceLock<Mutex<CpuPrevMap>> = OnceLock::new();

pub struct ProcessAdapter;

pub struct ProcessLightAdapter;

fn cached_entry_satisfies(
    entry: &ProcessCacheEntry,
    include_rusage: bool,
) -> Option<Availability<Vec<ProcessReading>>> {
    let (captured_at, has_rusage, cached) = entry.as_ref()?;
    (captured_at.elapsed() < CACHE_TTL && (!include_rusage || *has_rusage)).then(|| cached.clone())
}

impl ProcessAdapter {
    pub fn top_processes() -> Availability<Vec<ProcessReading>> {
        Self::top_processes_scoped(true)
    }

    pub fn top_processes_scoped(include_rusage: bool) -> Availability<Vec<ProcessReading>> {
        let cache = PROCESS_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock() {
            if let Some(cached) = cached_entry_satisfies(&guard, include_rusage) {
                return cached;
            }
        }

        let fresh = read_top_processes(include_rusage);
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((Instant::now(), include_rusage, fresh.clone()));
        }
        fresh
    }

    pub fn cached_top_processes() -> Availability<Vec<ProcessReading>> {
        if let Some(cache) = PROCESS_CACHE.get() {
            if let Ok(guard) = cache.lock() {
                if let Some((captured_at, _, cached)) = guard.as_ref() {
                    if captured_at.elapsed() < CACHE_TTL {
                        return cached.clone();
                    }
                }
            }
        }
        Availability::NotPresent
    }
}

#[cfg(any(test, target_os = "macos"))]
fn compute_cpu_percent_delta(
    prev_map: &CpuPrevMap,
    next_prev: &mut CpuPrevMap,
    pid: u32,
    total_cpu_ns: u64,
    now: Instant,
) -> f64 {
    let pcpu = match prev_map.get(&pid) {
        Some(&(prev_at, prev_ns)) => {
            let wall_ns = now.duration_since(prev_at).as_nanos() as f64;
            if wall_ns > 0.0 && total_cpu_ns >= prev_ns {
                ((total_cpu_ns - prev_ns) as f64 / wall_ns) * 100.0
            } else {
                0.0
            }
        }
        None => 0.0,
    };
    next_prev.insert(pid, (now, total_cpu_ns));
    pcpu
}

#[cfg(target_os = "macos")]
fn read_native_top_processes(include_rusage: bool) -> Availability<Vec<ProcessReading>> {
    let Some(samples) = crate::proc_info::shared_uid_process_samples() else {
        return Availability::Unavailable {
            reason: "Failed to inspect processes with libproc".into(),
        };
    };

    let now = Instant::now();
    let prev_lock = CPU_PREV.get_or_init(|| Mutex::new(HashMap::new()));
    let mut prev_guard = prev_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut next_prev = HashMap::with_capacity(samples.len());

    let grouped = collect_grouped_apps(samples.iter().map(|s| {
        let pcpu =
            compute_cpu_percent_delta(&prev_guard, &mut next_prev, s.pid, s.total_cpu_ns, now);
        ProcessSample {
            pid: s.pid,
            is_paused: s.is_stopped,
            pcpu,
            rss_kb: s.rss_kb,
            comm: &s.comm,
        }
    }));
    *prev_guard = next_prev;
    drop(prev_guard);

    let mut readings = select_top_multi(&grouped, MAX_TOP_PROCESSES);
    if include_rusage {
        enrich_processes_with_rusage(&grouped, &mut readings);
    }
    Availability::Available { value: readings }
}

fn read_top_processes(include_rusage: bool) -> Availability<Vec<ProcessReading>> {
    #[cfg(target_os = "macos")]
    {
        read_native_top_processes(include_rusage)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = include_rusage;
        read_ps_top_processes()
    }
}

#[cfg(any(test, not(target_os = "macos")))]
fn read_ps_top_processes() -> Availability<Vec<ProcessReading>> {
    match crate::proc_info::shared_ps_snapshot() {
        Some(raw) => {
            let norm = normalize_shared_ps(&raw);
            let grouped = collect_grouped_apps(norm.lines().filter_map(parse_ps_line));
            let mut readings = select_top_multi(&grouped, MAX_TOP_PROCESSES);
            enrich_processes_with_rusage(&grouped, &mut readings);
            Availability::Available { value: readings }
        }
        None => Availability::Unavailable {
            reason: "Failed to inspect processes with ps".into(),
        },
    }
}

/// Rewrites the shared `pid ppid state etime pcpu rss comm` table into the
/// `pid state pcpu rss comm` rows `aggregate_ps_output` consumes.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn normalize_shared_ps(raw: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(raw.len() / 2);
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut head = [""; 6];
        let mut complete = true;
        for slot in head.iter_mut() {
            match rest.find(char::is_whitespace) {
                Some(idx) => {
                    *slot = &rest[..idx];
                    rest = rest[idx..].trim_start();
                }
                None => {
                    complete = false;
                    break;
                }
            }
        }
        if !complete || rest.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "{} {} {} {} {}",
            head[0], head[2], head[4], head[5], rest
        );
    }
    out
}

struct ProcessSample<'a> {
    pid: u32,
    is_paused: bool,
    pcpu: f64,
    rss_kb: u64,
    comm: &'a str,
}

fn parse_ps_line(line: &str) -> Option<ProcessSample<'_>> {
    let s = line.trim();
    if s.is_empty() {
        return None;
    }
    let idx1 = s.find(char::is_whitespace)?;
    let pid: u32 = s[..idx1].parse().ok()?;
    let rest1 = s[idx1..].trim_start();
    let idx2 = rest1.find(char::is_whitespace)?;
    let tok2 = &rest1[..idx2];
    let (is_paused, rest_after_state) = if let Ok(_cpu) = tok2.parse::<f64>() {
        (false, rest1)
    } else {
        let paused = tok2.starts_with('T');
        (paused, rest1[idx2..].trim_start())
    };
    let idx_cpu = rest_after_state.find(char::is_whitespace)?;
    let pcpu: f64 = rest_after_state[..idx_cpu].parse().ok()?;
    if !pcpu.is_finite() {
        return None;
    }
    let rest2 = rest_after_state[idx_cpu..].trim_start();
    let idx3 = rest2.find(char::is_whitespace)?;
    let rss_kb: u64 = rest2[..idx3].parse().ok()?;
    let comm = rest2[idx3..].trim();
    if comm.is_empty() {
        return None;
    }
    Some(ProcessSample {
        pid,
        is_paused,
        pcpu,
        rss_kb,
        comm,
    })
}

#[derive(Default)]
struct AppAccumulator {
    cpu_sum: f64,
    rss_kb_sum: u64,
    process_count: u32,
    paused_count: u32,
    best_cpu_for_pid: f64,
    primary_pid: u32,
    pids: Vec<(u32, f64, u64)>,
}

fn collect_grouped_apps<'a>(
    samples: impl Iterator<Item = ProcessSample<'a>>,
) -> BTreeMap<String, AppAccumulator> {
    let mut grouped: BTreeMap<String, AppAccumulator> = BTreeMap::new();

    for sample in samples {
        let name = canonical_process_name_str(sample.comm);
        if name.is_empty() || name == "ps" {
            continue;
        }
        let entry = grouped
            .entry(name.to_string())
            .or_insert_with(|| AppAccumulator {
                best_cpu_for_pid: -1.0,
                ..Default::default()
            });
        entry.cpu_sum += sample.pcpu;
        entry.rss_kb_sum = entry.rss_kb_sum.saturating_add(sample.rss_kb);
        entry.process_count = entry.process_count.saturating_add(1);
        if sample.is_paused {
            entry.paused_count = entry.paused_count.saturating_add(1);
        }
        if sample.pid > 0 {
            entry.pids.push((sample.pid, sample.pcpu, sample.rss_kb));
            if sample.pcpu >= entry.best_cpu_for_pid {
                entry.best_cpu_for_pid = sample.pcpu;
                entry.primary_pid = sample.pid;
            }
        }
    }

    for acc in grouped.values_mut() {
        if acc.pids.len() > 12 {
            acc.pids.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| a.0.cmp(&b.0))
            });
        }
    }

    grouped
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn aggregate_ps_output(raw: &str, max_items: usize) -> Vec<ProcessReading> {
    let grouped = collect_grouped_apps(raw.lines().filter_map(parse_ps_line));

    let mut readings: Vec<ProcessReading> = grouped
        .into_iter()
        .filter_map(|(name, acc)| {
            let cpu_percent = round1(acc.cpu_sum);
            let is_paused = acc.paused_count > 0 && acc.paused_count == acc.process_count;
            if cpu_percent < 0.1 && !is_paused {
                return None;
            }
            let memory_mb = round1(acc.rss_kb_sum as f64 / 1024.0);
            Some(ProcessReading {
                name,
                cpu_percent,
                memory_mb,
                process_count: acc.process_count,
                primary_pid: acc.primary_pid,
                is_paused,
                energy_mw: None,
                disk_io_bps: 0.0,
                phys_footprint_mb: None,
            })
        })
        .collect();

    readings.sort_by(|left, right| {
        right
            .cpu_percent
            .total_cmp(&left.cpu_percent)
            .then_with(|| right.memory_mb.total_cmp(&left.memory_mb))
            .then_with(|| left.name.cmp(&right.name))
    });
    readings.truncate(max_items);
    readings
}

/// Keeps the deduplicated union of top CPU and top RAM consumers (so memory-heavy
/// idle processes like Docker/Ollama/Chrome never disappear under MEM sorting).
fn select_top_multi(
    grouped: &BTreeMap<String, AppAccumulator>,
    max_items: usize,
) -> Vec<ProcessReading> {
    let mut all: Vec<ProcessReading> = grouped
        .iter()
        .filter_map(|(name, acc)| {
            let cpu_percent = round1(acc.cpu_sum);
            let memory_mb = round1(acc.rss_kb_sum as f64 / 1024.0);
            let is_paused = acc.paused_count > 0 && acc.paused_count == acc.process_count;
            if cpu_percent < 0.1 && memory_mb < 32.0 && !is_paused {
                return None;
            }
            Some(ProcessReading {
                name: name.clone(),
                cpu_percent,
                memory_mb,
                process_count: acc.process_count,
                primary_pid: acc.primary_pid,
                is_paused,
                energy_mw: None,
                disk_io_bps: 0.0,
                phys_footprint_mb: None,
            })
        })
        .collect();

    all.sort_by(|a, b| {
        b.cpu_percent
            .total_cmp(&a.cpu_percent)
            .then_with(|| b.memory_mb.total_cmp(&a.memory_mb))
    });
    let mut picked: Vec<ProcessReading> = Vec::with_capacity(max_items);
    let mut seen: HashSet<String> = HashSet::new();
    for item in all.iter().take(12) {
        if seen.insert(item.name.clone()) {
            picked.push(item.clone());
        }
    }

    all.sort_by(|a, b| {
        b.memory_mb
            .total_cmp(&a.memory_mb)
            .then_with(|| b.cpu_percent.total_cmp(&a.cpu_percent))
    });
    for item in all.iter().take(12) {
        if picked.len() >= max_items {
            break;
        }
        if seen.insert(item.name.clone()) {
            picked.push(item.clone());
        }
    }

    for item in all {
        if picked.len() >= max_items {
            break;
        }
        if seen.insert(item.name.clone()) {
            picked.push(item);
        }
    }

    picked.sort_by(|a, b| {
        b.cpu_percent
            .total_cmp(&a.cpu_percent)
            .then_with(|| b.memory_mb.total_cmp(&a.memory_mb))
            .then_with(|| a.name.cmp(&b.name))
    });
    picked
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn aggregate_ps_output_multi(raw: &str, max_items: usize) -> Vec<ProcessReading> {
    let grouped = collect_grouped_apps(raw.lines().filter_map(parse_ps_line));
    select_top_multi(&grouped, max_items)
}

pub(crate) fn compute_rusage_deltas(
    prev_map: &mut RusagePrevMap,
    samples: &[(u32, u64, u64)],
    now: Instant,
) -> HashMap<u32, (Option<f64>, f64)> {
    let active: HashSet<u32> = samples.iter().map(|(pid, _, _)| *pid).collect();
    prev_map.retain(|pid, _| active.contains(pid));
    let mut out = HashMap::new();
    for &(pid, energy_nj, disk_bytes) in samples {
        if let Some(&(prev_ts, prev_e, prev_d)) = prev_map.get(&pid) {
            let dt = now.duration_since(prev_ts).as_secs_f64();
            if dt >= 0.2 {
                let mw = round1((energy_nj.saturating_sub(prev_e) as f64 / 1_000_000.0) / dt);
                let disk_bps = (disk_bytes.saturating_sub(prev_d) as f64 / dt).round();
                out.insert(pid, (Some(mw), disk_bps));
            }
        }
        prev_map.insert(pid, (now, energy_nj, disk_bytes));
    }
    out
}

fn enrich_processes_with_rusage(
    grouped: &BTreeMap<String, AppAccumulator>,
    readings: &mut [ProcessReading],
) {
    if readings.is_empty() {
        return;
    }
    let mut rusage_samples: Vec<(u32, u64, u64)> = Vec::new();
    let mut rusage_by_pid: HashMap<u32, crate::macos_bridge::NativeProcRusage> = HashMap::new();

    for reading in readings.iter() {
        if let Some(acc) = grouped.get(&reading.name) {
            for &(pid, _, _) in acc.pids.iter().take(12) {
                if let Some(ru) = crate::macos_bridge::read_proc_rusage(pid) {
                    rusage_samples.push((
                        pid,
                        ru.billed_energy_nj,
                        ru.disk_read_bytes.saturating_add(ru.disk_write_bytes),
                    ));
                    rusage_by_pid.insert(pid, ru);
                }
            }
        }
    }

    let deltas = {
        let lock = RUSAGE_PREV.get_or_init(|| Mutex::new(HashMap::new()));
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        compute_rusage_deltas(&mut guard, &rusage_samples, Instant::now())
    };

    for reading in readings.iter_mut() {
        let Some(acc) = grouped.get(&reading.name) else {
            continue;
        };
        let mut footprint_bytes = 0_u64;
        let mut has_footprint = false;
        let mut energy_sum = 0.0_f64;
        let mut has_energy = false;
        let mut disk_sum = 0.0_f64;

        for &(pid, _, _) in acc.pids.iter().take(12) {
            if let Some(ru) = rusage_by_pid.get(&pid) {
                if ru.phys_footprint_bytes > 0 {
                    footprint_bytes = footprint_bytes.saturating_add(ru.phys_footprint_bytes);
                    has_footprint = true;
                }
            }
            if let Some(&(mw_opt, disk_bps)) = deltas.get(&pid) {
                if let Some(mw) = mw_opt {
                    energy_sum += mw;
                    has_energy = true;
                }
                disk_sum += disk_bps;
            }
        }

        if has_footprint {
            let mb = round1(footprint_bytes as f64 / (1024.0 * 1024.0));
            reading.phys_footprint_mb = Some(mb);
            reading.memory_mb = mb;
        }
        if has_energy {
            reading.energy_mw = Some(round1(energy_sum));
        }
        reading.disk_io_bps = disk_sum.round();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc_info::canonical_process_name;

    #[test]
    fn canonical_name_rolls_up_app_bundles_and_strips_paths() {
        assert_eq!(
            canonical_process_name(
                "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer)"
            ),
            "Google Chrome"
        );
        assert_eq!(
            canonical_process_name("/Applications/Cursor.app/Contents/MacOS/Cursor"),
            "Cursor"
        );
        assert_eq!(canonical_process_name("/usr/local/bin/node"), "node");
        assert_eq!(canonical_process_name("-zsh"), "zsh");
    }

    #[test]
    fn aggregates_helper_processes_and_sorts_top_culprits() {
        let sample = "\
 1001  14.2  524288 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome
 1002  18.5  262144 /Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)
 2001  28.44 1048576 /Applications/Cursor.app/Contents/MacOS/Cursor
 3001   0.0   10240 /bin/ps
 3002   0.04  51200 /usr/sbin/syslogd
 3003   6.1  131072 /opt/homebrew/bin/rustc
";
        let top = aggregate_ps_output(sample, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(
            top[0],
            ProcessReading {
                name: "Google Chrome".into(),
                cpu_percent: 32.7,
                memory_mb: 768.0,
                process_count: 2,
                primary_pid: 1002,
                is_paused: false,
                energy_mw: None,
                disk_io_bps: 0.0,
                phys_footprint_mb: None,
            }
        );
        assert_eq!(
            top[1],
            ProcessReading {
                name: "Cursor".into(),
                cpu_percent: 28.4,
                memory_mb: 1024.0,
                process_count: 1,
                primary_pid: 2001,
                is_paused: false,
                energy_mw: None,
                disk_io_bps: 0.0,
                phys_footprint_mb: None,
            }
        );
    }

    #[test]
    fn shared_ps_table_normalizes_into_aggregate_rows() {
        let shared = "\
 4001     1 T     05:11   0.0  262144 /Applications/Safari.app/Contents/MacOS/Safari
 4002     1 S   1-02:03:04 12.0  131072 /usr/local/bin/node
";
        let top = aggregate_ps_output(&normalize_shared_ps(shared), 8);
        assert_eq!(top.len(), 2);
        let safari = top.iter().find(|p| p.name == "Safari").unwrap();
        assert!(safari.is_paused);
        assert_eq!(safari.memory_mb, 256.0);
        let node = top.iter().find(|p| p.name == "node").unwrap();
        assert!(!node.is_paused);
        assert_eq!(node.cpu_percent, 12.0);
    }

    #[test]
    fn parses_stopped_process_state_as_paused() {
        let sample = "\
 4001  T   0.0  262144 /Applications/Safari.app/Contents/MacOS/Safari
 4002  S  12.0  131072 /usr/local/bin/node
";
        let top = aggregate_ps_output(sample, 8);
        assert_eq!(top.len(), 2);
        let safari = top.iter().find(|p| p.name == "Safari").unwrap();
        assert!(safari.is_paused);
        let node = top.iter().find(|p| p.name == "node").unwrap();
        assert!(!node.is_paused);
    }

    #[test]
    fn retains_zero_cpu_memory_hog_and_computes_rusage_deltas() {
        let mut lines = String::new();
        for i in 0..14 {
            let pid = 100 + i;
            let cpu = 20.0 - f64::from(i);
            lines.push_str(&format!("{pid} S {cpu:.1} 10240 /usr/bin/app{i}\n"));
        }
        // Heavy idle RAM process (8 GB RSS, 0.0% CPU)
        lines.push_str("999 S 0.0 8388608 /Applications/Ollama.app/Contents/MacOS/Ollama\n");
        let list = aggregate_ps_output_multi(&lines, 24);
        assert!(list.iter().any(|p| p.name == "Ollama"));

        let mut prev = HashMap::new();
        let t0 = Instant::now();
        assert!(compute_rusage_deltas(&mut prev, &[(999, 1_000_000_000, 4096)], t0).is_empty());
        let t1 = t0 + Duration::from_secs(2);
        let deltas = compute_rusage_deltas(&mut prev, &[(999, 3_000_000_000, 4096 + 20480)], t1);
        let (mw, disk) = deltas.get(&999).copied().unwrap();
        assert_eq!(mw, Some(1000.0)); // 2000 mJ over 2s = 1000 mW
        assert_eq!(disk, 10240.0); // 20480 bytes over 2s = 10240 B/s
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn computes_cpu_percent_deltas_and_handles_counter_reset() {
        let mut prev = CpuPrevMap::new();
        let mut next = CpuPrevMap::new();
        let t0 = Instant::now();
        assert_eq!(
            compute_cpu_percent_delta(&prev, &mut next, 42, 1_000_000_000, t0),
            0.0
        );
        prev = next;
        let mut next2 = CpuPrevMap::new();
        let t1 = t0 + Duration::from_secs(2);
        let pct = compute_cpu_percent_delta(&prev, &mut next2, 42, 2_000_000_000, t1);
        assert!((pct - 50.0).abs() < 0.001, "expected ~50%, got {pct}");
        // Counter rollback / PID reuse with lower CPU ns must clamp to 0.0.
        assert_eq!(
            compute_cpu_percent_delta(&prev, &mut next2, 42, 500_000_000, t1),
            0.0
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_process_sampler_returns_available_readings() {
        match read_native_top_processes(false) {
            Availability::Available { value } => {
                assert!(!value.is_empty(), "expected non-empty process list");
            }
            other => panic!("expected Available, got {other:?}"),
        }
    }

    #[test]
    fn process_cache_upgrades_from_light_to_rusage_and_reuses_rusage_for_light() {
        let light_entry: ProcessCacheEntry = Some((
            Instant::now(),
            false,
            Availability::Available { value: Vec::new() },
        ));
        assert!(cached_entry_satisfies(&light_entry, false).is_some());
        assert!(cached_entry_satisfies(&light_entry, true).is_none());

        let full_entry: ProcessCacheEntry = Some((
            Instant::now(),
            true,
            Availability::Available { value: Vec::new() },
        ));
        assert!(cached_entry_satisfies(&full_entry, false).is_some());
        assert!(cached_entry_satisfies(&full_entry, true).is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "live host process timing diagnostic"]
    fn live_host_native_processes_timing() {
        let mut native_ms = Vec::new();
        for _ in 0..10 {
            let t = Instant::now();
            let _ = read_native_top_processes(false);
            native_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let mut ps_ms = Vec::new();
        for _ in 0..5 {
            let t = Instant::now();
            let _ = read_ps_top_processes();
            ps_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        native_ms.sort_by(f64::total_cmp);
        ps_ms.sort_by(f64::total_cmp);
        println!(
            "native_procs p50={:.2}ms (n=10) vs ps p50={:.2}ms (n=5)",
            native_ms[native_ms.len() / 2],
            ps_ms[ps_ms.len() / 2]
        );
    }
}
