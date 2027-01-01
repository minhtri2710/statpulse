mod audio;
mod cache_cleanup;
#[cfg(test)]
mod cache_cost_fixture;
mod developer_tools;
mod devices;
mod model_pricing;
mod network;
mod storage;

use crate::application_preferences::contract::EnabledFeatures;
use crate::ports;
use crate::proc_info::round1;
use network::{NetworkSnapshot, TailscaleStatus};
use serde::{Deserialize, Serialize};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use storage::{count_apfs_snapshots, sample_root_disk_metrics, DiskMetrics};

pub use audio::{
    control_media_playback, is_camera_or_mic_active, list_audio_devices, set_app_audio_volume,
    set_audio_device, set_audio_volume, sync_auto_ducking, toggle_mic_mute, AppAudioItem,
    AudioDeviceItem, AudioSnapshot, NowPlayingItem,
};
pub(crate) use developer_tools::process_start_sec;
pub use developer_tools::{
    ai_agent_active, benchmark_local_llm, cached_containers_snapshot, cleanup_orphaned_dev_servers,
    collect_containers, control_container, detect_ai_agents_fast, fetch_container_logs,
    inspect_process_details, list_user_scripts, open_in_editor, parse_container_port_map,
    reveal_in_finder, run_maintenance_action, run_quick_switch, run_user_script,
    set_process_paused, stop_local_llm, toggle_launch_agent, unload_ollama_model, AgentSessionItem,
    AiModelUsageBreakdown, AiProjectUsageBreakdown, AiTokenUsageSummary, ContainerItem,
    GitWorktreeItem, LaunchAgentItem, LlmBenchmarkResult, OllamaModelItem, OrphanedProcessItem,
    ProcessInspection, ProcessTarget, QuickSwitchState, UserScriptCommand,
};
pub use devices::{
    collect_bluetooth_devices, collect_devices_snapshot, read_macos_power_mode,
    BatteryHealthVitals, BluetoothDeviceItem, ChargerAdapterInfo, DevicesSnapshot,
    SiliconPowerBreakdown, UsbDeviceItem,
};
pub use network::{
    list_app_connections, probe_localhost_ports, run_network_quality, AppConnectionItem,
    AppNetworkUsage, PortHttpProbe, SpeedTestResult, WifiDiagnostics,
};
pub use storage::{
    clean_rebuildable_cache, clean_stale_rebuildable_caches, run_nvme_benchmark,
    set_workspace_roots, thin_apfs_snapshots, DiskBenchmarkResult, HomebrewOutdatedInfo,
    RebuildableCacheItem, SsdHealthMetrics,
};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// Like `proc_info::cmd_stdout`, but a hung tool (a wedged Docker daemon, a dead
/// network volume) is killed: a cache whose fetch never returns stays frozen.
pub(super) fn cmd_stdout(prog: &str, args: &[&str]) -> Option<String> {
    cmd_stdout_within(prog, args, COMMAND_TIMEOUT)
}

pub(super) fn cmd_stdout_within(prog: &str, args: &[&str], limit: Duration) -> Option<String> {
    let mut command = Command::new(prog);
    command.args(args).stderr(Stdio::null());
    let (status, stdout) = run_within(&mut command, limit)?;
    if stdout.is_empty() && !status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&stdout).into_owned())
}

