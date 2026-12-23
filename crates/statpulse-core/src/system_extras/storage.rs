use super::cache_cleanup;
use super::{cmd_stdout, cmd_stdout_within, SwrCache};
use crate::application_preferences::contract::default_workspace_roots;
use crate::proc_info::{find_cli_binary, round1};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DiskMetrics {
    pub total_gb: f64,
    pub used_gb: f64,
    pub free_gb: f64,
    pub used_percent: u8,
    #[serde(default)]
    pub apfs_snapshots_count: u32,
    #[serde(default)]
    pub strict_free_gb: f64,
    #[serde(default)]
    pub purgeable_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RebuildableCacheItem {
    pub id: String,
    pub label: String,
    pub path: String,
    pub size_mb: f64,
    #[serde(default)]
    pub age_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiskBenchmarkResult {
    pub write_mb_per_sec: f64,
    pub read_mb_per_sec: f64,
    pub test_size_mb: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SsdHealthMetrics {
    pub smart_status: String,
    pub wear_used_percent: Option<u8>,
    pub data_written_tb: Option<f64>,
    pub device_model: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HomebrewOutdatedInfo {
    pub count: u32,
    pub packages: Vec<String>,
}

static SSD_HEALTH_CACHE: SwrCache<SsdHealthMetrics> = SwrCache::new();
static HOMEBREW_OUTDATED_CACHE: SwrCache<HomebrewOutdatedInfo> = SwrCache::new();

static CACHE_SCAN_CACHE: SwrCache<Vec<RebuildableCacheItem>> = SwrCache::new();

static APFS_SNAPSHOT_CACHE: SwrCache<u32> = SwrCache::new();
static PURGEABLE_BYTES_CACHE: SwrCache<u64> = SwrCache::new();

static WORKSPACE_ROOTS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

pub fn set_workspace_roots(roots: Vec<String>) {
    let lock = WORKSPACE_ROOTS.get_or_init(|| Mutex::new(default_workspace_roots()));
    if replace_workspace_roots(lock, &CACHE_SCAN_CACHE, roots) {
        super::EXTRAS_CACHE.invalidate();
    }
}

/// Returns whether the roots changed.
fn replace_workspace_roots(
    current: &Mutex<Vec<String>>,
    scan_cache: &'static SwrCache<Vec<RebuildableCacheItem>>,
    roots: Vec<String>,
) -> bool {
    let roots = if roots.is_empty() {
        default_workspace_roots()
    } else {
        roots
    };
    // Every preference save lands here; only new roots make the scan stale.
    if let Ok(mut guard) = current.lock() {
        if *guard == roots {
            return false;
        }
        *guard = roots;
    }
    scan_cache.clear();
    true
}

pub(super) fn current_workspace_roots() -> Vec<String> {
    WORKSPACE_ROOTS
        .get_or_init(|| Mutex::new(default_workspace_roots()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| default_workspace_roots())
}

pub fn parse_df_root(df_raw: &str) -> DiskMetrics {
    for line in df_raw.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 4 {
            let total_kb = cols[1].parse::<u64>().unwrap_or(0);
            let avail_kb = cols[3].parse::<u64>().unwrap_or(0);
            let gb_denom = 1_000_000.0; // macOS displays decimal GB for storage
            let total_gb = round1((total_kb as f64 * 1.024) / gb_denom);
            let free_gb = round1((avail_kb as f64 * 1.024) / gb_denom);
            let used_gb = round1((total_gb - free_gb).max(0.0));
            let used_percent = if total_gb > 0.0 {
                ((used_gb / total_gb) * 100.0).round().clamp(0.0, 100.0) as u8
            } else {
                0
            };
            return DiskMetrics {
                total_gb,
                used_gb,
                free_gb,
                used_percent,
                apfs_snapshots_count: 0,
                strict_free_gb: free_gb,
                purgeable_gb: 0.0,
            };
        }
    }
    DiskMetrics {
        total_gb: 0.0,
        used_gb: 0.0,
        free_gb: 0.0,
        used_percent: 0,
        apfs_snapshots_count: 0,
        strict_free_gb: 0.0,
        purgeable_gb: 0.0,
    }
}

pub fn build_apfs_disk_metrics(
    total_bytes: u64,
    important_avail_bytes: u64,
    strict_avail_bytes: u64,
) -> DiskMetrics {
    let gb_denom = 1_000_000_000.0; // macOS displays decimal GB for storage
    let total_gb = round1(total_bytes as f64 / gb_denom);
    let free_gb = round1(important_avail_bytes as f64 / gb_denom).min(total_gb);
    let strict_free_gb = round1(strict_avail_bytes as f64 / gb_denom).min(free_gb);
    let purgeable_gb = round1((free_gb - strict_free_gb).max(0.0));
    let used_gb = round1((total_gb - free_gb).max(0.0));
    let used_percent = if total_gb > 0.0 {
        ((used_gb / total_gb) * 100.0).round().clamp(0.0, 100.0) as u8
    } else {
        0
    };
    DiskMetrics {
        total_gb,
        used_gb,
        free_gb,
        used_percent,
        apfs_snapshots_count: 0,
        strict_free_gb,
        purgeable_gb,
    }
}

#[cfg(target_os = "macos")]
fn statfs_root_bytes() -> Option<(u64, u64)> {
    let mut st = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    if unsafe { libc::statfs(c"/".as_ptr(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    let st = unsafe { st.assume_init() };
    let block_size = u64::from(st.f_bsize);
    if block_size == 0 {
        return None;
    }
    Some((
        st.f_blocks.saturating_mul(block_size),
        st.f_bavail.saturating_mul(block_size),
    ))
}

#[cfg(not(target_os = "macos"))]
fn statfs_root_bytes() -> Option<(u64, u64)> {
    None
}

fn read_purgeable_bytes_uncached() -> u64 {
    crate::macos_bridge::read_native_apfs_space()
        .map(|apfs| {
            apfs.important_avail_bytes
                .saturating_sub(apfs.strict_avail_bytes)
        })
        .unwrap_or(0)
}

pub fn sample_root_disk_metrics() -> DiskMetrics {
    if let Some((total_bytes, strict_avail_bytes)) = statfs_root_bytes() {
        let purgeable_bytes = PURGEABLE_BYTES_CACHE
            .get_or_refresh(Duration::from_secs(30), read_purgeable_bytes_uncached);
        let important_avail_bytes = strict_avail_bytes
            .saturating_add(purgeable_bytes)
            .min(total_bytes);
        return build_apfs_disk_metrics(total_bytes, important_avail_bytes, strict_avail_bytes);
    }
    if let Some(apfs) = crate::macos_bridge::read_native_apfs_space() {
        return build_apfs_disk_metrics(
            apfs.total_bytes,
            apfs.important_avail_bytes,
            apfs.strict_avail_bytes,
        );
    }
    let raw = cmd_stdout("/bin/df", &["-k", "/"]).unwrap_or_default();
    parse_df_root(&raw)
}

/// `(logical id, label, home-relative path, minimum KiB)` for every cache
/// eligible for cleanup. Shared entries come from the module allowlist so
/// discovery and the deletion gate share one source of truth.
fn discover_cache_targets(home: &Path, roots: &[String]) -> Vec<(String, String, PathBuf, u64)> {
    let mut targets: Vec<(String, String, PathBuf, u64)> = cache_cleanup::SHARED_CACHES
        .iter()
        .map(|(id, label, rel)| (id.to_string(), label.to_string(), PathBuf::from(rel), 1024))
        .collect();
    targets.extend(
        cache_cleanup::project_cache_candidates_in_roots(home, roots)
            .into_iter()
            .map(|(id, label, rel)| (id, label, rel, 50 * 1024)),
    );
    targets
}

pub(super) fn scan_rebuildable_caches() -> Vec<RebuildableCacheItem> {
    CACHE_SCAN_CACHE.get_or_refresh(Duration::from_secs(90), scan_rebuildable_caches_uncached)
}

fn scan_rebuildable_caches_uncached() -> Vec<RebuildableCacheItem> {
    let Ok(home) = cache_cleanup::account_home() else {
        return Vec::new();
    };
    let roots = current_workspace_roots();
    let mut results = Vec::new();
    for (id, label, rel, min_kib) in discover_cache_targets(&home, &roots) {
        let Ok(Some(pin)) = cache_cleanup::inspect_in_roots(&home, &rel, min_kib, &roots) else {
            continue;
        };
        results.push(RebuildableCacheItem {
            id: format!("{id}@{}:{}", pin.dev, pin.ino),
            label,
            path: home.join(&rel).to_string_lossy().into_owned(),
            size_mb: round1(pin.kib as f64 / 1024.0),
            age_days: cache_cleanup::age_days(pin.mtime_unix_secs),
        });
    }
    results.sort_by(|a, b| b.size_mb.total_cmp(&a.size_mb));
    results
}

fn parse_pinned_cache_id(cache_id: &str) -> Result<(&str, u64, u64), String> {
    let (logical_id, identity) = cache_id
        .rsplit_once('@')
        .ok_or_else(|| format!("Malformed cache target: {cache_id}"))?;
    let (dev, ino) = identity
        .split_once(':')
        .ok_or_else(|| format!("Malformed cache target: {cache_id}"))?;
    let expected_dev: u64 = dev
        .parse()
        .map_err(|_| format!("Malformed cache target: {cache_id}"))?;
    let expected_ino: u64 = ino
        .parse()
        .map_err(|_| format!("Malformed cache target: {cache_id}"))?;
    Ok((logical_id, expected_dev, expected_ino))
}

pub fn clean_rebuildable_cache(cache_id: &str) -> Result<Vec<RebuildableCacheItem>, String> {
    let home =
        cache_cleanup::account_home().map_err(|e| format!("account home is unavailable: {e}"))?;
    let roots = current_workspace_roots();

    let (logical_id, expected_dev, expected_ino) = parse_pinned_cache_id(cache_id)?;

    let (_, _, target_rel, _) = discover_cache_targets(&home, &roots)
        .into_iter()
        .find(|(id, _, _, _)| id == logical_id)
        .ok_or_else(|| format!("Unknown cache target: {cache_id}"))?;

    cache_cleanup::clean_in_roots(&home, &target_rel, expected_dev, expected_ino, 0, &roots)
        .map_err(|e| e.to_string())?;

    let fresh = scan_rebuildable_caches_uncached();
    CACHE_SCAN_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok(fresh)
}

pub fn clean_stale_rebuildable_caches(
    min_age_days: u32,
) -> Result<(u32, Vec<RebuildableCacheItem>), String> {
    let home =
        cache_cleanup::account_home().map_err(|e| format!("account home is unavailable: {e}"))?;
    let roots = current_workspace_roots();
    let targets = discover_cache_targets(&home, &roots);
    let current = scan_rebuildable_caches_uncached();
    let mut cleaned = 0_u32;
    for item in current.iter().filter(|c| c.age_days >= min_age_days) {
        let Ok((logical_id, expected_dev, expected_ino)) = parse_pinned_cache_id(&item.id) else {
            continue;
        };
        if let Some((_, _, rel, _)) = targets.iter().find(|(id, _, _, _)| id == logical_id) {
            if cache_cleanup::clean_in_roots(
                &home,
                rel,
                expected_dev,
                expected_ino,
                min_age_days,
                &roots,
            )
            .is_ok()
            {
                cleaned += 1;
            }
        }
    }
    let fresh = scan_rebuildable_caches_uncached();
    CACHE_SCAN_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok((cleaned, fresh))
}

pub fn parse_ssd_smart_json(nvme_json: &str, smartctl_raw: &str) -> SsdHealthMetrics {
    let mut metrics = SsdHealthMetrics {
        smart_status: "Unknown".into(),
        wear_used_percent: None,
        data_written_tb: None,
        device_model: "Apple NVMe SSD".into(),
    };

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(nvme_json) {
        if let Some(item) = val["SPNVMeDataType"]
            .as_array()
            .and_then(|c| c.first())
            .and_then(|c| c["_items"].as_array())
            .and_then(|items| items.first())
        {
            if let Some(model) = item["device_model"].as_str() {
                metrics.device_model = model.to_string();
            }
            if let Some(smart) = item["smart_status"].as_str() {
                metrics.smart_status = smart.to_string();
            }
        }
    }

    for line in smartctl_raw.lines() {
        let trimmed = line.trim();
        if let Some((_, val)) = trimmed.split_once("Percentage Used:") {
            if let Ok(pct) = val.trim().trim_end_matches('%').parse::<u8>() {
                metrics.wear_used_percent = Some(pct);
            }
        } else if let Some((_, val)) = trimmed.split_once("Data Units Written:") {
            if let Some(start) = val.find('[') {
                if let Some(end) = val[start + 1..].find(" TB]") {
                    if let Ok(tb) = val[start + 1..start + 1 + end].trim().parse::<f64>() {
                        metrics.data_written_tb = Some(round1(tb));
                    }
                }
            }
        }
    }

    metrics
}

pub(super) fn collect_ssd_health() -> SsdHealthMetrics {
    SSD_HEALTH_CACHE.get_or_refresh(Duration::from_secs(180), || {
        let nvme_json = cmd_stdout_within(
            "/usr/sbin/system_profiler",
            &["SPNVMeDataType", "-json"],
            Duration::from_secs(30),
        )
        .unwrap_or_default();
        let smartctl_raw =
            find_cli_binary(&["/opt/homebrew/bin/smartctl", "/usr/local/bin/smartctl"])
                .and_then(|bin| cmd_stdout(bin, &["-A", "/dev/disk0"]))
                .unwrap_or_default();
        parse_ssd_smart_json(&nvme_json, &smartctl_raw)
    })
}

pub fn count_apfs_snapshots() -> u32 {
    APFS_SNAPSHOT_CACHE.get_or_refresh(Duration::from_secs(60), read_apfs_snapshot_count_uncached)
}

fn read_apfs_snapshot_count_uncached() -> u32 {
    cmd_stdout("/usr/bin/tmutil", &["listlocalsnapshots", "/"])
        .map(|raw| {
            raw.lines()
                .filter(|l| l.trim().starts_with("com.apple.TimeMachine."))
                .count() as u32
        })
        .unwrap_or(0)
}

pub fn thin_apfs_snapshots() -> Result<u32, String> {
    let before = read_apfs_snapshot_count_uncached();
    let output = std::process::Command::new("/usr/bin/tmutil")
        .args(["thinlocalsnapshots", "/", "20000000000", "4"])
        .output()
        .map_err(|e| format!("Failed to invoke tmutil: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "tmutil thinlocalsnapshots failed".to_string()
        } else {
            stderr
        });
    }
    let after = read_apfs_snapshot_count_uncached();
    APFS_SNAPSHOT_CACHE.store(after);
    PURGEABLE_BYTES_CACHE.invalidate();
    super::EXTRAS_CACHE.invalidate();
    Ok(before.saturating_sub(after))
}

pub(super) fn collect_homebrew_outdated() -> HomebrewOutdatedInfo {
    HOMEBREW_OUTDATED_CACHE.get_or_refresh(Duration::from_secs(1800), || {
        let Some(brew) = find_cli_binary(&["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]) else {
            return HomebrewOutdatedInfo::default();
        };
        // brew may update its index over the network first.
        let limit = Duration::from_secs(120);
        let raw = cmd_stdout_within(brew, &["outdated", "--quiet"], limit).unwrap_or_default();
        let all: Vec<String> = raw
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        let count = all.len() as u32;
        HomebrewOutdatedInfo {
            count,
            packages: all.into_iter().take(12).collect(),
        }
    })
}

pub fn run_nvme_benchmark() -> Result<DiskBenchmarkResult, String> {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;

    let size_mb: u32 = 64;
    let total_bytes = (size_mb as usize) * 1024 * 1024;
    let path = std::env::temp_dir().join(format!("statpulse_bench_{}.bin", std::process::id()));
    let chunk = vec![0x5A_u8; 1024 * 1024];

    let w_start = Instant::now();
    {
        let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        unsafe {
            libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1);
        }
        for _ in 0..size_mb {
            file.write_all(&chunk).map_err(|e| e.to_string())?;
        }
        file.sync_all().map_err(|e| e.to_string())?;
    }
    let w_secs = w_start.elapsed().as_secs_f64().max(0.001);

    let r_start = Instant::now();
    {
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        unsafe {
            libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1);
        }
        let mut read_buf = vec![0_u8; 1024 * 1024];
        while file.read(&mut read_buf).map_err(|e| e.to_string())? > 0 {}
    }
    let r_secs = r_start.elapsed().as_secs_f64().max(0.001);
    let _ = std::fs::remove_file(&path);

    let mb_f = total_bytes as f64 / (1024.0 * 1024.0);
    Ok(DiskBenchmarkResult {
        write_mb_per_sec: (mb_f / w_secs).round(),
        read_mb_per_sec: (mb_f / r_secs).round(),
        test_size_mb: size_mb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_workspace_roots_never_marks_an_empty_scan_as_fresh() {
        let item = RebuildableCacheItem {
            id: "a@1:2".into(),
            label: "a".into(),
            path: "/a".into(),
            size_mb: 1.0,
            age_days: 0,
        };
        static CACHE: SwrCache<Vec<RebuildableCacheItem>> = SwrCache::new();
        let is_fresh = || {
            let guard = CACHE.cell.get().unwrap().lock().unwrap();
            guard.updated_at.is_some()
        };
        let current = Mutex::new(default_workspace_roots());
        CACHE.store(vec![item.clone()]);
        replace_workspace_roots(&current, &CACHE, default_workspace_roots());
        assert_eq!(CACHE.peek(), vec![item]);
        assert!(is_fresh());

        replace_workspace_roots(&current, &CACHE, vec!["Elsewhere".into()]);
        assert!(CACHE.peek().is_empty());
        assert!(!is_fresh());
    }

    #[test]
    fn parses_df_root() {
        let df = "\
Filesystem     1024-blocks      Used Available Capacity iused ifree %iused Mounted on
/dev/disk3s1s1   482797652  13433144 114421544    11% 486811 1144215440 0% /
";
        let disk = parse_df_root(df);
        assert_eq!(disk.total_gb, 494.4);
        assert_eq!(disk.free_gb, 117.2);
        assert_eq!(disk.used_gb, 377.2);
        assert_eq!(disk.used_percent, 76);
        assert_eq!(disk.strict_free_gb, disk.free_gb);
        assert_eq!(disk.purgeable_gb, 0.0);
    }

    #[test]
    fn builds_apfs_disk_metrics_with_purgeable_space() {
        let disk = build_apfs_disk_metrics(500_000_000_000, 162_000_000_000, 150_000_000_000);
        assert_eq!(disk.total_gb, 500.0);
        assert_eq!(disk.free_gb, 162.0);
        assert_eq!(disk.strict_free_gb, 150.0);
        assert_eq!(disk.purgeable_gb, 12.0);
        assert_eq!(disk.used_gb, 338.0);
        assert_eq!(disk.used_percent, 68);
    }

    #[test]
    fn parses_nvme_smart_and_wear() {
        let nvme = r#"{
            "SPNVMeDataType": [{
                "_items": [{ "device_model": "APPLE SSD AP0512R", "smart_status": "Verified" }]
            }]
        }"#;
        let smart = "Percentage Used:                    3%\nData Units Written:                 18,421,100 [9.43 TB]";
        let ssd = parse_ssd_smart_json(nvme, smart);
        assert_eq!(ssd.device_model, "APPLE SSD AP0512R");
        assert_eq!(ssd.smart_status, "Verified");
        assert_eq!(ssd.wear_used_percent, Some(3));
        assert_eq!(ssd.data_written_tb, Some(9.4));
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires live macOS host"]
    fn statfs_root_disk_metrics_matches_nsurl_apfs_and_is_fast() {
        let apfs = crate::macos_bridge::read_native_apfs_space().expect("native apfs space");
        PURGEABLE_BYTES_CACHE.store(
            apfs.important_avail_bytes
                .saturating_sub(apfs.strict_avail_bytes),
        );
        let t0 = Instant::now();
        let fast = sample_root_disk_metrics();
        let fast_us = t0.elapsed().as_micros();
        let full = build_apfs_disk_metrics(
            apfs.total_bytes,
            apfs.important_avail_bytes,
            apfs.strict_avail_bytes,
        );
        eprintln!("Disk sample: statfs={fast_us}us total={}GB", fast.total_gb);
        assert_eq!(fast.total_gb, full.total_gb);
        assert!((fast.strict_free_gb - full.strict_free_gb).abs() <= 0.2);
    }
}
