use crate::hardware_telemetry::contract::{Availability, ProcessReading};
use crate::proc_info::{canonical_process_name, round1};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(3);
const MAX_TOP_PROCESSES: usize = 24;

type ProcessCacheEntry = Option<(Instant, Availability<Vec<ProcessReading>>)>;
type RusagePrevMap = HashMap<u32, (Instant, u64, u64)>;

static PROCESS_CACHE: OnceLock<Mutex<ProcessCacheEntry>> = OnceLock::new();
static RUSAGE_PREV: OnceLock<Mutex<RusagePrevMap>> = OnceLock::new();

pub struct ProcessAdapter;

impl ProcessAdapter {
    pub fn top_processes() -> Availability<Vec<ProcessReading>> {
        let cache = PROCESS_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock() {
            if let Some((captured_at, cached)) = guard.as_ref() {
                if captured_at.elapsed() < CACHE_TTL {
                    return cached.clone();
                }
            }
        }

        let fresh = read_ps_top_processes();
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((Instant::now(), fresh.clone()));
        }
        fresh
    }

    pub fn cached_top_processes() -> Availability<Vec<ProcessReading>> {
        if let Some(cache) = PROCESS_CACHE.get() {
            if let Ok(guard) = cache.lock() {
                if let Some((captured_at, cached)) = guard.as_ref() {
                    if captured_at.elapsed() < CACHE_TTL {
                        return cached.clone();
                    }
                }
            }
        }
        Availability::NotPresent
    }
}

fn read_ps_top_processes() -> Availability<Vec<ProcessReading>> {
    match crate::proc_info::shared_ps_snapshot() {
        Some(raw) => {
            let norm = normalize_shared_ps(&raw);
            let mut readings = aggregate_ps_output_multi(&norm, MAX_TOP_PROCESSES);
            enrich_processes_with_rusage(&norm, &mut readings);
            Availability::Available { value: readings }
        }
        None => Availability::Unavailable {
            reason: "Failed to inspect processes with ps".into(),
        },
    }
}

/// Rewrites the shared `pid ppid state etime pcpu rss comm` table into the
/// `pid state pcpu rss comm` rows `aggregate_ps_output` consumes.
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

fn parse_ps_line(line: &str) -> Option<(u32, bool, f64, u64, &str)> {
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
    Some((pid, is_paused, pcpu, rss_kb, comm))
}

#[derive(Default)]
struct AppAccumulator {
    cpu_sum: f64,
    rss_kb_sum: u64,
    process_count: u32,
    paused_count: u32,
    best_cpu_for_pid: f64,
    primary_pid: u32,
    pids: Vec<u32>,
}

fn collect_grouped_apps(raw: &str) -> BTreeMap<String, AppAccumulator> {
    let mut grouped: BTreeMap<String, AppAccumulator> = BTreeMap::new();

    for line in raw.lines() {
        let Some((pid, is_paused, pcpu, rss_kb, comm)) = parse_ps_line(line) else {
            continue;
        };
        let name = canonical_process_name(comm);
        if name.is_empty() || name == "ps" {
            continue;
        }
        let entry = grouped.entry(name).or_insert_with(|| AppAccumulator {
            best_cpu_for_pid: -1.0,
            ..Default::default()
        });
        entry.cpu_sum += pcpu;
        entry.rss_kb_sum = entry.rss_kb_sum.saturating_add(rss_kb);
        entry.process_count = entry.process_count.saturating_add(1);
        if is_paused {
            entry.paused_count = entry.paused_count.saturating_add(1);
        }
        if pid > 0 {
            entry.pids.push(pid);
            if pcpu >= entry.best_cpu_for_pid {
                entry.best_cpu_for_pid = pcpu;
                entry.primary_pid = pid;
            }
        }
    }

    grouped
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn aggregate_ps_output(raw: &str, max_items: usize) -> Vec<ProcessReading> {
    let grouped = collect_grouped_apps(raw);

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
pub fn aggregate_ps_output_multi(raw: &str, max_items: usize) -> Vec<ProcessReading> {
    let grouped = collect_grouped_apps(raw);

    let mut all: Vec<ProcessReading> = grouped
        .into_iter()
        .filter_map(|(name, acc)| {
            let cpu_percent = round1(acc.cpu_sum);
            let memory_mb = round1(acc.rss_kb_sum as f64 / 1024.0);
            let is_paused = acc.paused_count > 0 && acc.paused_count == acc.process_count;
            if cpu_percent < 0.1 && memory_mb < 32.0 && !is_paused {
                return None;
            }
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

fn enrich_processes_with_rusage(norm_ps: &str, readings: &mut [ProcessReading]) {
    if readings.is_empty() {
        return;
    }
    let grouped = collect_grouped_apps(norm_ps);
    let mut rusage_samples: Vec<(u32, u64, u64)> = Vec::new();
    let mut rusage_by_pid: HashMap<u32, crate::macos_bridge::NativeProcRusage> = HashMap::new();

    for reading in readings.iter() {
        if let Some(acc) = grouped.get(&reading.name) {
            for &pid in acc.pids.iter().take(12) {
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

        for &pid in acc.pids.iter().take(12) {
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
}