/// Runs `command` in its own process group and collects its stdout. After
/// `limit` the whole group is killed and the result is `None`.
fn run_within(command: &mut Command, limit: Duration) -> Option<(ExitStatus, Vec<u8>)> {
    use std::io::{ErrorKind, Read};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let deadline = Instant::now() + limit;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .ok()?;
    let mut pipe = child.stdout.take()?;
    let mut stdout = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    let mut open = true;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
            let _ = child.wait();
            return None;
        }
        if !open {
            // The tool closed stdout; it normally exits at once.
            match child.try_wait() {
                Ok(Some(status)) => return Some((status, stdout)),
                Ok(None) => std::thread::sleep(Duration::from_millis(1)),
                Err(_) => return None,
            }
            continue;
        }
        let mut fd = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, left.as_millis() as libc::c_int + 1) } <= 0 {
            continue;
        }
        match pipe.read(&mut chunk) {
            Ok(0) => open = false,
            Ok(n) => stdout.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => open = false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryMetrics {
    pub total_gb: f64,
    pub used_gb: f64,
    pub app_gb: f64,
    pub wired_gb: f64,
    pub compressed_gb: f64,
    pub swap_used_mb: f64,
    pub pressure_level: String,
    #[serde(default)]
    pub page_ins_per_sec: f64,
    #[serde(default)]
    pub swap_outs_per_sec: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SelfCostMetrics {
    pub cpu_percent: f64,
    pub memory_mb: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SystemExtrasSnapshot {
    pub memory: MemoryMetrics,
    pub disk: DiskMetrics,
    pub caches: Vec<RebuildableCacheItem>,
    pub self_cost: SelfCostMetrics,
    pub network: NetworkSnapshot,
    pub agents: Vec<AgentSessionItem>,
    #[serde(skip)]
    pub agent_sample: Option<Result<u64, ()>>,
    pub audio: AudioSnapshot,
    #[serde(default)]
    pub orphaned_servers: Vec<OrphanedProcessItem>,
    #[serde(default)]
    pub thermal_pressure: String,
    #[serde(default)]
    pub silicon_power: SiliconPowerBreakdown,
    #[serde(default)]
    pub ssd_health: SsdHealthMetrics,
    #[serde(default)]
    pub ollama_models: Vec<OllamaModelItem>,
    #[serde(default)]
    pub containers: Vec<ContainerItem>,
    #[serde(default)]
    pub launch_agents: Vec<LaunchAgentItem>,
    #[serde(default)]
    pub quick_switches: QuickSwitchState,
    #[serde(default)]
    pub ai_token_usage: AiTokenUsageSummary,
    #[serde(default)]
    pub homebrew_outdated: HomebrewOutdatedInfo,
    #[serde(default)]
    pub worktrees: Vec<GitWorktreeItem>,
}

impl SystemExtrasSnapshot {
    pub fn trim_to_pill_only(&mut self, keep_agents: bool, keep_ai_tokens: bool) {
        self.caches = Vec::new();
        self.orphaned_servers = Vec::new();
        self.ollama_models = Vec::new();
        self.containers = Vec::new();
        self.launch_agents = Vec::new();
        self.homebrew_outdated = HomebrewOutdatedInfo::default();
        self.worktrees = Vec::new();
        if !keep_agents {
            self.agents = Vec::new();
            self.agent_sample = None;
        }
        if keep_ai_tokens {
            self.ai_token_usage.by_model = Vec::new();
            self.ai_token_usage.by_project = Vec::new();
        } else {
            self.ai_token_usage = AiTokenUsageSummary::default();
        }
        self.audio.output_devices = Vec::new();
        self.audio.input_devices = Vec::new();
        self.audio.app_sessions = Vec::new();
        self.audio.now_playing = None;
        self.network.top_net_apps = Vec::new();
        self.network.wifi = WifiDiagnostics::default();
        self.network.tailscale = TailscaleStatus::default();
        self.network.ssh_tunnels = Vec::new();
        self.network.custom_hosts = Vec::new();
    }
}

static MEMSIZE_BYTES_CACHE: OnceLock<u64> = OnceLock::new();

fn physical_memory_bytes() -> u64 {
    *MEMSIZE_BYTES_CACHE.get_or_init(|| {
        native_physical_memory_bytes().unwrap_or_else(|| {
            cmd_stdout("/usr/sbin/sysctl", &["-n", "hw.memsize"])
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0)
        })
    })
}

#[cfg(target_os = "macos")]
fn native_physical_memory_bytes() -> Option<u64> {
    let mut memsize: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            &mut memsize as *mut u64 as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && memsize > 0 {
        Some(memsize)
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
fn native_physical_memory_bytes() -> Option<u64> {
    None
}

#[cfg(target_os = "macos")]
fn native_swap_used_mb() -> Option<f64> {
    #[repr(C)]
    struct NativeXswUsage {
        xsu_total: u64,
        xsu_avail: u64,
        xsu_used: u64,
        xsu_pagesize: u32,
        xsu_encrypted: bool,
    }
    let mut xsw = std::mem::MaybeUninit::<NativeXswUsage>::zeroed();
    let mut len = std::mem::size_of::<NativeXswUsage>();
    let rc = unsafe {
        libc::sysctlbyname(
            c"vm.swapusage".as_ptr(),
            xsw.as_mut_ptr() as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && len >= std::mem::size_of::<NativeXswUsage>() {
        let xsw = unsafe { xsw.assume_init() };
        Some(xsw.xsu_used as f64 / (1024.0 * 1024.0))
    } else {
        None
    }
}

fn build_memory_metrics(
    memsize_bytes: u64,
    active_bytes: u64,
    wired_bytes: u64,
    compressed_bytes: u64,
    swap_used_mb: f64,
    (page_ins_per_sec, swap_outs_per_sec): (f64, f64),
) -> MemoryMetrics {
    let gb = 1024.0 * 1024.0 * 1024.0;
    let total_gb = round1(memsize_bytes as f64 / gb);
    let app_gb = round1(active_bytes as f64 / gb);
    let wired_gb = round1(wired_bytes as f64 / gb);
    let compressed_gb = round1(compressed_bytes as f64 / gb);
    let used_gb = round1((app_gb + wired_gb + compressed_gb).min(total_gb.max(app_gb)));
    let ratio = if total_gb > 0.0 {
        used_gb / total_gb
    } else {
        0.0
    };
    let pressure_level = if ratio > 0.88 || swap_used_mb > 4096.0 {
        "critical"
    } else if ratio > 0.72 || swap_used_mb > 1024.0 {
        "warn"
    } else {
        "ok"
    }
    .to_string();

    MemoryMetrics {
        total_gb,
        used_gb,
        app_gb,
        wired_gb,
        compressed_gb,
        swap_used_mb: round1(swap_used_mb),
        pressure_level,
        page_ins_per_sec,
        swap_outs_per_sec,
    }
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn native_sample_memory(memsize_bytes: u64) -> Option<MemoryMetrics> {
    let host = unsafe { libc::mach_host_self() };
    let ps = unsafe { libc::vm_page_size as u64 };
    if ps == 0 {
        return None;
    }
    let mut stat = std::mem::MaybeUninit::<libc::vm_statistics64>::zeroed();
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let rc = unsafe {
        libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            stat.as_mut_ptr() as libc::host_info64_t,
            &mut count,
        )
    };
    if rc != libc::KERN_SUCCESS {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let swap_used_mb = native_swap_used_mb()?;
    let rates = compute_vm_paging_rates(stat.pageins, stat.swapouts);
    Some(build_memory_metrics(
        memsize_bytes,
        stat.active_count as u64 * ps,
        stat.wire_count as u64 * ps,
        stat.compressor_page_count as u64 * ps,
        swap_used_mb,
        rates,
    ))
}

#[cfg(not(target_os = "macos"))]
fn native_sample_memory(_memsize_bytes: u64) -> Option<MemoryMetrics> {
    None
}

fn sample_memory(vm_stat_raw: &str, swap_raw: &str) -> MemoryMetrics {
    let (mut memory, pageins, swapouts) =
        parse_vm_stat_with_paging(physical_memory_bytes(), vm_stat_raw, swap_raw);
    let (pi_rate, so_rate) = compute_vm_paging_rates(pageins, swapouts);
    memory.page_ins_per_sec = pi_rate;
    memory.swap_outs_per_sec = so_rate;
    memory
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtrasSections {
    pub storage_deep: bool,
    pub system_host: bool,
    pub containers: bool,
    pub agents_deep: bool,
    pub network_deep: bool,
    pub ai_tokens: bool,
    pub audio_deep: bool,
}

impl ExtrasSections {
    pub const fn core_only() -> Self {
        Self {
            storage_deep: false,
            system_host: false,
            containers: false,
            agents_deep: false,
            network_deep: false,
            ai_tokens: false,
            audio_deep: false,
        }
    }

    pub const fn all() -> Self {
        Self {
            storage_deep: true,
            system_host: true,
            containers: true,
            agents_deep: true,
            network_deep: true,
            ai_tokens: true,
            audio_deep: true,
        }
    }

    pub const fn covers(self, req: Self) -> bool {
        (!req.storage_deep || self.storage_deep)
            && (!req.system_host || self.system_host)
            && (!req.containers || self.containers)
            && (!req.agents_deep || self.agents_deep)
            && (!req.network_deep || self.network_deep)
            && (!req.ai_tokens || self.ai_tokens)
            && (!req.audio_deep || self.audio_deep)
    }
}

// One coalescing cache for both collectors: a single mutex serializes the
// lookup, the collection, and the publish, so concurrent callers can never
// run two cold collectors at once. A Pill entry never satisfies a Scoped or
// Full request; a Full entry satisfies all requests.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtrasScope {
    Pill,
    Scoped(ExtrasSections),
    Full,
}

impl ExtrasScope {
    const fn satisfies(self, req: Self) -> bool {
        match (self, req) {
            (Self::Full, _) => true,
            (Self::Pill, Self::Pill) => true,
            (Self::Scoped(_), Self::Pill) => true,
            (Self::Scoped(a), Self::Scoped(b)) => a.covers(b),
            _ => false,
        }
    }
}

pub(super) struct ExtrasCache {
    // Serializes collectors so concurrent callers coalesce into one fetch.
    // `entry` is never held while a fetch runs, so readers such as
    // `latest_cached_snapshot` never wait behind a collection.
    fetch_gate: Mutex<()>,
    entry: RwLock<Option<(Instant, ExtrasScope, Arc<SystemExtrasSnapshot>)>>,
    // Bumped by `invalidate` and `trim_to_pill`; a fetch that straddles one
    // returns its result but does not publish it.
    generation: AtomicU64,
}

impl ExtrasCache {
    const TTL: Duration = Duration::from_millis(1500);

    const fn new() -> Self {
        Self {
            fetch_gate: Mutex::new(()),
            entry: RwLock::new(None),
            generation: AtomicU64::new(0),
        }
    }

    fn fresh(&self, scope: ExtrasScope) -> Option<SystemExtrasSnapshot> {
        let cached = {
            let guard = self.entry.read().unwrap_or_else(|e| e.into_inner());
            let (ts, saved_scope, cached) = guard.as_ref()?;
            (ts.elapsed() < Self::TTL && saved_scope.satisfies(scope)).then(|| cached.clone())?
        };
        Some(SystemExtrasSnapshot::clone(&cached))
    }

    // Callers queue behind an in-flight collection and reuse its result.
    // Fetch must never call back into this cache.
    fn get(
        &self,
        scope: ExtrasScope,
        fetch: impl FnOnce(Option<&SystemExtrasSnapshot>) -> SystemExtrasSnapshot,
    ) -> SystemExtrasSnapshot {
        if let Some(cached) = self.fresh(scope) {
            return cached;
        }
        let _gate = self.fetch_gate.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = self.fresh(scope) {
            return cached;
        }
        let generation = self.generation.load(AtomicOrdering::SeqCst);
        let prior = self.latest_shared();
        let snapshot = fetch(prior.as_deref());
        let published = Arc::new(snapshot.clone());
        let mut entry = self.entry.write().unwrap_or_else(|e| e.into_inner());
        if self.generation.load(AtomicOrdering::SeqCst) == generation {
            *entry = Some((Instant::now(), scope, published));
        }
        snapshot
    }

    pub(super) fn trim_to_pill(&self, keep_agents: bool, keep_ai_tokens: bool) {
        let mut entry = self.entry.write().unwrap_or_else(|e| e.into_inner());
        self.generation.fetch_add(1, AtomicOrdering::SeqCst);
        if let Some((_, scope, snap)) = entry.as_mut() {
            Arc::make_mut(snap).trim_to_pill_only(keep_agents, keep_ai_tokens);
            *scope = ExtrasScope::Pill;
        }
    }

    pub(super) fn invalidate(&self) {
        let mut entry = self.entry.write().unwrap_or_else(|e| e.into_inner());
        self.generation.fetch_add(1, AtomicOrdering::SeqCst);
        *entry = None;
    }

    fn latest_shared(&self) -> Option<Arc<SystemExtrasSnapshot>> {
        self.entry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(_, _, snapshot)| snapshot.clone())
    }

    fn peek_latest(&self) -> Option<SystemExtrasSnapshot> {
        self.latest_shared()
            .map(|snapshot| SystemExtrasSnapshot::clone(&snapshot))
    }
}

pub(super) static EXTRAS_CACHE: ExtrasCache = ExtrasCache::new();

static ENABLED_FEATURES: OnceLock<RwLock<EnabledFeatures>> = OnceLock::new();

pub fn set_enabled_features(features: EnabledFeatures) {
    let lock = ENABLED_FEATURES.get_or_init(|| RwLock::new(EnabledFeatures::default()));
    if let Ok(mut guard) = lock.write() {
        *guard = features;
    }
    EXTRAS_CACHE.invalidate();
    PILL_PROC_CACHE.invalidate();
}

pub fn current_enabled_features() -> EnabledFeatures {
    ENABLED_FEATURES
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|guard| *guard)
        .unwrap_or_default()
}

// Process-table derived pill data (self cost + agent sessions). The pill path
// refreshes it in the background instead of spawning `ps` on every poll.
type PillProcesses = (
    SelfCostMetrics,
    Vec<AgentSessionItem>,
    Option<Result<u64, ()>>,
);
static PILL_PROC_CACHE: SwrCache<PillProcesses> = SwrCache::new();

fn sample_pill_processes() -> PillProcesses {
    let agents_enabled = current_enabled_features().agents;
    if !agents_enabled {
        #[cfg(target_os = "macos")]
        if let Some((cpu_percent, memory_mb)) = crate::proc_info::self_process_cost_native() {
            return (
                SelfCostMetrics {
                    cpu_percent,
                    memory_mb,
                },
                Vec::new(),
                None,
            );
        }
    }
    let (rows, sample) = sample_ps_rows_native_or_shared();
    let agents = if agents_enabled {
        let cached_ports = ports::cached_listening_ports_snapshot();
        developer_tools::detect_ai_agents_fast_from_rows(&rows, &cached_ports)
    } else {
        Vec::new()
    };
    (
        parse_self_cost_rows(&rows, std::process::id()),
        agents,
        Some(sample),
    )
}

fn sample_ps_rows_native_or_shared() -> (Vec<PsRow>, Result<u64, ()>) {
    if let Some(ps) = crate::proc_info::fresh_shared_ps_snapshot() {
        return (parse_ps_rows(&ps), process_sample(&ps));
    }
    #[cfg(target_os = "macos")]
    if let Some(native_rows) = crate::proc_info::native_uid_ps_rows() {
        let rows: Vec<PsRow> = native_rows
            .into_iter()
            .map(|r| PsRow {
                pid: r.pid,
                ppid: r.ppid,
                etime: r.etime,
                pcpu: r.pcpu,
                rss_kb: r.rss_kb,
                comm: r.comm,
            })
            .collect();
        let sample = if rows.is_empty() {
            Err(())
        } else {
            Ok(crate::clock::now_unix_ms())
        };
        return (rows, sample);
    }
    let ps = crate::proc_info::shared_ps_snapshot().unwrap_or_default();
    (parse_ps_rows(&ps), process_sample(&ps))
}

fn process_sample(raw: &str) -> Result<u64, ()> {
    (!raw.trim().is_empty())
        .then(crate::clock::now_unix_ms)
        .ok_or(())
}

pub(super) struct SwrCache<T> {
    cell: OnceLock<Mutex<SwrEntry<T>>>,
}

impl<T> SwrCache<T> {
    pub(super) const fn new() -> Self {
        Self {
            cell: OnceLock::new(),
        }
    }
}

impl<T: Clone + Default + Send + 'static> SwrCache<T> {
    pub(super) fn get_or_refresh<F>(&'static self, ttl: Duration, fetcher: F) -> T
    where
        F: FnOnce() -> T + Send + 'static,
    {
        get_or_refresh_swr(&self.cell, ttl, fetcher)
    }

    pub(super) fn store(&'static self, value: T) {
        let lock = self.cell.get_or_init(|| Mutex::new(SwrEntry::default()));
        if let Ok(mut guard) = lock.lock() {
            guard.value = value;
            guard.updated_at = Some(Instant::now());
            guard.generation += 1;
        }
    }

    pub(super) fn peek(&'static self) -> T {
        self.cell
            .get()
            .and_then(|lock| lock.lock().ok())
            .map(|guard| guard.value.clone())
            .unwrap_or_default()
    }

    pub(super) fn invalidate(&'static self) {
        if let Some(lock) = self.cell.get() {
            if let Ok(mut guard) = lock.lock() {
                guard.updated_at = None;
                guard.generation += 1;
            }
        }
    }

    pub(super) fn clear(&'static self) {
        if let Some(lock) = self.cell.get() {
            if let Ok(mut guard) = lock.lock() {
                guard.value = T::default();
                guard.updated_at = None;
                guard.generation += 1;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct SwrEntry<T> {
    pub(super) updated_at: Option<Instant>,
    // Only the running fetch clears this, so an invalidation never lets a second
    // fetch run beside it.
    pub(super) in_flight: bool,
    // Bumped by `store`, `invalidate` and `clear`; a fetch that straddles one
    // discards its result.
    pub(super) generation: u64,
    pub(super) value: T,
}

static VM_PAGING_STATE: OnceLock<Mutex<Option<(Instant, u64, u64)>>> = OnceLock::new();

static SWR_BLOCKING_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_swr_blocking_mode(blocking: bool) {
    SWR_BLOCKING_MODE.store(blocking, std::sync::atomic::Ordering::SeqCst);
}

pub(super) fn is_swr_blocking_mode() -> bool {
    SWR_BLOCKING_MODE.load(std::sync::atomic::Ordering::SeqCst)
}

pub(super) fn get_or_refresh_swr<T, F>(
    cell: &'static OnceLock<Mutex<SwrEntry<T>>>,
    ttl: Duration,
    fetcher: F,
) -> T
where
    T: Clone + Default + Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    get_or_refresh_swr_with_mode(
        cell,
        ttl,
        SWR_BLOCKING_MODE.load(std::sync::atomic::Ordering::SeqCst),
        fetcher,
    )
}

fn get_or_refresh_swr_with_mode<T, F>(
    cell: &'static OnceLock<Mutex<SwrEntry<T>>>,
    ttl: Duration,
    blocking: bool,
    fetcher: F,
) -> T
where
    T: Clone + Default + Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let lock = cell.get_or_init(|| Mutex::new(SwrEntry::default()));
    let mut guard = match lock.lock() {
        Ok(g) => g,
        Err(_) => return T::default(),
    };
    let is_stale = guard
        .updated_at
        .map(|ts| ts.elapsed() >= ttl)
        .unwrap_or(true);
    let current = guard.value.clone();
    if !is_stale {
        return current;
    }
    if blocking {
        if guard.in_flight {
            return current;
        }
        guard.in_flight = true;
        let generation = guard.generation;
        drop(guard);
        let fresh = std::panic::catch_unwind(std::panic::AssertUnwindSafe(fetcher));
        if let Ok(mut guard) = lock.lock() {
            guard.in_flight = false;
            if let Ok(val) = fresh {
                if guard.generation == generation {
                    guard.value = val.clone();
                    guard.updated_at = Some(Instant::now());
                }
                return val;
            }
            return guard.value.clone();
        }
        return current;
    }
    if !guard.in_flight {
        guard.in_flight = true;
        let generation = guard.generation;
        drop(guard);
        std::thread::spawn(move || {
            let fresh = std::panic::catch_unwind(std::panic::AssertUnwindSafe(fetcher));
            if let Ok(mut guard) = lock.lock() {
                if let Ok(val) = fresh {
                    if guard.generation == generation {
                        guard.value = val;
                        guard.updated_at = Some(Instant::now());
                    }
                }
                guard.in_flight = false;
            }
        });
    }
    current
}

fn default_extras_snapshot(memsize_bytes: u64) -> SystemExtrasSnapshot {
    let total_gb = round1(memsize_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
    SystemExtrasSnapshot {
        memory: MemoryMetrics {
            total_gb,
            used_gb: 0.0,
            app_gb: 0.0,
            wired_gb: 0.0,
            compressed_gb: 0.0,
            swap_used_mb: 0.0,
            pressure_level: "ok".into(),
            page_ins_per_sec: 0.0,
            swap_outs_per_sec: 0.0,
        },
        disk: DiskMetrics {
            total_gb: 0.0,
            used_gb: 0.0,
            free_gb: 0.0,
            used_percent: 0,
            apfs_snapshots_count: 0,
            strict_free_gb: 0.0,
            purgeable_gb: 0.0,
        },
        caches: Vec::new(),
        self_cost: SelfCostMetrics {
            cpu_percent: 0.0,
            memory_mb: 0.0,
        },
        network: NetworkSnapshot {
            counter_sample: None,
            wifi_sample: None,
            tailscale_sample: None,
            tunnel_sample: None,
            interface: "en0".into(),
            local_ip: String::new(),
            vpn_active: false,
            vpn_ip: None,
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
            total_rx_gb: 0.0,
            total_tx_gb: 0.0,
            latency_ms: None,
            jitter_ms: None,
            packet_loss_percent: None,
            top_net_apps: Vec::new(),
            wifi: WifiDiagnostics::default(),
            tailscale: TailscaleStatus::default(),
            ssh_tunnels: Vec::new(),
            custom_hosts: Vec::new(),
        },
        agents: Vec::new(),
        agent_sample: None,
        audio: AudioSnapshot {
            output_volume: 50,
            input_volume: 50,
            output_muted: false,
            input_muted: false,
            mic_in_use_by: None,
            camera_in_use: false,
            now_playing: None,
            output_devices: Vec::new(),
            input_devices: Vec::new(),
            app_sessions: Vec::new(),
            mixer_supported: false,
        },
        orphaned_servers: Vec::new(),
        thermal_pressure: "nominal".into(),
        silicon_power: SiliconPowerBreakdown::default(),
        ssd_health: SsdHealthMetrics {
            smart_status: "Unknown".into(),
            wear_used_percent: None,
            data_written_tb: None,
            device_model: "Apple NVMe SSD".into(),
        },
        ollama_models: Vec::new(),
        containers: Vec::new(),
        launch_agents: Vec::new(),
        quick_switches: QuickSwitchState::default(),
        ai_token_usage: AiTokenUsageSummary::default(),
        homebrew_outdated: HomebrewOutdatedInfo::default(),
        worktrees: Vec::new(),
    }
}

pub fn collect_pill_extras() -> SystemExtrasSnapshot {
    EXTRAS_CACHE.get(ExtrasScope::Pill, |prior| {
        collect_pill_extras_uncached(prior)
    })
}

pub fn latest_cached_snapshot() -> Option<SystemExtrasSnapshot> {
    EXTRAS_CACHE.peek_latest()
}

fn collect_pill_extras_uncached(
    base_snapshot: Option<&SystemExtrasSnapshot>,
) -> SystemExtrasSnapshot {
    let memsize_bytes = physical_memory_bytes();
    let features = current_enabled_features();

    let mut snap = base_snapshot
        .cloned()
        .unwrap_or_else(|| default_extras_snapshot(memsize_bytes));

    if cfg!(target_os = "macos") {
        snap.memory = native_sample_memory(memsize_bytes).unwrap_or_else(|| {
            let vm = cmd_stdout("/usr/bin/vm_stat", &[]).unwrap_or_default();
            let swap = cmd_stdout("/usr/sbin/sysctl", &["-n", "vm.swapusage"]).unwrap_or_default();
            sample_memory(&vm, &swap)
        });
        if features.network {
            if !network::sample_network_traffic_native(&mut snap.network) {
                let net = cmd_stdout("/usr/sbin/netstat", &["-ibn"]).unwrap_or_default();
                network::sample_network_traffic(&net, &mut snap.network);
            }
        } else {
            snap.network.rx_bytes_per_sec = 0.0;
            snap.network.tx_bytes_per_sec = 0.0;
        }
    } else {
        let vm_stat_raw = cmd_stdout("/usr/bin/vm_stat", &[]).unwrap_or_default();
        let swap_raw = cmd_stdout("/usr/sbin/sysctl", &["-n", "vm.swapusage"]).unwrap_or_default();
        snap.memory = sample_memory(&vm_stat_raw, &swap_raw);
        if features.network {
            let net_raw = cmd_stdout("/usr/sbin/netstat", &["-ibn"]).unwrap_or_default();
            network::sample_network_traffic(&net_raw, &mut snap.network);
        } else {
            snap.network.rx_bytes_per_sec = 0.0;
            snap.network.tx_bytes_per_sec = 0.0;
        }
    }

    if features.network {
        network::copy_cached_diagnostics(&mut snap.network);
    }

    let (self_cost, agents, agent_sample) =
        PILL_PROC_CACHE.get_or_refresh(Duration::from_secs(6), sample_pill_processes);
    snap.self_cost = self_cost;
    snap.agents = if features.agents { agents } else { Vec::new() };
    snap.agent_sample = if features.agents { agent_sample } else { None };
    if !features.volume {
        snap.audio.camera_in_use = false;
        snap.audio.mic_in_use_by = None;
        snap.audio.input_muted = false;
        snap.audio.now_playing = None;
    }

    if let Some(pkg_w) = crate::smc::get_system_power_watts() {
        snap.silicon_power.package_watts = round1(pkg_w);
    }

    snap
}

pub fn trim_caches_for_collapsed(keep_ai_tokens: bool, keep_ports: bool) {
    EXTRAS_CACHE.trim_to_pill(current_enabled_features().agents, keep_ai_tokens);
    developer_tools::clear_expanded_caches(keep_ai_tokens);
    // Storage caches stay: a few KB that cost `brew`, `system_profiler` and a
    // full walk of the cache directories to rebuild.
    network::clear_expanded_caches();
    audio::clear_expanded_caches();
    devices::clear_caches();
    if !keep_ports {
        crate::ports::clear_caches();
    }
    crate::proc_info::trim_caches();
}

pub fn collect_system_extras() -> SystemExtrasSnapshot {
    collect_system_extras_scoped(ExtrasSections::all())
}

pub fn collect_system_extras_scoped(sections: ExtrasSections) -> SystemExtrasSnapshot {
    let scope = if sections == ExtrasSections::all() {
        ExtrasScope::Full
    } else {
        ExtrasScope::Scoped(sections)
    };
    EXTRAS_CACHE.get(scope, |prior| {
        collect_system_extras_uncached(prior, sections)
    })
}

/// Just the fields the Prometheus / CSV exporters read. A fresh full snapshot
/// is reused; otherwise a partial one is collected without touching the shared
/// cache, so partial data can never satisfy a full request.
pub fn collect_metrics_extras(include_agents_and_tokens: bool) -> SystemExtrasSnapshot {
    if let Some(full) = EXTRAS_CACHE.fresh(ExtrasScope::Full) {
        return full;
    }
    let memsize_bytes = physical_memory_bytes();
    let mut snap = default_extras_snapshot(memsize_bytes);
    std::thread::scope(|s| {
        let disk_h = s.spawn(sample_root_disk_metrics);
        let power_h = s.spawn(devices::collect_silicon_power_and_pressure);
        let agents_h = include_agents_and_tokens.then(|| {
            s.spawn(|| {
                let ps = crate::proc_info::shared_ps_snapshot().unwrap_or_default();
                let ports = ports::cached_listening_ports_snapshot();
                detect_ai_agents_fast(&ps, &ports)
            })
        });
        let tokens_h =
            include_agents_and_tokens.then(|| s.spawn(developer_tools::collect_ai_token_usage));

        snap.memory = native_sample_memory(memsize_bytes).unwrap_or_else(|| {
            let vm = cmd_stdout("/usr/bin/vm_stat", &[]).unwrap_or_default();
            let swap = cmd_stdout("/usr/sbin/sysctl", &["-n", "vm.swapusage"]).unwrap_or_default();
            sample_memory(&vm, &swap)
        });
        if !network::sample_network_traffic_native(&mut snap.network) {
            let net = cmd_stdout("/usr/sbin/netstat", &["-ibn"]).unwrap_or_default();
            network::sample_network_traffic(&net, &mut snap.network);
        }
        if let Ok(disk) = disk_h.join() {
            snap.disk = disk;
        }
        if let Ok((power, pressure)) = power_h.join() {
            snap.silicon_power = power;
            snap.thermal_pressure = pressure;
        }
        if let Some(Ok(agents)) = agents_h.map(|h| h.join()) {
            snap.agents = agents;
        }
        if let Some(Ok(tokens)) = tokens_h.map(|h| h.join()) {
            snap.ai_token_usage = tokens;
        }
    });
    snap
}

/// Token usage, agent sessions, and local models only; skips every unrelated
/// collector `collect_system_extras` runs.
pub fn collect_ai_usage_snapshot() -> (
    developer_tools::AiTokenUsageSummary,
    Vec<AgentSessionItem>,
    Vec<OllamaModelItem>,
) {
    if let Some(full) = EXTRAS_CACHE.fresh(ExtrasScope::Full) {
        return (full.ai_token_usage, full.agents, full.ollama_models);
    }
    std::thread::scope(|s| {
        let tokens_h = s.spawn(developer_tools::collect_ai_token_usage);
        let models_h = s.spawn(developer_tools::collect_ollama_models);
        let ps = crate::proc_info::shared_ps_snapshot().unwrap_or_default();
        let ports = ports::list_listening_ports_fast().unwrap_or_default();
        let agents = developer_tools::detect_ai_agents(&ps, &ports);
        (
            tokens_h.join().unwrap_or_default(),
            agents,
            models_h.join().unwrap_or_default(),
        )
    })
}

fn collect_storage_section(
    enabled: bool,
    deep: bool,
    prior: Option<&SystemExtrasSnapshot>,
) -> (
    Vec<RebuildableCacheItem>,
    SsdHealthMetrics,
    u32,
    HomebrewOutdatedInfo,
) {
    if !enabled {
        return (
            Vec::new(),
            SsdHealthMetrics::default(),
            0,
            HomebrewOutdatedInfo::default(),
        );
    }
    if deep {
        return (
            storage::scan_rebuildable_caches(),
            storage::collect_ssd_health(),
            count_apfs_snapshots(),
            storage::collect_homebrew_outdated(),
        );
    }
    if let Some(p) = prior {
        (
            p.caches.clone(),
            p.ssd_health.clone(),
            p.disk.apfs_snapshots_count,
            p.homebrew_outdated.clone(),
        )
    } else {
        (
            Vec::new(),
            SsdHealthMetrics::default(),
            0,
            HomebrewOutdatedInfo::default(),
        )
    }
}

fn collect_network_section(
    enabled: bool,
    deep: bool,
    memsize_bytes: u64,
    prior: Option<&SystemExtrasSnapshot>,
) -> NetworkSnapshot {
    if !enabled {
        return NetworkSnapshot::default();
    }
    if deep {
        return network::collect_network_snapshot();
    }
    let mut net = prior
        .map(|p| p.network.clone())
        .unwrap_or_else(|| default_extras_snapshot(memsize_bytes).network);
    if !network::sample_network_traffic_native(&mut net) {
        let raw = cmd_stdout("/usr/sbin/netstat", &["-ibn"]).unwrap_or_default();
        network::sample_network_traffic(&raw, &mut net);
    }
    network::copy_cached_diagnostics(&mut net);
    net
}

fn collect_runtimes_section(
    features: &EnabledFeatures,
    agents_deep: bool,
    containers_section: bool,
    prior: Option<&SystemExtrasSnapshot>,
) -> (Vec<OllamaModelItem>, Vec<ContainerItem>) {
    let models = if !features.agents {
        Vec::new()
    } else if agents_deep {
        developer_tools::collect_ollama_models()
    } else {
        prior.map(|p| p.ollama_models.clone()).unwrap_or_default()
    };
    let containers = if !(features.agents || features.ports) {
        Vec::new()
    } else if containers_section {
        developer_tools::collect_containers()
    } else {
        prior.map(|p| p.containers.clone()).unwrap_or_default()
    };
    (models, containers)
}

fn collect_host_section(
    features: &EnabledFeatures,
    system_host: bool,
    ai_tokens: bool,
    prior: Option<&SystemExtrasSnapshot>,
) -> (Vec<LaunchAgentItem>, QuickSwitchState, AiTokenUsageSummary) {
    let (launch_agents, quick_switches) = if !features.system {
        (Vec::new(), QuickSwitchState::default())
    } else if system_host {
        (
            developer_tools::collect_launch_agents(),
            developer_tools::read_quick_switch_state(),
        )
    } else if let Some(p) = prior {
        (p.launch_agents.clone(), p.quick_switches.clone())
    } else {
        (Vec::new(), QuickSwitchState::default())
    };

    let tokens = if !features.agents {
        AiTokenUsageSummary::default()
    } else if ai_tokens {
        developer_tools::collect_ai_token_usage()
    } else {
        prior.map(|p| p.ai_token_usage.clone()).unwrap_or_default()
    };

    (launch_agents, quick_switches, tokens)
}

fn resolve_uncached_listening_ports(
    need_ports: bool,
    sections: ExtrasSections,
) -> Vec<ports::ListeningPort> {
    if !need_ports {
        return Vec::new();
    }
    if sections.agents_deep || sections.containers || sections.network_deep {
        ports::list_listening_ports_fast().unwrap_or_default()
    } else {
        let cached = ports::cached_listening_ports_snapshot();
        if cached.is_empty() {
            ports::list_listening_ports_fast().unwrap_or_default()
        } else {
            cached
        }
    }
}

fn collect_system_extras_uncached(
    prior: Option<&SystemExtrasSnapshot>,
    sections: ExtrasSections,
) -> SystemExtrasSnapshot {
    let memsize_bytes = physical_memory_bytes();
    let features = current_enabled_features();
    let need_ports = features.ports || features.agents || features.apps;
    let blocking_mode = is_swr_blocking_mode();
    let (native_mem, mut disk, (ps_rows, ps_sample), listening_ports) = if blocking_mode {
        std::thread::scope(|s| {
            let disk_handle = s.spawn(sample_root_disk_metrics);
            let ps_handle = s.spawn(sample_ps_rows_native_or_shared);
            let mem = native_sample_memory(memsize_bytes);
            let ports = resolve_uncached_listening_ports(need_ports, sections);
            (
                mem,
                disk_handle
                    .join()
                    .unwrap_or_else(|_| sample_root_disk_metrics()),
                ps_handle.join().unwrap_or_else(|_| (Vec::new(), Err(()))),
                ports,
            )
        })
    } else {
        (
            native_sample_memory(memsize_bytes),
            sample_root_disk_metrics(),
            sample_ps_rows_native_or_shared(),
            resolve_uncached_listening_ports(need_ports, sections),
        )
    };

    let memory = native_mem.unwrap_or_else(|| {
        let vm = cmd_stdout("/usr/bin/vm_stat", &[]).unwrap_or_default();
        let swap = cmd_stdout("/usr/sbin/sysctl", &["-n", "vm.swapusage"]).unwrap_or_default();
        sample_memory(&vm, &swap)
    });

    let self_cost = parse_self_cost_rows(&ps_rows, std::process::id());
    // In blocking CLI/MCP mode the SWR collectors run synchronously, so
    // fanning them out bounds the cold path by the slowest probe. In GUI mode
    // each SWR check returns immediately without blocking.
    let (
        (caches, ssd_health, apfs_snapshots_count, homebrew_outdated),
        (agents, orphaned_servers, audio),
        network,
        (silicon_power, thermal_pressure),
        (ollama_models, containers),
        (launch_agents, quick_switches, ai_token_usage),
    ) = if is_swr_blocking_mode() {
        std::thread::scope(|s| {
            let storage_h =
                s.spawn(|| collect_storage_section(features.system, sections.storage_deep, prior));
            let procs_h = s.spawn(|| {
                (
                    if features.agents {
                        developer_tools::detect_ai_agents_from_rows(&ps_rows, &listening_ports)
                    } else {
                        Vec::new()
                    },
                    if features.apps {
                        developer_tools::detect_orphaned_dev_servers_from_rows(
                            &ps_rows,
                            &listening_ports,
                        )
                    } else {
                        Vec::new()
                    },
                    if features.volume {
                        audio::collect_audio_snapshot_scoped(
                            &ps_rows,
                            sections.audio_deep,
                            prior.map(|p| &p.audio),
                        )
                    } else {
                        AudioSnapshot::default()
                    },
                )
            });
            let network_h = s.spawn(|| {
                collect_network_section(
                    features.network,
                    sections.network_deep,
                    memsize_bytes,
                    prior,
                )
            });
            let runtimes_h = s.spawn(|| {
                collect_runtimes_section(
                    &features,
                    sections.agents_deep,
                    sections.containers,
                    prior,
                )
            });
            let host_h = s.spawn(|| {
                collect_host_section(&features, sections.system_host, sections.ai_tokens, prior)
            });
            let power = if sections.system_host {
                devices::collect_silicon_power_and_pressure()
            } else {
                devices::collect_package_watts_and_pressure(prior.map(|p| &p.silicon_power))
            };
            (
                storage_h.join().unwrap_or_default(),
                procs_h.join().unwrap_or_default(),
                network_h.join().unwrap_or_default(),
                power,
                runtimes_h.join().unwrap_or_default(),
                host_h.join().unwrap_or_default(),
            )
        })
    } else {
        let storage_res = collect_storage_section(features.system, sections.storage_deep, prior);
        let procs_res = (
            if features.agents {
                developer_tools::detect_ai_agents_from_rows(&ps_rows, &listening_ports)
            } else {
                Vec::new()
            },
            if features.apps {
                developer_tools::detect_orphaned_dev_servers_from_rows(&ps_rows, &listening_ports)
            } else {
                Vec::new()
            },
            if features.volume {
                audio::collect_audio_snapshot_scoped(
                    &ps_rows,
                    sections.audio_deep,
                    prior.map(|p| &p.audio),
                )
            } else {
                AudioSnapshot::default()
            },
        );
        let network_res = collect_network_section(
            features.network,
            sections.network_deep,
            memsize_bytes,
            prior,
        );
        let power_res = if sections.system_host {
            devices::collect_silicon_power_and_pressure()
        } else {
            devices::collect_package_watts_and_pressure(prior.map(|p| &p.silicon_power))
        };
        let runtimes_res =
            collect_runtimes_section(&features, sections.agents_deep, sections.containers, prior);
        let host_res =
            collect_host_section(&features, sections.system_host, sections.ai_tokens, prior);
        (
            storage_res,
            procs_res,
            network_res,
            power_res,
            runtimes_res,
            host_res,
        )
    };
    disk.apfs_snapshots_count = apfs_snapshots_count;
    let worktrees = if features.agents && sections.agents_deep {
        developer_tools::collect_git_worktrees(&agents)
    } else if features.agents {
        prior.map(|p| p.worktrees.clone()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let agent_sample = features.agents.then_some(ps_sample);
    PILL_PROC_CACHE.store((self_cost.clone(), agents.clone(), agent_sample));

    SystemExtrasSnapshot {
        memory,
        disk,
        caches,
        self_cost,
        network,
        agents,
        agent_sample,
        audio,
        orphaned_servers,
        thermal_pressure,
        silicon_power,
        ssd_health,
        ollama_models,
        containers,
        launch_agents,
        quick_switches,
        ai_token_usage,
        homebrew_outdated,
        worktrees,
    }
}

fn compute_vm_paging_rates(pageins: u64, swapouts: u64) -> (f64, f64) {
    let state = VM_PAGING_STATE.get_or_init(|| Mutex::new(None));
    let mut rates = (0.0, 0.0);
    if let Ok(mut guard) = state.lock() {
        let now = Instant::now();
        if let Some((prev_time, prev_pi, prev_so)) = *guard {
            let dt = now.duration_since(prev_time).as_secs_f64();
            if dt >= 0.2 {
                rates = (
                    round1(pageins.saturating_sub(prev_pi) as f64 / dt),
                    round1(swapouts.saturating_sub(prev_so) as f64 / dt),
                );
            }
        }
        *guard = Some((now, pageins, swapouts));
    }
    rates
}

fn parse_vm_stat_with_paging(
    memsize_bytes: u64,
    vm_stat_raw: &str,
    swap_raw: &str,
) -> (MemoryMetrics, u64, u64) {
    let mut page_size: u64 = 16384;
    let mut active_pages: u64 = 0;
    let mut wired_pages: u64 = 0;
    let mut compressed_pages: u64 = 0;
    let mut pageins: u64 = 0;
    let mut swapouts: u64 = 0;

    for line in vm_stat_raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Mach Virtual Memory Statistics: (page size of ") {
            if let Some(num) = rest.split_whitespace().next() {
                if let Ok(ps) = num.parse::<u64>() {
                    page_size = ps;
                }
            }
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let count = v.trim().trim_end_matches('.').parse::<u64>().unwrap_or(0);
            match k.trim() {
                "Pages active" => active_pages = count,
                "Pages wired down" => wired_pages = count,
                "Pages occupied by compressor" => compressed_pages = count,
                "Pageins" => pageins = count,
                "Swapouts" => swapouts = count,
                _ => {}
            }
        }
    }

    let swap_used_mb = parse_swap_used_mb(swap_raw);
    let metrics = build_memory_metrics(
        memsize_bytes,
        active_pages * page_size,
        wired_pages * page_size,
        compressed_pages * page_size,
        swap_used_mb,
        (0.0, 0.0),
    );
    (metrics, pageins, swapouts)
}

#[cfg(test)]
pub(crate) fn parse_vm_stat_and_mem(
    memsize_bytes: u64,
    vm_stat_raw: &str,
    swap_raw: &str,
) -> MemoryMetrics {
    parse_vm_stat_with_paging(memsize_bytes, vm_stat_raw, swap_raw).0
}

fn parse_swap_used_mb(swap_raw: &str) -> f64 {
    if let Some((_, after_used)) = swap_raw.split_once("used = ") {
        if let Some(tok) = after_used.split_whitespace().next() {
            if let Some(num) = tok.strip_suffix('M') {
                return num.parse::<f64>().unwrap_or(0.0);
            }
            if let Some(num) = tok.strip_suffix('G') {
                return num.parse::<f64>().unwrap_or(0.0) * 1024.0;
            }
        }
    }
    0.0
}

#[derive(Clone, Debug)]
pub(super) struct PsRow {
    pid: u32,
    ppid: u32,
    etime: String,
    pcpu: f64,
    rss_kb: u64,
    comm: String,
}

pub(super) fn parse_ps_rows(ps_raw: &str) -> Vec<PsRow> {
    let mut rows = Vec::new();
    for line in ps_raw.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        let Some((pid_s, rest1)) = split_token(s) else {
            continue;
        };
        let Some((ppid_s, rest2)) = split_token(rest1) else {
            continue;
        };
        let Some((mut etime_s, mut rest3)) = split_token(rest2) else {
            continue;
        };
        // The shared table carries a process-state column before etime;
        // elapsed times always contain ':', states never do.
        if !etime_s.contains(':') {
            let Some((real_etime, after)) = split_token(rest3) else {
                continue;
            };
            etime_s = real_etime;
            rest3 = after;
        }
        let Some((pcpu_s, rest4)) = split_token(rest3) else {
            continue;
        };
        let Some((rss_s, comm_s)) = split_token(rest4) else {
            continue;
        };
        let (Ok(pid), Ok(ppid), Ok(pcpu), Ok(rss_kb)) = (
            pid_s.parse::<u32>(),
            ppid_s.parse::<u32>(),
            pcpu_s.parse::<f64>(),
            rss_s.parse::<u64>(),
        ) else {
            continue;
        };
        let comm = comm_s.trim().to_string();
        if !comm.is_empty() {
            rows.push(PsRow {
                pid,
                ppid,
                etime: etime_s.to_string(),
                pcpu,
                rss_kb,
                comm,
            });
        }
    }
    rows
}

pub(super) fn split_token(input: &str) -> Option<(&str, &str)> {
    let s = input.trim_start();
    let idx = s.find(char::is_whitespace)?;
    Some((&s[..idx], s[idx..].trim_start()))
}

fn parse_self_cost_rows(rows: &[PsRow], self_pid: u32) -> SelfCostMetrics {
    for row in rows {
        if row.pid == self_pid {
            return SelfCostMetrics {
                cpu_percent: round1(row.pcpu),
                memory_mb: round1(row.rss_kb as f64 / 1024.0),
            };
        }
    }
    SelfCostMetrics {
        cpu_percent: 0.0,
        memory_mb: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vm_stat_and_swap_accurately() {
        let vm_stat = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                   259046.
Pages active:                                 980096.
Pages wired down:                            1789948.
Pages occupied by compressor:                 131072.
";
        let swap = "total = 2048.00M  used = 512.00M  free = 1536.00M  (encrypted)";
        let mem = parse_vm_stat_and_mem(68_719_476_736, vm_stat, swap);
        assert_eq!(mem.total_gb, 64.0);
        assert_eq!(mem.app_gb, 15.0);
        assert_eq!(mem.wired_gb, 27.3);
        assert_eq!(mem.compressed_gb, 2.0);
        assert_eq!(mem.swap_used_mb, 512.0);
        assert_eq!(mem.pressure_level, "ok");
    }

    #[test]
    #[ignore = "opt-in host diagnostic: reads macOS sensors and system services"]
    fn collect_system_extras_completes_within_latency_budget() {
        let start = Instant::now();
        let _snap = collect_system_extras();
        let elapsed_ms = start.elapsed().as_millis();
        assert!(
            elapsed_ms < 1200,
            "collect_system_extras() took {elapsed_ms}ms, exceeding 1200ms budget"
        );
    }

    #[test]
    fn extras_cache_coalesces_scopes_and_invalidation() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = ExtrasCache::new();
        let fetches = AtomicUsize::new(0);
        let call = |scope| {
            cache.get(scope, |_| {
                fetches.fetch_add(1, Ordering::SeqCst);
                default_extras_snapshot(0)
            })
        };
        call(ExtrasScope::Pill);
        // A repeated pill call reuses the fresh pill entry.
        call(ExtrasScope::Pill);
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
        // Pill-only data can never mask a full request.
        call(ExtrasScope::Full);
        assert_eq!(fetches.load(Ordering::SeqCst), 2);
        // A full entry satisfies either scope.
        call(ExtrasScope::Pill);
        call(ExtrasScope::Full);
        assert_eq!(fetches.load(Ordering::SeqCst), 2);
        cache.invalidate();
        call(ExtrasScope::Pill);
        assert_eq!(fetches.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn extras_cache_runs_one_collector_for_concurrent_callers() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = std::sync::Arc::new(ExtrasCache::new());
        let fetches = std::sync::Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let cache = cache.clone();
            let fetches = fetches.clone();
            handles.push(std::thread::spawn(move || {
                cache.get(ExtrasScope::Full, |_| {
                    fetches.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(50));
                    default_extras_snapshot(0)
                })
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn extras_cache_latest_snapshot_does_not_block_during_fetch() {
        let cache = std::sync::Arc::new(ExtrasCache::new());
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let worker = {
            let cache = cache.clone();
            std::thread::spawn(move || {
                cache.get(ExtrasScope::Full, |_| {
                    started_tx.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(150));
                    default_extras_snapshot(0)
                })
            })
        };
        started_rx.recv().unwrap();
        let start = Instant::now();
        assert!(cache.peek_latest().is_none());
        assert!(
            start.elapsed() < Duration::from_millis(20),
            "peek_latest waited behind an in-flight collection"
        );
        worker.join().unwrap();
        assert!(cache.peek_latest().is_some());
    }

    #[test]
    fn extras_cache_invalidation_during_fetch_discards_the_stale_result() {
        let cache = ExtrasCache::new();
        cache.get(ExtrasScope::Full, |_| {
            cache.invalidate();
            default_extras_snapshot(0)
        });
        assert!(cache.peek_latest().is_none());
    }

    #[test]
    fn a_hung_command_is_killed_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("survived");
        let script = format!(
            "(sleep 1; touch '{}') & echo partial; sleep 30",
            marker.display()
        );
        let start = Instant::now();
        let out = cmd_stdout_within("/bin/sh", &["-c", &script], Duration::from_millis(300));
        assert_eq!(out, None);
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1_200));
        assert!(!marker.exists(), "a child of the hung command kept running");
    }

    #[test]
    fn a_finished_command_keeps_its_whole_output() {
        let script = "i=0; while [ $i -lt 20000 ]; do echo 0123456789; i=$((i+1)); done; exit 3";
        let out = cmd_stdout("/bin/sh", &["-c", script]).unwrap();
        assert_eq!(out.len(), 20_000 * 11);
        assert_eq!(cmd_stdout("/usr/bin/false", &[]), None);
        assert_eq!(cmd_stdout("/usr/bin/true", &[]).as_deref(), Some(""));
    }

    #[test]
    fn extras_cache_trim_during_fetch_discards_the_untrimmed_result() {
        let cache = ExtrasCache::new();
        cache.get(ExtrasScope::Full, |_| {
            cache.trim_to_pill(false, false);
            default_extras_snapshot(0)
        });
        assert!(cache.peek_latest().is_none());
    }

    #[test]
    fn swr_cache_never_serves_a_fetch_that_straddles_an_invalidation_as_fresh() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

        type Reset = fn(&'static SwrCache<u32>);
        static INVALIDATED: SwrCache<u32> = SwrCache::new();
        static CLEARED: SwrCache<u32> = SwrCache::new();
        static STORED: SwrCache<u32> = SwrCache::new();
        let cases: [(&'static SwrCache<u32>, Reset, u32); 3] = [
            (&INVALIDATED, |c| c.invalidate(), 2),
            (&CLEARED, |c| c.clear(), 2),
            (&STORED, |c| c.store(7), 7),
        ];
        const TTL: Duration = Duration::from_secs(60);
        for (cache, reset, expected) in cases {
            let running = Arc::new(AtomicUsize::new(0));
            let overlaps = Arc::new(AtomicUsize::new(0));
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let old_running = running.clone();
            cache.get_or_refresh(TTL, move || {
                old_running.fetch_add(1, Ordering::SeqCst);
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                old_running.fetch_sub(1, Ordering::SeqCst);
                1
            });
            started_rx.recv().unwrap();
            reset(cache);

            let refresh = || {
                let (running, overlaps) = (running.clone(), overlaps.clone());
                cache.get_or_refresh(TTL, move || {
                    overlaps.fetch_add(running.load(Ordering::SeqCst), Ordering::SeqCst);
                    2
                })
            };
            refresh();
            std::thread::sleep(Duration::from_millis(20));
            release_tx.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && refresh() != expected {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(refresh(), expected);
            assert_eq!(overlaps.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn parses_ps_rows_with_and_without_state_column() {
        let rows = parse_ps_rows(
            "  10     1  14:22   4.5  2048 /usr/local/bin/claude\n  11    10 Ss+  1-02:03:04  1.5  1024 /bin/zsh\n",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].pid, rows[0].ppid), (10, 1));
        assert_eq!(rows[0].etime, "14:22");
        assert_eq!((rows[1].pid, rows[1].ppid), (11, 10));
        assert_eq!(rows[1].etime, "1-02:03:04");
        assert_eq!(rows[1].comm, "/bin/zsh");
    }

    #[test]
    fn swr_cache_blocking_mode_populates_synchronously_on_cold_read() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static BLOCKING_CELL: OnceLock<Mutex<SwrEntry<u32>>> = OnceLock::new();
        static ASYNC_CELL: OnceLock<Mutex<SwrEntry<u32>>> = OnceLock::new();

        let blocking_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let bc = blocking_calls.clone();
        let val = get_or_refresh_swr_with_mode(
            &BLOCKING_CELL,
            Duration::from_secs(60),
            true,
            move || {
                bc.fetch_add(1, Ordering::SeqCst);
                42
            },
        );
        assert_eq!(val, 42);
        assert_eq!(blocking_calls.load(Ordering::SeqCst), 1);

        let bc2 = blocking_calls.clone();
        let cached = get_or_refresh_swr_with_mode(
            &BLOCKING_CELL,
            Duration::from_secs(60),
            true,
            move || {
                bc2.fetch_add(1, Ordering::SeqCst);
                99
            },
        );
        assert_eq!(cached, 42);
        assert_eq!(blocking_calls.load(Ordering::SeqCst), 1);

        let cold_async =
            get_or_refresh_swr_with_mode(&ASYNC_CELL, Duration::from_secs(60), false, || 77);
        assert_eq!(cold_async, 0);
    }

    #[test]
    #[ignore = "opt-in host diagnostic: reads macOS sensors and system services"]
    fn collect_metrics_extras_completes_under_300ms() {
        let _ = collect_metrics_extras(true);
        let start = Instant::now();
        let snap = collect_metrics_extras(true);
        let elapsed_ms = start.elapsed().as_millis();
        assert!(
            elapsed_ms < 300,
            "collect_metrics_extras() took {elapsed_ms}ms, exceeding 300ms budget"
        );
        assert!(snap.memory.total_gb > 0.0);
    }

    #[test]
    #[ignore = "opt-in host diagnostic: reads macOS sensors and system services"]
    fn collect_pill_extras_completes_under_150ms() {
        let _ = collect_pill_extras();
        EXTRAS_CACHE.invalidate();
        let start = Instant::now();
        let snap = collect_pill_extras();
        let elapsed_ms = start.elapsed().as_millis();
        assert!(
            elapsed_ms < 150,
            "collect_pill_extras() took {elapsed_ms}ms, exceeding 150ms budget"
        );
        assert!(snap.memory.total_gb > 0.0);
    }

    #[test]
    fn enabled_features_round_trip_updates_state() {
        let original = current_enabled_features();
        let custom = EnabledFeatures {
            agents: false,
            network: false,
            ..EnabledFeatures::default()
        };
        set_enabled_features(custom);
        assert_eq!(current_enabled_features(), custom);
        set_enabled_features(original);
        assert_eq!(current_enabled_features(), original);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires live macOS host"]
    fn native_memory_sampling_succeeds_on_macos() {
        let memsize = physical_memory_bytes();
        assert!(memsize > 0);
        let mem = native_sample_memory(memsize).expect("native Mach memory sample");
        assert!(mem.total_gb > 0.0);
        assert!(mem.used_gb > 0.0);
        assert!(mem.used_gb <= mem.total_gb);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires live macOS host"]
    fn bench_uid_ps_native_vs_ps_cmd() {
        let _ = crate::proc_info::user_ps_snapshot_native();
        let t0 = Instant::now();
        let native = crate::proc_info::user_ps_snapshot_native().expect("native uid ps");
        let native_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = Instant::now();
        let rows = parse_ps_rows(&native);
        let parse_ms = t1.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "UID ps native: lines={} ({native_ms:.2}ms), parse_ps_rows={parse_ms:.2}ms",
            rows.len()
        );
    }

    #[test]
    fn extras_scope_satisfies_respects_section_coverage() {
        let home = ExtrasSections::core_only();
        let sys = ExtrasSections {
            storage_deep: true,
            system_host: true,
            containers: true,
            ..ExtrasSections::core_only()
        };
        let net = ExtrasSections {
            network_deep: true,
            ..ExtrasSections::core_only()
        };

        assert!(ExtrasScope::Scoped(home).satisfies(ExtrasScope::Pill));
        assert!(ExtrasScope::Scoped(home).satisfies(ExtrasScope::Scoped(home)));
        assert!(!ExtrasScope::Scoped(home).satisfies(ExtrasScope::Scoped(sys)));
        assert!(!ExtrasScope::Scoped(sys).satisfies(ExtrasScope::Scoped(net)));
        assert!(ExtrasScope::Full.satisfies(ExtrasScope::Scoped(sys)));
        assert!(ExtrasScope::Full.satisfies(ExtrasScope::Scoped(net)));
        assert!(!ExtrasScope::Pill.satisfies(ExtrasScope::Scoped(home)));
    }

    #[test]
    fn trim_to_pill_only_preserves_pill_and_alert_fields_while_releasing_heavy_tabs() {
        let mut snap = default_extras_snapshot(32 * 1024 * 1024 * 1024);
        snap.memory.used_gb = 18.4;
        snap.disk.free_gb = 120.5;
        snap.silicon_power.package_watts = 14.2;
        snap.network.rx_bytes_per_sec = 42_000.0;
        snap.audio.mic_in_use_by = Some("zoom.us".into());
        snap.audio.input_muted = true;
        snap.audio.camera_in_use = true;
        snap.caches.push(RebuildableCacheItem {
            id: "cargo".into(),
            label: "Cargo target".into(),
            path: "/tmp/target".into(),
            size_mb: 1024.0,
            age_days: 3,
        });
        snap.containers.push(ContainerItem {
            id: "c1".into(),
            name: "db".into(),
            image: "postgres".into(),
            status: "running".into(),
            ports: "5432".into(),
            runtime: "docker".into(),
        });
        snap.agents.push(AgentSessionItem {
            session_id: "s1".into(),
            agent_name: "Claude".into(),
            primary_pid: 42,
            process_count: 1,
            status: "active".into(),
            cpu_percent: 4.5,
            memory_mb: 120.0,
            uptime: "12s".into(),
            ports: vec![3000],
            children: Vec::new(),
            project_path: Some("/tmp".into()),
            git_branch: None,
            last_tool: None,
        });
        snap.ai_token_usage.window_5h_tokens = 150_000;
        snap.ai_token_usage.estimated_cost_usd_1h = Some(1.25);
        snap.ai_token_usage.by_model.push(AiModelUsageBreakdown {
            model: "sonnet".into(),
            tokens_24h: 150_000,
            cost_usd_24h: Some(1.25),
            unpriced_tokens_24h: 0,
        });

        let mut keep_alerts = snap.clone();
        keep_alerts.trim_to_pill_only(true, true);
        assert_eq!(keep_alerts.memory.used_gb, 18.4);
        assert_eq!(keep_alerts.disk.free_gb, 120.5);
        assert_eq!(keep_alerts.silicon_power.package_watts, 14.2);
        assert_eq!(keep_alerts.network.rx_bytes_per_sec, 42_000.0);
        assert_eq!(keep_alerts.audio.mic_in_use_by.as_deref(), Some("zoom.us"));
        assert!(keep_alerts.audio.input_muted);
        assert!(keep_alerts.audio.camera_in_use);
        assert_eq!(keep_alerts.agents.len(), 1);
        assert_eq!(keep_alerts.ai_token_usage.window_5h_tokens, 150_000);
        assert_eq!(keep_alerts.ai_token_usage.estimated_cost_usd_1h, Some(1.25));
        assert!(keep_alerts.caches.is_empty());
        assert!(keep_alerts.containers.is_empty());
        assert!(keep_alerts.ai_token_usage.by_model.is_empty());

        let mut drop_all = snap;
        drop_all.trim_to_pill_only(false, false);
        assert!(drop_all.agents.is_empty());
        assert_eq!(drop_all.ai_token_usage.window_5h_tokens, 0);
        assert!(drop_all.caches.is_empty());
    }
}
