use crate::island::{self, IslandAlert};
use crate::navigation::{AppTab, TabCounts};
use crate::shell::AppState;
use crate::shortcuts;
use crate::theme::layout_window_size;
use crate::tray;
use rune::{AppHandle, OverlayHandle, OverlayInput, Tray};
use statpulse_core::agent_hooks::{
    self, AgentApprovalRequest, AgentHookSessionState, AgentHookStatus, AgentHooksState,
    resolve_hook_socket_path,
};
use statpulse_core::alerts::AlertEvaluator;
use statpulse_core::app_update::{self, UpdateOffer};
use statpulse_core::application_preferences::adapters::MacLoginItem;
use statpulse_core::application_preferences::cadence;
use statpulse_core::application_preferences::contract::{
    ApplicationPreferenceChange, ApplicationPreferences, ChargeLimitPreferences,
    DynamicIslandDisplayMode, KeepAwakeRules, LayoutDensity, QuickSwitchId,
};
use statpulse_core::application_preferences::preferences::{
    self, ApplicationPreferencesModule, PreferencesStore,
};
use statpulse_core::awake::{AwakeStatus, KeepAwakeManager, RuleConditions, SleepAssertion};
use statpulse_core::charge_policy::{self, ChargePolicyRuntime};
use statpulse_core::clock;
use statpulse_core::fan_actuation::{client, installer};
use statpulse_core::hardware_telemetry::contract::{
    Availability, BatteryReading, FanActuationStatus, FanMode, FanReading,
    HardwareTelemetrySnapshot, ProcessReading, TemperatureReading, TemperatureReadings,
};
use statpulse_core::ports::{self, ListeningPort};
use statpulse_core::power_management;
use statpulse_core::profile_files::{self, ProfileFiles};
use statpulse_core::prometheus_server::PrometheusServerManager;
use statpulse_core::system_extras::{
    self, AgentSessionItem, AiModelUsageBreakdown, AiProjectUsageBreakdown, AiTokenUsageSummary,
    AppAudioItem, AppConnectionItem, AppNetworkUsage, AudioDeviceItem, BatteryHealthVitals,
    BluetoothDeviceItem, ChargerAdapterInfo, ContainerItem, DevicesSnapshot, DiskBenchmarkResult,
    ExtrasSections, GitWorktreeItem, HomebrewOutdatedInfo, LaunchAgentItem, LlmBenchmarkResult,
    MemoryMetrics, NowPlayingItem, OllamaModelItem, OrphanedProcessItem, PortHttpProbe,
    ProcessInspection, RebuildableCacheItem, SelfCostMetrics, SpeedTestResult, SsdHealthMetrics,
    SystemExtrasSnapshot, UsbDeviceItem, UserScriptCommand, WifiDiagnostics,
};
use statpulse_core::telemetry_history::{
    HistorySample, RecordedSessionSummary, SessionComparison, TelemetryHistoryPayload,
    TelemetryHistoryStore,
};
use statpulse_core::thermal_policy::adapters::ProductionFanActuation;
use statpulse_core::thermal_policy::contract::{
    ThermalPolicyMode, ThermalPolicySettings, ThermalRule, ThermalTarget,
};
use statpulse_core::thermal_policy::settings;
use statpulse_core::thermal_policy::state::{
    DirectFanActuationRequest, SettingsStore, ThermalPolicyChange, ThermalPolicyState,
};
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::watch;

const MAX_TRAY_HISTORY_POINTS: usize = 24;
const DISPLAY_SLEEP_CADENCE_FLOOR_MS: u32 = 4_000;
const BATTERY_MISSING_GRACE: Duration = Duration::from_secs(15);

fn adaptive_floor_ms(display_asleep_or_locked: bool) -> u32 {
    if display_asleep_or_locked {
        DISPLAY_SLEEP_CADENCE_FLOOR_MS
    } else {
        0
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn effective_tick_interval_ms(base_ms: u32, display_asleep_or_locked: bool) -> u32 {
    base_ms.max(adaptive_floor_ms(display_asleep_or_locked))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VisibleTickPlan {
    collect_devices: bool,
    collect_ports: bool,
    collect_history_payload: bool,
    collect_sleep_assertions: bool,
}

impl VisibleTickPlan {
    fn for_tick(win_visible: bool, tab: AppTab, tick: u64) -> Self {
        Self {
            collect_devices: win_visible
                && tab == AppTab::Devices
                && (tick == 0 || tick.is_multiple_of(10)),
            collect_ports: win_visible
                && matches!(
                    tab,
                    AppTab::Home | AppTab::Ports | AppTab::Agents | AppTab::Apps
                )
                && tick.is_multiple_of(3),
            collect_history_payload: win_visible
                && matches!(tab, AppTab::Home | AppTab::Fans | AppTab::Network),
            collect_sleep_assertions: win_visible
                && tab == AppTab::Awake
                && (tick == 0 || tick.is_multiple_of(4)),
        }
    }
}

/// Slow collectors a refresh runs: those the tab shows, plus any whose data is still missing so
/// the first visit to their tab is not blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RefreshPlan {
    collect_devices: bool,
    collect_history_payload: bool,
    collect_sleep_assertions: bool,
}

impl RefreshPlan {
    fn for_tab(tab: AppTab, devices_enabled: bool, live: &LiveData) -> Self {
        Self {
            collect_devices: devices_enabled && (tab == AppTab::Devices || live.devices.is_none()),
            collect_history_payload: matches!(tab, AppTab::Home | AppTab::Fans | AppTab::Network),
            collect_sleep_assertions: tab == AppTab::Awake || live.awake.assertions.is_empty(),
        }
    }
}

/// Lets one refresh run at a time. Requests made during a run share a single rerun, which
/// starts after them and so sees the state they asked about.
#[derive(Default)]
struct RefreshGate(Mutex<RefreshState>);

#[derive(Default, PartialEq, Eq)]
enum RefreshState {
    #[default]
    Idle,
    Running,
    RunAgain,
}

impl RefreshGate {
    /// Returns whether the caller must call run_claimed.
    fn claim(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        let idle = *state == RefreshState::Idle;
        *state = if idle {
            RefreshState::Running
        } else {
            RefreshState::RunAgain
        };
        idle
    }

    fn run_claimed(&self, mut refresh: impl FnMut()) {
        struct ResetOnPanic<'a>(&'a RefreshGate);
        impl Drop for ResetOnPanic<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    *self.0.0.lock().unwrap() = RefreshState::Idle;
                }
            }
        }
        let _reset = ResetOnPanic(self);
        loop {
            refresh();
            let mut state = self.0.lock().unwrap();
            if *state == RefreshState::Running {
                *state = RefreshState::Idle;
                return;
            }
            *state = RefreshState::Running;
        }
    }
}

/// Orders samples by when they started, so a slow one cannot replace newer readings.
#[derive(Default)]
struct SampleOrder {
    started: AtomicU64,
    published: AtomicU64,
}

impl SampleOrder {
    fn start(&self) -> u64 {
        self.started.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Call with the live lock held.
    fn publish(&self, sample: u64) -> bool {
        self.published.fetch_max(sample, Ordering::SeqCst) < sample
    }

    fn sample<T>(&self, collect: impl FnOnce() -> T) -> (u64, T) {
        (self.start(), collect())
    }
}

/// One order per collector, because a sample does not always run all of them.
#[derive(Default)]
struct SampleOrders {
    telemetry: SampleOrder,
    extras: SampleOrder,
    ports: SampleOrder,
    devices: SampleOrder,
    assertions: SampleOrder,
}

impl SampleOrders {
    fn publish_extras(&self, live: &mut LiveData, (sample, extras): (u64, SystemExtrasSnapshot)) {
        if self.extras.publish(sample) || live.extras.is_none() {
            live.extras = Some(extras);
        }
    }

    fn publish_ports(&self, live: &mut LiveData, (sample, ports): (u64, Vec<ListeningPort>)) {
        if self.ports.publish(sample) {
            live.open_ports_count = ports.len();
            live.ports = ports;
        }
    }

    fn collect_devices(&self) -> (u64, (DevicesSnapshot, String)) {
        self.devices.sample(|| {
            (
                system_extras::collect_devices_snapshot(),
                system_extras::read_macos_power_mode(),
            )
        })
    }

    fn publish_devices(
        &self,
        live: &mut LiveData,
        (sample, (devices, power_mode)): (u64, (DevicesSnapshot, String)),
    ) {
        if self.devices.publish(sample) {
            live.devices = Some(devices);
            live.macos_power_mode = power_mode;
        }
    }

    /// Reads the status under the live lock, so an older one cannot replace it.
    fn publish_awake(
        &self,
        live: &mut LiveData,
        awake: &Mutex<KeepAwakeManager>,
        assertions: Option<(u64, Vec<SleepAssertion>)>,
    ) {
        if let Some((sample, assertions)) = assertions
            && self.assertions.publish(sample)
        {
            live.awake.assertions = assertions;
        }
        let assertions = std::mem::take(&mut live.awake.assertions);
        live.awake = awake.lock().unwrap().status_without_assertions(assertions);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct UiUpdate {
    animated: bool,
    release_heap: bool,
}

/// The one update waiting for the UI thread. It reads the live data when it runs, so pushes
/// made before then need no update of their own.
#[derive(Default)]
struct PendingUpdate(Mutex<Option<UiUpdate>>);

impl PendingUpdate {
    /// Returns whether the caller must post an update that calls take.
    fn request(&self, update: UiUpdate) -> bool {
        let mut pending = self.0.lock().unwrap();
        let post = pending.is_none();
        let merged = pending.get_or_insert_default();
        merged.animated |= update.animated;
        merged.release_heap |= update.release_heap;
        post
    }

    fn take(&self) -> UiUpdate {
        self.0.lock().unwrap().take().unwrap_or_default()
    }
}

#[derive(Default)]
pub struct NormalWindowSize(Option<(f32, f32)>);

impl NormalWindowSize {
    pub fn remember(&mut self, size: (f32, f32)) {
        self.0 = Some(size);
    }

    fn layout_changed(&mut self, previous: LayoutDensity, next: LayoutDensity) {
        if previous != next {
            self.0 = None;
        }
    }

    fn for_layout(&self, density: LayoutDensity) -> (f32, f32) {
        self.0.unwrap_or_else(|| layout_window_size(density))
    }
}

#[derive(Clone, Debug)]
pub struct LiveData {
    pub preferences: ApplicationPreferences,
    pub policy_settings: ThermalPolicySettings,
    pub telemetry: Option<HardwareTelemetrySnapshot>,
    pub temp_history: Vec<f64>,
    pub extras: Option<SystemExtrasSnapshot>,
    pub awake: AwakeStatus,
    pub agent_hooks: AgentHookStatus,
    pub fan_actuation_status: FanActuationStatus,
    pub open_ports_count: usize,
    pub dust_blast_secs: u32,
    pub focus_remaining_secs: u32,
    pub status_message: Option<String>,
    pub history_window: String,
    pub history_samples: Vec<HistorySample>,
    pub history_comparison: Option<SessionComparison>,
    pub recording_active: bool,
    pub active_recording_samples: usize,
    pub container_logs_target: Option<(String, String)>,
    pub container_logs: Option<String>,
    pub ports: Vec<ListeningPort>,
    pub port_probes: Vec<PortHttpProbe>,
    pub inspected_process: Option<ProcessInspection>,
    pub speed_test: Option<SpeedTestResult>,
    pub speed_test_running: bool,
    pub nvme_benchmark: Option<DiskBenchmarkResult>,
    pub nvme_benchmark_running: bool,
    pub app_connections_target: Option<String>,
    pub app_connections: Vec<AppConnectionItem>,
    pub devices: Option<DevicesSnapshot>,
    pub macos_power_mode: String,
    pub llm_benchmark: Option<LlmBenchmarkResult>,
    pub llm_benchmark_running: bool,
    pub user_scripts: Vec<UserScriptCommand>,
    pub update_offer: Option<UpdateOffer>,
    pub update_checking: bool,
    pub update_preparing: bool,
    pub update_installing: bool,
    pub update_ready_version: Option<String>,
}

impl Default for LiveData {
    fn default() -> Self {
        Self {
            preferences: ApplicationPreferences::default(),
            policy_settings: ThermalPolicySettings::default(),
            telemetry: None,
            temp_history: Vec::new(),
            extras: None,
            awake: AwakeStatus {
                keep_awake_active: false,
                duration_seconds: None,
                remaining_seconds: None,
                assertions: Vec::new(),
                rules: KeepAwakeRules::default(),
                auto_rule_reason: None,
            },
            agent_hooks: AgentHookStatus::default(),
            fan_actuation_status: FanActuationStatus::Unavailable,
            open_ports_count: 0,
            dust_blast_secs: 0,
            focus_remaining_secs: 0,
            status_message: None,
            history_window: "2m".into(),
            history_samples: Vec::new(),
            history_comparison: None,
            recording_active: false,
            active_recording_samples: 0,
            container_logs_target: None,
            container_logs: None,
            ports: Vec::new(),
            port_probes: Vec::new(),
            inspected_process: None,
            speed_test: None,
            speed_test_running: false,
            nvme_benchmark: None,
            nvme_benchmark_running: false,
            app_connections_target: None,
            app_connections: Vec::new(),
            devices: None,
            macos_power_mode: "Automatic".into(),
            llm_benchmark: None,
            llm_benchmark_running: false,
            user_scripts: Vec::new(),
            update_offer: None,
            update_checking: false,
            update_preparing: false,
            update_installing: false,
            update_ready_version: None,
        }
    }
}

impl LiveData {
    pub fn cpu_celsius(&self) -> Option<f64> {
        match &self.telemetry {
            Some(snap) => match &snap.temperatures {
                Availability::Available { value } => value.cpu_celsius,
                _ => None,
            },
            None => None,
        }
    }

    pub fn gpu_celsius(&self) -> Option<f64> {
        match &self.telemetry {
            Some(snap) => match &snap.temperatures {
                Availability::Available { value } => value.gpu_celsius,
                _ => None,
            },
            None => None,
        }
    }

    pub fn fans(&self) -> &[FanReading] {
        match &self.telemetry {
            Some(snap) => match &snap.fans {
                Availability::Available { value } => value.as_slice(),
                _ => &[],
            },
            None => &[],
        }
    }

    pub fn battery(&self) -> Option<&BatteryReading> {
        match &self.telemetry {
            Some(snap) => match &snap.battery {
                Availability::Available { value } => Some(value),
                _ => None,
            },
            None => None,
        }
    }

    pub fn processes(&self) -> &[ProcessReading] {
        match &self.telemetry {
            Some(snap) => match &snap.top_processes {
                Availability::Available { value } => value.as_slice(),
                _ => &[],
            },
            None => &[],
        }
    }

    pub fn sensors(&self) -> &[TemperatureReading] {
        match &self.telemetry {
            Some(snap) => match &snap.temperatures {
                Availability::Available { value } => value.sensors.as_slice(),
                _ => &[],
            },
            None => &[],
        }
    }

    pub fn tab_counts(&self) -> TabCounts {
        TabCounts {
            fans: self.fans().len(),
            apps: self.processes().len(),
            ports: self.open_ports_count,
            agents: self.agent_hooks.sessions.len(),
        }
    }
}

pub fn headless_fixture() -> LiveData {
    let mut extras = SystemExtrasSnapshot::default();
    let captured_at = clock::now_unix_ms();
    extras.network.counter_sample = Some(Ok(captured_at));
    extras.network.wifi_sample = Some(Ok(captured_at));
    extras.network.tailscale_sample = Some(Ok(captured_at));
    extras.network.tunnel_sample = Some(Ok(captured_at));
    extras.agent_sample = Some(Ok(captured_at));
    extras.memory = MemoryMetrics {
        total_gb: 36.0,
        used_gb: 21.4,
        app_gb: 14.2,
        wired_gb: 4.1,
        compressed_gb: 3.1,
        swap_used_mb: 128.0,
        pressure_level: "nominal".into(),
        page_ins_per_sec: 1.2,
        swap_outs_per_sec: 0.0,
    };
    extras.disk.total_gb = 994.7;
    extras.disk.used_gb = 542.3;
    extras.disk.free_gb = 452.4;
    extras.disk.used_percent = 55;
    extras.disk.apfs_snapshots_count = 3;
    extras.disk.strict_free_gb = 428.1;
    extras.disk.purgeable_gb = 24.3;
    extras.ssd_health = SsdHealthMetrics {
        smart_status: "Verified".into(),
        wear_used_percent: Some(3),
        data_written_tb: Some(18.4),
        device_model: "APPLE SSD AP1024Z".into(),
    };
    extras.caches = vec![
        RebuildableCacheItem {
            id: "cargo".into(),
            label: "Cargo Registry Cache".into(),
            path: "~/Library/Caches/cargo".into(),
            size_mb: 1480.0,
            age_days: 12,
        },
        RebuildableCacheItem {
            id: "derived".into(),
            label: "Xcode DerivedData".into(),
            path: "~/Library/Developer/Xcode/DerivedData".into(),
            size_mb: 4210.0,
            age_days: 35,
        },
    ];
    extras.orphaned_servers = vec![OrphanedProcessItem {
        pid: 9812,
        name: "vite".into(),
        command: "node ./node_modules/.bin/vite --port 5173".into(),
        cpu_percent: 0.2,
        memory_mb: 146.0,
        port: Some(5173),
        start_sec: 0,
    }];
    extras.containers = vec![ContainerItem {
        id: "c1a2b3".into(),
        name: "postgres-dev".into(),
        image: "postgres:16-alpine".into(),
        status: "Up 3 hours".into(),
        ports: "5432->5432/tcp".into(),
        runtime: "docker".into(),
    }];
    extras.launch_agents = vec![LaunchAgentItem {
        label: "com.homebrew.mxcl.postgresql".into(),
        plist_path: "~/Library/LaunchAgents/homebrew.mxcl.postgresql.plist".into(),
        program: "/opt/homebrew/opt/postgresql/bin/postgres".into(),
        scope: "User".into(),
        signed: true,
        authority: Some("Homebrew".into()),
        binary_exists: true,
        enabled: true,
    }];
    extras.network.interface = "en0".into();
    extras.network.local_ip = "192.168.1.42".into();
    extras.network.rx_bytes_per_sec = 485_200.0;
    extras.network.tx_bytes_per_sec = 92_400.0;
    extras.network.total_rx_gb = 2.41;
    extras.network.total_tx_gb = 0.68;
    extras.network.latency_ms = Some(14.2);
    extras.network.jitter_ms = Some(1.8);
    extras.network.packet_loss_percent = Some(0.0);
    extras.network.wifi = WifiDiagnostics {
        channel: "149 (5 GHz, 80 MHz)".into(),
        phy_mode: "802.11ax (Wi-Fi 6)".into(),
        security: "WPA3 Personal".into(),
        tx_rate_mbps: Some(1201),
        mcs_index: Some(11),
        rssi_dbm: Some(-52),
        noise_dbm: Some(-91),
        snr_db: Some(39),
    };
    extras.network.top_net_apps = vec![
        AppNetworkUsage {
            name: "cargo".into(),
            rx_bytes_per_sec: 320_000.0,
            tx_bytes_per_sec: 48_000.0,
        },
        AppNetworkUsage {
            name: "Safari".into(),
            rx_bytes_per_sec: 140_000.0,
            tx_bytes_per_sec: 32_000.0,
        },
    ];
    extras.network.custom_hosts = vec![
        "127.0.0.1 api.local".into(),
        "127.0.0.1 studio.local".into(),
    ];
    extras.self_cost = SelfCostMetrics {
        cpu_percent: 0.4,
        memory_mb: 24.6,
    };
    extras.thermal_pressure = "nominal".into();
    extras.silicon_power.cpu_watts = 8.4;
    extras.silicon_power.gpu_watts = 2.1;
    extras.silicon_power.ane_watts = 0.3;
    extras.silicon_power.dram_watts = 1.8;
    extras.silicon_power.package_watts = 12.6;
    extras.silicon_power.e_cluster_mhz = 1860;
    extras.silicon_power.p_cluster_mhz = 3240;
    extras.silicon_power.gpu_mhz = 920;
    extras.silicon_power.dram_bw_gbps = 48.6;
    extras.homebrew_outdated = HomebrewOutdatedInfo {
        count: 8,
        packages: [
            "ripgrep",
            "bat",
            "gstreamer",
            "python@3.13",
            "aws-session-manager-plugin",
            "homebrew/cask-versions/microsoft-remote-desktop-beta",
            "openssl@3",
            "postgresql@16",
        ]
        .map(str::to_owned)
        .to_vec(),
    };

    extras.audio.output_volume = 62;
    extras.audio.input_volume = 70;
    extras.audio.output_muted = false;
    extras.audio.input_muted = false;
    extras.audio.now_playing = Some(NowPlayingItem {
        app: "Spotify".into(),
        title: "Midnight City".into(),
        artist: "M83".into(),
        playing: true,
    });
    extras.audio.output_devices = vec![
        AudioDeviceItem {
            id: 42,
            name: "MacBook Pro Speakers".into(),
            is_input: false,
            is_output: true,
            is_default_output: true,
            is_default_input: false,
        },
        AudioDeviceItem {
            id: 43,
            name: "AirPods Pro".into(),
            is_input: false,
            is_output: true,
            is_default_output: false,
            is_default_input: false,
        },
    ];
    extras.audio.input_devices = vec![
        AudioDeviceItem {
            id: 44,
            name: "MacBook Pro Microphone".into(),
            is_input: true,
            is_output: false,
            is_default_output: false,
            is_default_input: true,
        },
        AudioDeviceItem {
            id: 45,
            name: "Studio Display Mic".into(),
            is_input: true,
            is_output: false,
            is_default_output: false,
            is_default_input: false,
        },
    ];
    extras.audio.mixer_supported = true;
    extras.audio.app_sessions = vec![
        AppAudioItem {
            pid: 5120,
            object_id: 101,
            name: "Spotify".into(),
            volume: 0.78,
            muted: false,
        },
        AppAudioItem {
            pid: 5340,
            object_id: 102,
            name: "zoom.us".into(),
            volume: 0.90,
            muted: false,
        },
    ];

    extras.agents = vec![
        AgentSessionItem {
            agent_name: "Claude Code".into(),
            primary_pid: 6120,
            process_count: 2,
            cpu_percent: 6.4,
            memory_mb: 342.0,
            uptime: "42m".into(),
            ports: vec![1420],
            children: vec!["cargo".into(), "node".into()],
            session_id: "claude-01".into(),
            project_path: Some("/Users/beowulf/work/statpulse".into()),
            git_branch: Some("feat/rune".into()),
            status: "working".into(),
            last_tool: Some("Edit".into()),
        },
        AgentSessionItem {
            agent_name: "Codex".into(),
            primary_pid: 6450,
            process_count: 1,
            cpu_percent: 1.2,
            memory_mb: 198.0,
            uptime: "18m".into(),
            ports: Vec::new(),
            children: Vec::new(),
            session_id: "codex-02".into(),
            project_path: Some("/Users/beowulf/work/notes".into()),
            git_branch: Some("main".into()),
            status: "idle".into(),
            last_tool: Some("Read".into()),
        },
    ];
    extras.ollama_models = vec![OllamaModelItem {
        name: "qwen2.5-coder:14b".into(),
        id: "ol-14b".into(),
        size_gb: 8.9,
        processor: "100% GPU".into(),
        until: "4 minutes from now".into(),
        runtime: "Ollama".into(),
    }];
    extras.ai_token_usage = AiTokenUsageSummary {
        window_1h_tokens: 184_200,
        window_5h_tokens: 612_000,
        window_24h_tokens: 2_410_000,
        window_7d_tokens: 9_850_000,
        input_tokens_24h: 1_920_000,
        output_tokens_24h: 490_000,
        cache_read_tokens_24h: 1_310_000,
        cache_write_tokens_24h: 210_000,
        estimated_cost_usd_1h: Some(0.92),
        estimated_cost_usd_24h: Some(11.45),
        estimated_cost_usd_7d: Some(44.10),
        unpriced_tokens_1h: 0,
        unpriced_tokens_24h: 0,
        unpriced_tokens_7d: 0,
        window_5h_reset_in_secs: Some(5400),
        active_sessions_24h: 4,
        latest_model: Some("claude-sonnet-4-5".into()),
        by_model: vec![
            AiModelUsageBreakdown {
                model: "claude-sonnet-4-5".into(),
                tokens_24h: 1_650_000,
                cost_usd_24h: Some(8.20),
                unpriced_tokens_24h: 0,
            },
            AiModelUsageBreakdown {
                model: "gpt-5".into(),
                tokens_24h: 760_000,
                cost_usd_24h: Some(3.25),
                unpriced_tokens_24h: 0,
            },
        ],
        by_project: vec![
            AiProjectUsageBreakdown {
                project: "statpulse".into(),
                tokens_24h: 1_980_000,
                cost_usd_24h: Some(9.40),
                unpriced_tokens_24h: 0,
            },
            AiProjectUsageBreakdown {
                project: "rune-experiments".into(),
                tokens_24h: 430_000,
                cost_usd_24h: Some(2.05),
                unpriced_tokens_24h: 0,
            },
        ],
    };
    extras.worktrees = vec![
        GitWorktreeItem {
            path: "/Users/beowulf/work/statpulse".into(),
            branch: "feat/rune".into(),
            repo_name: "statpulse".into(),
            head_short: "a1b2c3d".into(),
            dirty: true,
            active_agent: Some("Claude Code".into()),
        },
        GitWorktreeItem {
            path: "/Users/beowulf/work/rune-ui".into(),
            branch: "main".into(),
            repo_name: "rune-ui".into(),
            head_short: "9f8e7d6".into(),
            dirty: false,
            active_agent: None,
        },
    ];

    let telemetry = HardwareTelemetrySnapshot {
        temperatures: Availability::Available {
            value: TemperatureReadings {
                cpu_celsius: Some(58.4),
                gpu_celsius: Some(51.2),
                sensors: vec![
                    TemperatureReading {
                        key: "Tp01".into(),
                        label: "P-Core 1".into(),
                        celsius: 59.1,
                    },
                    TemperatureReading {
                        key: "Tp02".into(),
                        label: "E-Core 1".into(),
                        celsius: 54.0,
                    },
                    TemperatureReading {
                        key: "Tg01".into(),
                        label: "GPU Cluster".into(),
                        celsius: 51.2,
                    },
                ],
            },
        },
        fans: Availability::Available {
            value: vec![
                FanReading {
                    id: 0,
                    label: "Left Fan".into(),
                    speed_rpm: 1850,
                    min_speed_rpm: Some(1200),
                    max_speed_rpm: Some(5400),
                    target_speed_rpm: Some(1850),
                    mode: Some(FanMode::SystemAuto),
                },
                FanReading {
                    id: 1,
                    label: "Right Fan".into(),
                    speed_rpm: 1842,
                    min_speed_rpm: Some(1200),
                    max_speed_rpm: Some(5400),
                    target_speed_rpm: Some(1842),
                    mode: Some(FanMode::SystemAuto),
                },
            ],
        },
        battery: Availability::Available {
            value: BatteryReading {
                charge_percent: Some(82),
                temperature_celsius: Some(31.5),
                is_charging: Some(false),
                cycle_count: Some(94),
                power_watts: Some(14.2),
            },
        },
        top_processes: Availability::Available {
            value: vec![
                ProcessReading {
                    name: "rustc".into(),
                    cpu_percent: 42.3,
                    memory_mb: 1420.0,
                    process_count: 2,
                    primary_pid: 4102,
                    start_sec: 0,
                    is_paused: false,
                    paused_process: None,
                    energy_mw: Some(4200.0),
                    disk_io_bps: 0.0,
                    phys_footprint_mb: Some(1310.0),
                },
                ProcessReading {
                    name: "com.apple.WebKit.WebContent.Development".into(),
                    cpu_percent: 14.8,
                    memory_mb: 980.0,
                    process_count: 12,
                    primary_pid: 3180,
                    start_sec: 0,
                    is_paused: true,
                    paused_process: Some((3180, 0)),
                    energy_mw: Some(1150.0),
                    disk_io_bps: 98_765_432.0,
                    phys_footprint_mb: Some(920.0),
                },
                ProcessReading {
                    name: "WindowServer".into(),
                    cpu_percent: 7.4,
                    memory_mb: 412.0,
                    process_count: 1,
                    primary_pid: 184,
                    start_sec: 0,
                    is_paused: false,
                    paused_process: None,
                    energy_mw: None,
                    disk_io_bps: 0.0,
                    phys_footprint_mb: None,
                },
                ProcessReading {
                    name: "Ghostty".into(),
                    cpu_percent: 3.1,
                    memory_mb: 224.0,
                    process_count: 1,
                    primary_pid: 2210,
                    start_sec: 0,
                    is_paused: false,
                    paused_process: None,
                    energy_mw: None,
                    disk_io_bps: 0.0,
                    phys_footprint_mb: None,
                },
            ],
        },
        fan_actuation_status: FanActuationStatus::Ready,
        captured_at_unix_ms: captured_at,
    };

    let history_samples = vec![51.0, 53.5, 54.0, 55.2, 56.8, 57.1, 58.4]
        .into_iter()
        .enumerate()
        .map(|(i, temp)| HistorySample {
            ts_ms: 1_760_000_000_000 + (i as u64) * 2_000,
            temp,
            cpu: 35.0 + (i as f64) * 3.0,
            mem_pct: 59.0,
            fan_rpm: 1650.0 + (i as f64) * 40.0,
            sys_power: 11.5 + (i as f64) * 0.4,
            gpu_pct: 48.0 + (i as f64) * 0.6,
            net_down_kbps: Some(420.0),
            net_up_kbps: Some(85.0),
        })
        .collect();

    let fixture_ports = vec![
        ListeningPort {
            port: 1420,
            pid: 4820,
            process_name: "vite".into(),
            bind_address: "127.0.0.1".into(),
            is_exposed: false,
            is_system: false,
            project_path: Some("/Users/beowulf/work/statpulse".into()),
            launcher: Some("npm run dev".into()),
            container_name: None,
            start_sec: 0,
        },
        ListeningPort {
            port: 5432,
            pid: 3102,
            process_name: "com.docker.backend".into(),
            bind_address: "0.0.0.0".into(),
            is_exposed: true,
            is_system: false,
            project_path: None,
            launcher: None,
            container_name: Some("postgres-dev".into()),
            start_sec: 0,
        },
        ListeningPort {
            port: 9108,
            pid: 4102,
            process_name: "statpulse".into(),
            bind_address: "127.0.0.1".into(),
            is_exposed: false,
            is_system: false,
            project_path: None,
            launcher: None,
            container_name: None,
            start_sec: 0,
        },
    ];

    let fixture_devices = DevicesSnapshot {
        bluetooth: vec![
            BluetoothDeviceItem {
                name: "AirPods Pro".into(),
                device_type: "Headphones".into(),
                connected: true,
                battery_percent: Some(88),
                rssi: Some(-46),
            },
            BluetoothDeviceItem {
                name: "MX Master 3S".into(),
                device_type: "Mouse".into(),
                connected: true,
                battery_percent: Some(74),
                rssi: Some(-54),
            },
        ],
        usb: vec![
            UsbDeviceItem {
                name: "USB3.1 Hub".into(),
                depth: 0,
            },
            UsbDeviceItem {
                name: "CalDigit TS4 Audio".into(),
                depth: 1,
            },
        ],
        charger: ChargerAdapterInfo {
            connected: true,
            watts: Some(140),
            voltage_v: Some(28.0),
            current_a: Some(5.0),
            description: Some("140W USB-C Power Adapter".into()),
        },
        battery_health: BatteryHealthVitals {
            design_capacity_mah: Some(8693),
            nominal_capacity_mah: Some(8345),
            raw_max_capacity_mah: Some(8390),
            health_percent: Some(96),
            voltage_v: Some(12.42),
            amperage_ma: Some(-620),
            time_remaining_min: Some(245),
        },
    };

    LiveData {
        preferences: ApplicationPreferences::default(),
        policy_settings: ThermalPolicySettings {
            mode: ThermalPolicyMode::SystemAuto,
            rules: vec![ThermalRule {
                id: "rule-xcode".into(),
                name: "Dev Build Boost".into(),
                target: ThermalTarget::Cpu,
                low_celsius: 55.0,
                high_celsius: 85.0,
                min_fan_percent: 25,
                max_fan_percent: 90,
                active: true,
            }],
        },
        telemetry: Some(telemetry),
        temp_history: vec![54.0, 55.2, 56.8, 57.1, 58.4],
        extras: Some(extras),
        awake: AwakeStatus {
            keep_awake_active: true,
            duration_seconds: Some(3600),
            remaining_seconds: Some(1800),
            assertions: vec![
                SleepAssertion {
                    pid: 4102,
                    process_name: "caffeinate".into(),
                    assertion_type: "PreventUserIdleSystemSleep".into(),
                    reason: "StatPulse Keep-Awake session".into(),
                },
                SleepAssertion {
                    pid: 2210,
                    process_name: "coreaudiod".into(),
                    assertion_type: "PreventUserIdleSystemSleep".into(),
                    reason: "Audio output stream active".into(),
                },
            ],
            rules: KeepAwakeRules {
                while_on_ac: true,
                while_ports_active: false,
                while_ai_agents_active: true,
            },
            auto_rule_reason: Some("On AC power".into()),
        },
        agent_hooks: AgentHookStatus {
            server_running: true,
            socket_path: "/Users/development/Library/Application Support/com.statpulse.development/agent-hooks.sock".into(),
            claude_hooks_installed: true,
            pending_approvals: vec![AgentApprovalRequest {
                id: "req-1".into(),
                source: "Claude Code".into(),
                session_id: "claude-01".into(),
                tool_name: "Bash".into(),
                summary: "cargo test -p statpulse-rune".into(),
                cwd: Some("/Users/beowulf/work/statpulse".into()),
                requested_at_ms: 1_760_000_000_000,
            }],
            sessions: vec![AgentHookSessionState {
                session_id: "claude-01".into(),
                source: "Claude Code".into(),
                status: "waiting_approval".into(),
                last_tool: Some("Bash".into()),
                last_event: "PermissionRequest".into(),
                cwd: Some("/Users/beowulf/work/statpulse".into()),
                updated_at_ms: 1_760_000_000_000,
            }],
        },
        fan_actuation_status: FanActuationStatus::Ready,
        open_ports_count: fixture_ports.len(),
        dust_blast_secs: 0,
        focus_remaining_secs: 0,
        status_message: None,
        history_window: "2m".into(),
        history_samples,
        history_comparison: Some(SessionComparison {
            current: RecordedSessionSummary {
                id: "sess-2".into(),
                label: "Current Build".into(),
                started_at_ms: 1_760_000_000_000,
                ended_at_ms: 1_760_000_180_000,
                duration_secs: 180,
                sample_count: 90,
                avg_temp: 56.4,
                peak_temp: 61.2,
                avg_cpu: 38.5,
                avg_power_w: 14.2,
                avg_fan_rpm: 1820.0,
            },
            baseline: RecordedSessionSummary {
                id: "sess-1".into(),
                label: "Idle Baseline".into(),
                started_at_ms: 1_759_999_600_000,
                ended_at_ms: 1_759_999_780_000,
                duration_secs: 180,
                sample_count: 90,
                avg_temp: 48.0,
                peak_temp: 52.0,
                avg_cpu: 12.1,
                avg_power_w: 6.8,
                avg_fan_rpm: 0.0,
            },
            delta_avg_temp: 8.4,
            delta_peak_temp: 9.2,
            delta_avg_cpu: 26.4,
            delta_avg_power_w: 7.4,
            delta_avg_fan_rpm: 1820.0,
        }),
        recording_active: false,
        active_recording_samples: 0,
        container_logs_target: None,
        container_logs: None,
        ports: fixture_ports,
        port_probes: vec![PortHttpProbe {
            port: 1420,
            status_code: Some(200),
            title: Some("StatPulse".into()),
        }],
        inspected_process: None,
        speed_test: None,
        speed_test_running: false,
        nvme_benchmark: None,
        nvme_benchmark_running: false,
        app_connections_target: None,
        app_connections: Vec::new(),
        devices: Some(fixture_devices),
        macos_power_mode: "Automatic".into(),
        llm_benchmark: None,
        llm_benchmark_running: false,
        user_scripts: vec![
            UserScriptCommand {
                id: "clean-derived".into(),
                title: "Clean DerivedData".into(),
                path: "~/.config/statpulse/scripts/clean-derived.sh".into(),
            },
            UserScriptCommand {
                id: "restart-audio".into(),
                title: "Reset CoreAudio".into(),
                path: "~/.config/statpulse/scripts/restart-audio.sh".into(),
            },
        ],
        update_offer: None,
        update_checking: false,
        update_preparing: false,
        update_installing: false,
        update_ready_version: None,
    }
}

type PreferencesModule = ApplicationPreferencesModule<ProfileFiles, MacLoginItem>;
type PolicyModule = ThermalPolicyState<ProfileFiles, ProductionFanActuation>;

fn periodic_charge_policy_active(
    prefs: &ChargeLimitPreferences,
    runtime: &ChargePolicyRuntime,
) -> bool {
    prefs.enabled || prefs.heat_protection_enabled || runtime.last_applied_enabled == Some(false)
}

fn release_disabled_charge_hold(
    runtime: &mut ChargePolicyRuntime,
    enable_charging: impl FnOnce() -> Result<(), String>,
) {
    if runtime.last_applied_enabled == Some(false) && enable_charging().is_err() {
        return;
    }
    *runtime = ChargePolicyRuntime::default();
}

/// A hold cannot be judged without a charge level, and fan heartbeats keep the helper's shared
/// lease alive, so nothing else would end it.
fn release_charge_hold_without_battery(
    runtime: &mut ChargePolicyRuntime,
    missing_since: &mut Option<Instant>,
    now: Instant,
    enable_charging: impl FnOnce() -> Result<(), String>,
) {
    let since = *missing_since.get_or_insert(now);
    if runtime.last_applied_enabled == Some(false)
        && now.saturating_duration_since(since) >= BATTERY_MISSING_GRACE
    {
        release_disabled_charge_hold(runtime, enable_charging);
    }
}

fn reevaluate_awake_rules(
    awake: &Mutex<KeepAwakeManager>,
    enabled: bool,
    observe: impl FnOnce(&KeepAwakeRules) -> RuleConditions,
) {
    let rules = awake.lock().unwrap().rules();
    let conditions = if enabled && rules.any_enabled() {
        observe(&rules)
    } else {
        RuleConditions {
            on_ac: false,
            dev_ports: 0,
            ai_active: false,
        }
    };
    let mut manager = awake.lock().unwrap();
    if manager.rules() == rules {
        let _ = manager.evaluate_rules(conditions);
    }
}

fn update_awake_rules(
    awake: &Mutex<KeepAwakeManager>,
    prefs: &ApplicationPreferences,
) -> AwakeStatus {
    awake
        .lock()
        .unwrap()
        .change_rules(|rules| *rules = prefs.keep_awake_rules);
    reevaluate_awake_rules(awake, prefs.enabled_features.awake, RuleConditions::observe);
    awake.lock().unwrap().status()
}

/// Identifies one version of a profile file; every save replaces the file.
type FileVersion = (u64, SystemTime);

/// Returns what load reads if the file changed since seen and holds something other than
/// current: another process, such as the CLI or MCP server, saved it.
fn externally_changed<T: PartialEq>(
    path: &std::path::Path,
    seen: &mut Option<FileVersion>,
    current: &T,
    load: impl FnOnce() -> Result<Option<T>, String>,
) -> Option<T> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let version = (meta.ino(), meta.modified().ok()?);
    if *seen == Some(version) {
        return None;
    }
    let loaded = load().ok()?;
    *seen = Some(version);
    loaded.filter(|next| next != current)
}

struct RuntimeHistory {
    path: std::path::PathBuf,
    order: SampleOrder,
    state: Mutex<(HistoryWrites, TelemetryHistoryStore)>,
}

#[derive(PartialEq, Eq)]
enum HistoryWrites {
    Active,
    Updating,
    AwaitingHandoff,
    Closed,
}

impl RuntimeHistory {
    fn new(path: std::path::PathBuf, awaiting_handoff: bool) -> Self {
        let (writes, persist_path) = if awaiting_handoff {
            (HistoryWrites::AwaitingHandoff, None)
        } else {
            (HistoryWrites::Active, Some(path.clone()))
        };
        Self {
            path,
            order: SampleOrder::default(),
            state: Mutex::new((writes, TelemetryHistoryStore::new(persist_path))),
        }
    }

    fn accept_handoff(&self) {
        let mut state = self.state.lock().unwrap();
        if state.0 == HistoryWrites::AwaitingHandoff {
            *state = (
                HistoryWrites::Active,
                TelemetryHistoryStore::new(Some(self.path.clone())),
            );
        }
    }

    fn get_payload(&self, window: &str) -> TelemetryHistoryPayload {
        self.state.lock().unwrap().1.get_payload(window)
    }

    /// Numbers the payload under the state lock, in the order the history changed.
    fn ordered_payload(&self, window: &str) -> (u64, TelemetryHistoryPayload) {
        let state = self.state.lock().unwrap();
        self.order.sample(|| state.1.get_payload(window))
    }

    /// Drops a payload for a window no longer selected, or older than the one shown.
    fn publish(&self, live: &mut LiveData, (sample, payload): (u64, TelemetryHistoryPayload)) {
        if live.history_window != payload.window || !self.order.publish(sample) {
            return;
        }
        live.history_samples = payload.samples;
        live.history_comparison = payload.comparison;
        live.recording_active = payload.recording_active;
        live.active_recording_samples = payload.active_recording_samples;
    }

    fn record_sample(&self, sample: HistorySample) {
        let state = self.state.lock().unwrap();
        if matches!(state.0, HistoryWrites::Active | HistoryWrites::Updating) {
            state.1.record_sample(sample);
        }
    }

    fn toggle_recording(&self, start: bool) -> Option<TelemetryHistoryPayload> {
        let state = self.state.lock().unwrap();
        matches!(state.0, HistoryWrites::Active | HistoryWrites::Updating)
            .then(|| state.1.toggle_recording(start, None))
    }

    fn begin_update(&self) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if state.0 != HistoryWrites::Active {
            return Err("an update or shutdown is already in progress".into());
        }
        state.0 = HistoryWrites::Updating;
        Ok(())
    }

    fn resume_after_failed_update(&self) {
        let mut state = self.state.lock().unwrap();
        if state.0 == HistoryWrites::Updating {
            state.0 = HistoryWrites::Active;
        }
    }

    fn is_active(&self) -> bool {
        self.state.lock().unwrap().0 == HistoryWrites::Active
    }

    fn close(&self) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if matches!(state.0, HistoryWrites::Active | HistoryWrites::Updating) {
            state.1.finish_recording_and_flush()?;
        }
        state.0 = HistoryWrites::Closed;
        Ok(())
    }
}

/// Lock order: publication, then preferences or policy, then the profile file lock, then live,
/// then awake. A profile import holds the file lock while it takes policy, so every other use of
/// the profile files must take publication first.
pub struct StatPulseRuntime {
    pub tokio: tokio::runtime::Runtime,
    publication: Mutex<()>,
    preferences: Mutex<PreferencesModule>,
    policy: Mutex<PolicyModule>,
    awake: Mutex<KeepAwakeManager>,
    history: RuntimeHistory,
    hooks_state: Arc<AgentHooksState>,
    prometheus: PrometheusServerManager,
    charge_runtime: Mutex<ChargePolicyRuntime>,
    battery_missing_since: Mutex<Option<Instant>>,
    alerts: Mutex<AlertEvaluator>,
    telemetry_interval_tx: watch::Sender<u32>,
    pub live: Arc<Mutex<LiveData>>,
    pub last_tray_icon_hash: AtomicU64,
    pub last_tray_title: Mutex<Option<String>>,
    pub window_visible: AtomicBool,
    pub normal_window_size: Mutex<NormalWindowSize>,
    pub tray_open_frame: Mutex<Option<tray::PopoverFrame>>,
    pub island_expanded: AtomicBool,
    island_expanding: AtomicBool,
    island_collapsing: AtomicBool,
    island_transition_epoch: AtomicU64,
    island_animating_until_ms: AtomicU64,
    last_island_alert_id: AtomicU64,
    last_island_approval_count: AtomicUsize,
    last_collapsed_pill_key: Mutex<Option<island::CollapsedPillKey>>,
    /// Held from reading live data until the tray shows it, so an older look cannot land last.
    tray_update: Mutex<()>,
    last_island_tray_key: Mutex<Option<statpulse_core::menu_bar::DynamicIslandTrayKey>>,
    app_slot: Mutex<Option<AppHandle<AppState>>>,
    tray_slot: Mutex<Option<Arc<Mutex<Option<Tray>>>>>,
    island_slot: Mutex<Option<OverlayHandle<AppState>>>,
    last_island_canvas_size: Mutex<Option<(f32, f32)>>,
    last_island_input: Mutex<Option<OverlayInput>>,
    last_island_display: Mutex<Option<DynamicIslandDisplayMode>>,
    last_island_visible: Mutex<Option<bool>>,
    island_alert: Mutex<Option<IslandAlert>>,
    next_alert_id: AtomicU64,
    focus_epoch: AtomicU64,
    active_tab: AtomicU8,
    refresh_gate: RefreshGate,
    samples: SampleOrders,
    window_update: PendingUpdate,
    island_update: PendingUpdate,
    app_data_dir: std::path::PathBuf,
    preferences_seen: Mutex<Option<FileVersion>>,
    /// The message about the last change, if it could not be saved.
    save_error: Mutex<Option<String>>,
    policy_seen: Mutex<Option<FileVersion>>,
}

fn extras_sections_for(tab: AppTab, prefs: &ApplicationPreferences) -> ExtrasSections {
    let ai_alert_tokens = prefs.alerts.enabled
        && (prefs.alerts.ai_5h_token_quota > 0 || prefs.alerts.ai_burn_rate_usd_per_hour > 0);
    match tab {
        AppTab::System => ExtrasSections {
            storage_deep: true,
            system_host: true,
            containers: true,
            ..ExtrasSections::core_only()
        },
        AppTab::Agents => ExtrasSections {
            agents_deep: true,
            containers: true,
            ai_tokens: true,
            ..ExtrasSections::core_only()
        },
        AppTab::Ports => ExtrasSections {
            containers: true,
            ..ExtrasSections::core_only()
        },
        AppTab::Network => ExtrasSections {
            network_deep: true,
            ..ExtrasSections::core_only()
        },
        AppTab::Volume => ExtrasSections {
            audio_deep: true,
            ..ExtrasSections::core_only()
        },
        _ => ExtrasSections {
            ai_tokens: ai_alert_tokens,
            ..ExtrasSections::core_only()
        },
    }
}

impl StatPulseRuntime {
    pub fn initialize(awaiting_history_handoff: bool) -> Result<Arc<Self>, String> {
        Self::with_profile(
            profile_files::default_macos_app_data_dir()?,
            awaiting_history_handoff,
        )
    }

    fn with_profile(
        app_data_dir: std::path::PathBuf,
        awaiting_history_handoff: bool,
    ) -> Result<Arc<Self>, String> {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .map_err(|e| format!("failed to build Tokio runtime: {e}"))?;

        let profile_files = ProfileFiles::new(app_data_dir.clone());
        let mut login_item = MacLoginItem::running()?;
        profile_files
            .recover(&mut login_item)
            .map_err(|e| format!("configuration import recovery failed: {e}"))?;

        let history = RuntimeHistory::new(
            app_data_dir.join("telemetry-history.json"),
            awaiting_history_handoff,
        );
        let hooks_state = Arc::new(AgentHooksState::new(resolve_hook_socket_path(Some(
            &app_data_dir,
        ))));
        if !awaiting_history_handoff {
            agent_hooks::spawn_hook_server(hooks_state.clone(), tokio.handle());
        }

        let preferences = ApplicationPreferencesModule::load(profile_files.clone(), login_item)?;
        let initial_prefs = preferences.current();
        system_extras::set_workspace_roots(initial_prefs.workspace_roots.clone());
        system_extras::set_enabled_features(initial_prefs.enabled_features);

        let (telemetry_interval_tx, _) = watch::channel(initial_prefs.telemetry_interval_ms);
        let prometheus = PrometheusServerManager::new(
            initial_prefs.prometheus_exporter_enabled,
            initial_prefs.prometheus_exporter_port,
            tokio.handle(),
        );
        let policy = ThermalPolicyState::load(profile_files, ProductionFanActuation);
        let initial_policy = policy.current();
        let mut awake_mgr = KeepAwakeManager::with_rules(initial_prefs.keep_awake_rules);
        let initial_awake = awake_mgr.status();
        let initial_snap = statpulse_core::telemetry_snapshot();
        let mut temp_history = Vec::new();
        if let Availability::Available { value } = &initial_snap.temperatures
            && let Some(cpu) = value.cpu_celsius
        {
            temp_history.push(cpu);
        }

        let ports_list = ports::list_listening_ports_fast().unwrap_or_default();
        let ports_count = ports_list.len();
        let initial_payload = history.get_payload("2m");
        let user_scripts = system_extras::list_user_scripts();

        let live = LiveData {
            preferences: initial_prefs,
            policy_settings: initial_policy,
            fan_actuation_status: initial_snap.fan_actuation_status.clone(),
            telemetry: Some(initial_snap),
            temp_history,
            extras: system_extras::latest_cached_snapshot(),
            awake: initial_awake,
            agent_hooks: hooks_state.status(),
            open_ports_count: ports_count,
            dust_blast_secs: 0,
            focus_remaining_secs: 0,
            status_message: None,
            history_window: initial_payload.window,
            history_samples: initial_payload.samples,
            history_comparison: initial_payload.comparison,
            recording_active: initial_payload.recording_active,
            active_recording_samples: initial_payload.active_recording_samples,
            ports: ports_list,
            user_scripts,
            ..LiveData::default()
        };

        Ok(Arc::new(Self {
            tokio,
            publication: Mutex::new(()),
            preferences: Mutex::new(preferences),
            policy: Mutex::new(policy),
            awake: Mutex::new(awake_mgr),
            history,
            hooks_state,
            prometheus,
            charge_runtime: Mutex::new(ChargePolicyRuntime::default()),
            battery_missing_since: Mutex::new(None),
            alerts: Mutex::new(AlertEvaluator::default()),
            telemetry_interval_tx,
            live: Arc::new(Mutex::new(live)),
            last_tray_icon_hash: AtomicU64::new(0),
            last_tray_title: Mutex::new(None),
            window_visible: AtomicBool::new(false),
            normal_window_size: Mutex::default(),
            tray_open_frame: Mutex::new(None),
            island_expanded: AtomicBool::new(false),
            island_expanding: AtomicBool::new(false),
            island_collapsing: AtomicBool::new(false),
            island_transition_epoch: AtomicU64::new(0),
            island_animating_until_ms: AtomicU64::new(0),
            last_island_alert_id: AtomicU64::new(0),
            last_island_approval_count: AtomicUsize::new(0),
            last_collapsed_pill_key: Mutex::new(None),
            tray_update: Mutex::new(()),
            last_island_tray_key: Mutex::new(None),
            app_slot: Mutex::new(None),
            tray_slot: Mutex::new(None),
            island_slot: Mutex::new(None),
            last_island_canvas_size: Mutex::new(None),
            last_island_input: Mutex::new(None),
            last_island_display: Mutex::new(None),
            last_island_visible: Mutex::new(None),
            island_alert: Mutex::new(None),
            next_alert_id: AtomicU64::new(1),
            focus_epoch: AtomicU64::new(0),
            active_tab: AtomicU8::new(AppTab::Home.to_index()),
            refresh_gate: RefreshGate::default(),
            samples: SampleOrders::default(),
            window_update: PendingUpdate::default(),
            island_update: PendingUpdate::default(),
            app_data_dir,
            preferences_seen: Mutex::new(None),
            save_error: Mutex::new(None),
            policy_seen: Mutex::new(None),
        }))
    }

    pub fn snapshot_live(&self) -> LiveData {
        self.live.lock().unwrap().clone()
    }

    pub fn popover_size(&self) -> (f32, f32) {
        let live = self.live.lock().unwrap();
        self.normal_window_size
            .lock()
            .unwrap()
            .for_layout(live.preferences.layout_density)
    }

    pub fn layout_density(&self) -> LayoutDensity {
        self.preferences.lock().unwrap().current().layout_density
    }

    fn resize_island_if_needed(&self, overlay: &OverlayHandle<AppState>, size: (f32, f32)) {
        let mut last = self.last_island_canvas_size.lock().unwrap();
        if *last != Some(size) {
            *last = Some(size);
            overlay.resize(size);
        }
    }

    fn set_island_input_if_needed(&self, overlay: &OverlayHandle<AppState>, input: OverlayInput) {
        let mut last = self.last_island_input.lock().unwrap();
        if *last != Some(input) {
            *last = Some(input);
            overlay.set_input(input);
        }
    }

    fn set_island_display_if_needed(
        &self,
        overlay: &OverlayHandle<AppState>,
        mode: DynamicIslandDisplayMode,
    ) {
        let mut last = self.last_island_display.lock().unwrap();
        if *last != Some(mode) {
            *last = Some(mode);
            let (target, follow) = island::display_target_for_mode(mode);
            overlay.set_display(target);
            overlay.set_follow_pointer(follow);
        }
    }

    fn set_island_visible_if_needed(&self, overlay: &OverlayHandle<AppState>, visible: bool) {
        let mut last = self.last_island_visible.lock().unwrap();
        if *last != Some(visible) {
            *last = Some(visible);
            if visible {
                overlay.show();
            } else {
                overlay.hide();
            }
        }
    }

    pub fn is_island_expanding(&self) -> bool {
        self.island_expanding.load(Ordering::SeqCst)
    }

    fn set_island_animating_window(&self, duration_ms: u64) {
        self.island_animating_until_ms.store(
            clock::now_unix_ms().saturating_add(duration_ms),
            Ordering::Relaxed,
        );
    }

    fn schedule_post_expand_refresh(self: &Arc<Self>, epoch: u64) {
        let runtime = self.clone();
        self.tokio.spawn(async move {
            tokio::time::sleep(Duration::from_millis(
                island::ISLAND_EXPAND_REFRESH_DELAY_MS,
            ))
            .await;
            if runtime.island_transition_epoch.load(Ordering::SeqCst) != epoch
                || !runtime.island_expanded.load(Ordering::SeqCst)
            {
                return;
            }
            let rt = runtime.clone();
            let _ = tokio::task::spawn_blocking(move || rt.refresh_now()).await;
        });
    }

    /// Starts expanding the Dynamic Island overlay.
    ///
    /// When expanding from a compact collapsed canvas, this resizes the overlay to the full
    /// expanded canvas first and defers setting `state.island_expanded = true` until
    /// `after_presented` so Rune's viewport resize never snaps the expand spring. Returns
    /// `true` if the caller should set `state.island_expanded = true` immediately (e.g. when
    /// reversing a collapse while the canvas is still full-sized or when unattached).
    pub fn begin_island_expand(self: &Arc<Self>) -> bool {
        let overlay = self.island_slot.lock().unwrap().clone();
        let Some(overlay) = overlay else {
            self.island_expanded.store(true, Ordering::SeqCst);
            return true;
        };

        if self.island_expanding.load(Ordering::SeqCst) {
            return false;
        }

        let epoch = self.island_transition_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.island_collapsing.store(false, Ordering::SeqCst);
        *self.last_collapsed_pill_key.lock().unwrap() = None;

        let already_full = *self.last_island_canvas_size.lock().unwrap()
            == Some((island::ISLAND_CANVAS_WIDTH, island::ISLAND_CANVAS_HEIGHT));

        if already_full {
            self.island_expanding.store(false, Ordering::SeqCst);
            self.island_expanded.store(true, Ordering::SeqCst);
            self.set_island_input_if_needed(&overlay, island::overlay_input_for_expanded(true));
            self.set_island_animating_window(island::ISLAND_ANIMATING_QUIET_MS);
            self.schedule_post_expand_refresh(epoch);
            return true;
        }

        self.island_expanding.store(true, Ordering::SeqCst);
        self.set_island_animating_window(island::ISLAND_ANIMATING_QUIET_MS + 40);
        self.resize_island_if_needed(
            &overlay,
            (island::ISLAND_CANVAS_WIDTH, island::ISLAND_CANVAS_HEIGHT),
        );
        self.set_island_input_if_needed(&overlay, island::overlay_input_for_expanded(true));

        let rt = self.clone();
        overlay.after_presented(move |state, outcome, tx| {
            if rt.island_transition_epoch.load(Ordering::SeqCst) != epoch {
                return;
            }
            if !outcome.is_presented() {
                rt.island_expanding.store(false, Ordering::SeqCst);
                return;
            }
            rt.island_expanding.store(false, Ordering::SeqCst);
            rt.island_expanded.store(true, Ordering::SeqCst);
            rt.set_island_animating_window(island::ISLAND_ANIMATING_QUIET_MS);
            tx.animated();
            state.live = rt.snapshot_live();
            state.island_expanded = true;
            if let Some(h) = &state.island_handle {
                h.request_keys();
            }
            rt.schedule_post_expand_refresh(epoch);
        });

        false
    }

    pub fn begin_island_collapse(self: &Arc<Self>) {
        let epoch = self.island_transition_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.island_expanding.store(false, Ordering::SeqCst);
        self.island_expanded.store(false, Ordering::SeqCst);
        self.island_collapsing.store(true, Ordering::SeqCst);
        *self.last_collapsed_pill_key.lock().unwrap() = None;
        self.set_island_animating_window(island::ISLAND_COLLAPSE_SHRINK_DELAY_MS);

        let runtime = self.clone();
        self.tokio.spawn(async move {
            tokio::time::sleep(Duration::from_millis(
                island::ISLAND_COLLAPSE_SHRINK_DELAY_MS,
            ))
            .await;
            if runtime.island_transition_epoch.load(Ordering::SeqCst) != epoch
                || runtime.island_expanded.load(Ordering::SeqCst)
                || runtime.island_expanding.load(Ordering::SeqCst)
            {
                return;
            }
            runtime.island_collapsing.store(false, Ordering::SeqCst);
            runtime.trim_collapsed_memory();
            runtime.sync_island(true, true);
        });
    }

    pub fn trim_collapsed_memory(&self) {
        if self.window_visible.load(Ordering::SeqCst)
            || self.island_expanded.load(Ordering::SeqCst)
            || self.island_expanding.load(Ordering::SeqCst)
        {
            return;
        }
        let prefs = self.preferences.lock().unwrap().current();
        let keep_ai_tokens = prefs.alerts.enabled
            && (prefs.alerts.ai_5h_token_quota > 0 || prefs.alerts.ai_burn_rate_usd_per_hour > 0);
        let keep_ports = prefs.enabled_features.awake && prefs.keep_awake_rules.while_ports_active;
        system_extras::trim_caches_for_collapsed(keep_ai_tokens, keep_ports);

        {
            let mut live = self.live.lock().unwrap();
            trim_live_data_to_pill(&mut live);
        }
        *self.last_collapsed_pill_key.lock().unwrap() = None;
        statpulse_core::macos_bridge::release_heap_pressure();
    }

    pub fn attach_island(&self, handle: OverlayHandle<AppState>) {
        *self.island_slot.lock().unwrap() = Some(handle);
        *self.last_island_canvas_size.lock().unwrap() = None;
        *self.last_island_input.lock().unwrap() = None;
        *self.last_island_display.lock().unwrap() = None;
        *self.last_island_visible.lock().unwrap() = None;
        *self.last_collapsed_pill_key.lock().unwrap() = None;
        self.island_update.take();
        self.island_expanding.store(false, Ordering::SeqCst);
        self.island_collapsing.store(false, Ordering::SeqCst);
        self.island_animating_until_ms.store(0, Ordering::Relaxed);
        self.island_transition_epoch.fetch_add(1, Ordering::SeqCst);
        self.sync_island(false, false);
    }

    pub fn collapse_island(&self) {
        if (self.island_expanded.load(Ordering::SeqCst)
            || self.island_expanding.load(Ordering::SeqCst))
            && let Some(overlay) = self.island_slot.lock().unwrap().as_ref()
        {
            overlay.update(|state, tx| {
                tx.animated();
                state.collapse_island();
            });
        }
    }

    pub fn present_deep_link(
        self: &Arc<Self>,
        navigate: impl FnOnce(&mut AppState) + Send + 'static,
    ) {
        if self.layout_density() == LayoutDensity::DynamicIsland
            && let Some(overlay) = self.island_slot.lock().unwrap().as_ref()
        {
            overlay.update(move |state, tx| {
                tx.animated();
                navigate(state);
                state.expand_island();
            });
        } else if let Some(app) = self.app_slot.lock().unwrap().as_ref() {
            app.update(move |state, _| navigate(state));
            self.window_visible.store(true, Ordering::SeqCst);
            app.open();
            self.refresh_in_background();
        }
    }

    pub fn clear_island_alert(&self) {
        *self.island_alert.lock().unwrap() = None;
        self.sync_island(false, false);
    }

    fn current_island_alert(&self) -> Option<IslandAlert> {
        let mut guard = self.island_alert.lock().unwrap();
        let now = clock::now_unix_ms();
        if guard.as_ref().is_some_and(|a| now >= a.expires_at_ms) {
            *guard = None;
        }
        guard.clone()
    }

    fn sync_island(&self, force: bool, release_heap: bool) {
        let alert_opt = self.current_island_alert();

        let guard = self.island_slot.lock().unwrap();
        let Some(overlay) = guard.as_ref() else {
            return;
        };

        let (layout, display, approval_count) = {
            let live = self.live.lock().unwrap();
            (
                live.preferences.layout_density,
                live.preferences.dynamic_island_display,
                live.agent_hooks.pending_approvals.len(),
            )
        };
        let alert_id = alert_opt.as_ref().map(|a| a.id).unwrap_or(0);
        let alert_or_approval_changed = self.last_island_alert_id.load(Ordering::Relaxed)
            != alert_id
            || self.last_island_approval_count.load(Ordering::Relaxed) != approval_count;

        if layout == LayoutDensity::DynamicIsland {
            if !force
                && !alert_or_approval_changed
                && clock::now_unix_ms() < self.island_animating_until_ms.load(Ordering::Relaxed)
                && *self.last_island_visible.lock().unwrap() == Some(true)
            {
                return;
            }
            self.last_island_alert_id.store(alert_id, Ordering::Relaxed);
            self.last_island_approval_count
                .store(approval_count, Ordering::Relaxed);
            self.set_island_display_if_needed(overlay, display);
            let steady_collapsed = !self.island_expanded.load(Ordering::SeqCst)
                && !self.island_collapsing.load(Ordering::SeqCst)
                && !self.island_expanding.load(Ordering::SeqCst);
            if steady_collapsed {
                let size = island::overlay_canvas_size(
                    false,
                    true,
                    alert_opt.is_some(),
                    approval_count > 0,
                );
                self.resize_island_if_needed(overlay, size);
                self.set_island_input_if_needed(overlay, island::overlay_input_for_expanded(false));
            }
            if self.island_update.request(UiUpdate {
                animated: alert_or_approval_changed,
                release_heap,
            }) {
                overlay.update_if(|st, tx| {
                    let Some(rt) = st.runtime.clone() else {
                        return false;
                    };
                    let update = rt.island_update.take();
                    if !update.animated {
                        tx.instant();
                    }
                    st.live = rt.snapshot_live();
                    st.island_alert = rt.current_island_alert();
                    *rt.last_collapsed_pill_key.lock().unwrap() = Some(island::collapsed_pill_key(
                        &st.live,
                        st.island_alert.as_ref(),
                    ));
                    if update.release_heap {
                        statpulse_core::macos_bridge::release_heap_pressure();
                    }
                    true
                });
            }
            self.set_island_visible_if_needed(overlay, true);
        } else {
            *self.last_collapsed_pill_key.lock().unwrap() = None;
            *self.last_island_tray_key.lock().unwrap() = None;
            if self.island_expanded.swap(false, Ordering::SeqCst)
                || self.island_expanding.swap(false, Ordering::SeqCst)
            {
                self.island_transition_epoch.fetch_add(1, Ordering::SeqCst);
                overlay.update(|state, _| state.collapse_island());
            }
            self.set_island_visible_if_needed(overlay, false);
        }
    }

    pub fn attach_ui(
        self: &Arc<Self>,
        app_handle: AppHandle<AppState>,
        tray_slot: Arc<Mutex<Option<Tray>>>,
    ) {
        *self.app_slot.lock().unwrap() = Some(app_handle.clone());
        *self.tray_slot.lock().unwrap() = Some(tray_slot);
        shortcuts::attach(self, &self.preferences.lock().unwrap().current());

        power_management::register_power_events({
            let runtime = self.clone();
            move || {
                if let Ok(mut policy) = runtime.policy.lock() {
                    policy.force_restore_system_auto()?;
                }
                Ok(())
            }
        });

        // Initial tray sync
        self.push_live_to_ui();

        let runtime = self.clone();
        let mut rx = self.telemetry_interval_tx.subscribe();
        self.tokio.spawn(async move {
            let mut tick: u64 = 0;
            let mut asleep_or_locked = statpulse_core::macos_bridge::is_display_asleep_or_locked();
            loop {
                let floor_ms = adaptive_floor_ms(asleep_or_locked);
                cadence::wait_for_next_tick_with_floor(&mut rx, floor_ms).await;
                if power_management::is_sleeping() {
                    continue;
                }
                asleep_or_locked = statpulse_core::macos_bridge::is_display_asleep_or_locked();
                let push_ui = !asleep_or_locked;
                let rt = runtime.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    rt.sample_tick(tick, push_ui);
                })
                .await;
                tick = tick.wrapping_add(1);
            }
        });
    }

    fn sample_tick(&self, tick: u64, push_ui: bool) {
        if tick.is_multiple_of(4) {
            self.adopt_external_settings();
        }
        let sample = self.samples.telemetry.start();
        let win_visible = self.window_visible.load(Ordering::Relaxed)
            || self.island_expanded.load(Ordering::Relaxed);
        let prefs = self.preferences.lock().unwrap().current();
        let tab = AppTab::from_index(self.active_tab.load(Ordering::Relaxed));
        let need_procs = (win_visible
            && prefs.enabled_features.apps
            && matches!(tab, AppTab::Home | AppTab::Apps))
            || (prefs.enabled_features.fans && !prefs.auto_thermal.performance_apps.is_empty());
        let need_rusage = win_visible && prefs.enabled_features.apps && tab == AppTab::Apps;

        let snapshot = statpulse_core::tray_telemetry_snapshot_scoped(need_procs, need_rusage);
        self.policy.lock().unwrap().tick(
            prefs.enabled_features.fans,
            &prefs.auto_thermal,
            &snapshot,
        );

        if let Ok(mut charge) = self.charge_runtime.lock() {
            if !prefs.enabled_features.devices {
                release_disabled_charge_hold(&mut charge, || client::set_charging_enabled(true));
            } else {
                let mut missing_since = self.battery_missing_since.lock().unwrap();
                match &snapshot.battery {
                    Availability::Available { value } if value.charge_percent.is_some() => {
                        *missing_since = None;
                        if periodic_charge_policy_active(&prefs.charge_limit, &charge) {
                            charge_policy::enforce_charge_policy(
                                &prefs.charge_limit,
                                value,
                                &mut charge,
                            );
                        }
                    }
                    _ => release_charge_hold_without_battery(
                        &mut charge,
                        &mut missing_since,
                        Instant::now(),
                        || client::set_charging_enabled(true),
                    ),
                }
            }
        }

        let extras = if win_visible {
            Some(self.samples.extras.sample(|| {
                system_extras::collect_system_extras_scoped(extras_sections_for(tab, &prefs))
            }))
        } else if tick.is_multiple_of(4) {
            Some(
                self.samples
                    .extras
                    .sample(system_extras::collect_pill_extras),
            )
        } else if self.live.lock().unwrap().extras.is_none() {
            // Older than any sample, so it only fills the gap.
            system_extras::latest_cached_snapshot().map(|extras| (0, extras))
        } else {
            None
        };

        system_extras::sync_auto_ducking(prefs.auto_duck_media_on_call);

        let plan = VisibleTickPlan::for_tick(win_visible, tab, tick);
        let devices_update = if plan.collect_devices {
            Some(self.samples.collect_devices())
        } else {
            None
        };

        let (history_sample, fired_alerts) = {
            let live_guard = if extras.is_none() {
                Some(self.live.lock().unwrap())
            } else {
                None
            };
            let extras_ref = extras
                .as_ref()
                .map(|(_, extras)| extras)
                .or_else(|| live_guard.as_deref().and_then(|g| g.extras.as_ref()));
            let sample = build_history_sample(&snapshot, extras_ref);
            let alerts = if prefs.alerts.enabled
                && let Ok(mut evaluator) = self.alerts.lock()
            {
                evaluator.evaluate(
                    clock::now_unix_ms(),
                    &prefs.alerts,
                    &prefs.enabled_features,
                    &snapshot,
                    extras_ref,
                )
            } else {
                Vec::new()
            };
            (sample, alerts)
        };
        self.history.record_sample(history_sample);

        for alert in fired_alerts {
            if prefs.alerts.native_notifications {
                statpulse_core::alerts::send_macos_notification(
                    &alert.title,
                    alert.detail.as_deref(),
                );
            }
            let id = self.next_alert_id.fetch_add(1, Ordering::Relaxed);
            let tab = alert
                .tab
                .and_then(|tid| AppTab::ALL.iter().copied().find(|t| t.id() == tid));
            *self.island_alert.lock().unwrap() = Some(IslandAlert {
                id,
                title: alert.title,
                detail: alert.detail,
                tone: alert.tone,
                tab,
                expires_at_ms: clock::now_unix_ms() + 4_200,
            });
        }

        let history_window = if plan.collect_history_payload {
            Some(self.live.lock().unwrap().history_window.clone())
        } else {
            None
        };

        if tick.is_multiple_of(4) {
            let _pub_guard = self.publication.lock().unwrap();
            let awake_enabled = self
                .preferences
                .lock()
                .unwrap()
                .current()
                .enabled_features
                .awake;
            reevaluate_awake_rules(&self.awake, awake_enabled, RuleConditions::observe);
        }

        let ports_update = if plan.collect_ports {
            Some(
                self.samples
                    .ports
                    .sample(|| ports::list_listening_ports_fast().unwrap_or_default()),
            )
        } else {
            None
        };
        let fresh_assertions = if plan.collect_sleep_assertions {
            Some(
                self.samples
                    .assertions
                    .sample(statpulse_core::awake::read_sleep_assertions),
            )
        } else {
            None
        };

        let history_payload = history_window
            .as_deref()
            .map(|window| self.history.ordered_payload(window));

        {
            let mut live = self.live.lock().unwrap();
            // Settings may have changed since this tick read them. A held lock means a change is
            // in progress, and its owner publishes the result.
            if let Ok(preferences) = self.preferences.try_lock() {
                live.preferences = preferences.current();
            }
            if let Ok(policy) = self.policy.try_lock() {
                live.policy_settings = policy.current();
            }
            if let Availability::Available { value } = &snapshot.temperatures
                && let Some(cpu) = value.cpu_celsius
            {
                live.temp_history.push(cpu);
                if live.temp_history.len() > MAX_TRAY_HISTORY_POINTS {
                    let excess = live.temp_history.len() - MAX_TRAY_HISTORY_POINTS;
                    live.temp_history.drain(..excess);
                }
            }
            if self.samples.telemetry.publish(sample) {
                let mut snapshot = snapshot;
                if !need_procs
                    && matches!(snapshot.top_processes, Availability::NotPresent)
                    && let Some(prev) = live.telemetry.take()
                {
                    snapshot.top_processes = prev.top_processes;
                }
                live.fan_actuation_status = snapshot.fan_actuation_status.clone();
                live.telemetry = Some(snapshot);
            }
            if let Some(extras) = extras {
                self.samples.publish_extras(&mut live, extras);
            }
            if let Some(payload) = history_payload {
                self.history.publish(&mut live, payload);
            }
            live.agent_hooks = self.hooks_state.status();
            if let Some(ports) = ports_update {
                self.samples.publish_ports(&mut live, ports);
            }
            if let Some(devices) = devices_update {
                self.samples.publish_devices(&mut live, devices);
            }
            self.samples
                .publish_awake(&mut live, &self.awake, fresh_assertions);
        }

        if push_ui {
            self.push_live_to_ui();
        }
    }

    pub fn set_active_tab(self: &Arc<Self>, tab: AppTab) {
        let prev = self.active_tab.swap(tab.to_index(), Ordering::Relaxed);
        if prev != tab.to_index()
            && (self.window_visible.load(Ordering::Relaxed)
                || self.island_expanded.load(Ordering::Relaxed))
        {
            self.refresh_in_background();
        }
    }

    pub fn refresh_in_background(self: &Arc<Self>) {
        if self.refresh_gate.claim() {
            let rt = self.clone();
            std::thread::spawn(move || rt.refresh_gate.run_claimed(|| rt.refresh()));
        }
    }

    /// Returns at once if a refresh is already running; that one then runs again.
    pub fn refresh_now(&self) {
        if self.refresh_gate.claim() {
            self.refresh_gate.run_claimed(|| self.refresh());
        }
    }

    fn refresh(&self) {
        let sample = self.samples.telemetry.start();
        let snapshot = statpulse_core::telemetry_snapshot();
        let prefs = self.preferences.lock().unwrap().current();
        let tab = AppTab::from_index(self.active_tab.load(Ordering::Relaxed));
        let (plan, history_window) = {
            let live = self.live.lock().unwrap();
            (
                RefreshPlan::for_tab(tab, prefs.enabled_features.devices, &live),
                live.history_window.clone(),
            )
        };
        let extras = self.samples.extras.sample(|| {
            system_extras::collect_system_extras_scoped(extras_sections_for(tab, &prefs))
        });
        let ports_sample = self.samples.ports.start();
        let ports_update = ports::list_listening_ports_fast()
            .ok()
            .map(|ports| (ports_sample, ports));
        let devices_update = plan.collect_devices.then(|| self.samples.collect_devices());
        let fresh_assertions = plan.collect_sleep_assertions.then(|| {
            self.samples
                .assertions
                .sample(statpulse_core::awake::read_sleep_assertions)
        });
        let history_payload = plan
            .collect_history_payload
            .then(|| self.history.ordered_payload(&history_window));
        {
            let mut live = self.live.lock().unwrap();
            if self.samples.telemetry.publish(sample) {
                live.fan_actuation_status = snapshot.fan_actuation_status.clone();
                live.telemetry = Some(snapshot);
            }
            self.samples.publish_extras(&mut live, extras);
            if let Some(payload) = history_payload {
                self.history.publish(&mut live, payload);
            }
            if let Some(ports) = ports_update {
                self.samples.publish_ports(&mut live, ports);
            }
            if let Some(devices) = devices_update {
                self.samples.publish_devices(&mut live, devices);
            }
            live.agent_hooks = self.hooks_state.status();
            self.samples
                .publish_awake(&mut live, &self.awake, fresh_assertions);
        }
        self.push_live_to_ui();
    }

    pub fn apply_preference(&self, change: ApplicationPreferenceChange) -> Result<(), String> {
        let _pub_guard = self.publication.lock().unwrap();
        // Saving writes every preference, so take in changes made elsewhere first.
        let adopted_window = self.adopt_external_preferences(&_pub_guard);
        let (previous, next) = {
            let mut preferences = self.preferences.lock().unwrap();
            let previous = preferences.current();
            match preferences.update(change) {
                Ok(next) => (previous, next),
                Err(error) => {
                    // The window already shows the change: take it back.
                    let current = preferences.current();
                    drop(preferences);
                    self.live.lock().unwrap().preferences = current;
                    let message = format!("Setting not saved: {error}");
                    *self.save_error.lock().unwrap() = Some(message.clone());
                    self.show_status(message);
                    return Err(error);
                }
            }
        };
        if let Some(message) = self.save_error.lock().unwrap().take() {
            let mut live = self.live.lock().unwrap();
            if live.status_message.as_ref() == Some(&message) {
                live.status_message = None;
            }
        }
        let show_window = self.publish_preferences(previous, next);
        drop(_pub_guard);
        if show_window || adopted_window {
            self.refresh_now();
        }
        Ok(())
    }

    /// Skips a round while a change or import is in progress; the next one catches up.
    fn adopt_external_settings(&self) {
        if let Ok(publication) = self.publication.try_lock() {
            self.adopt_external_preferences(&publication);
            self.adopt_external_policy(&publication, &mut self.policy.lock().unwrap());
        }
    }

    /// Returns whether it opened the window.
    fn adopt_external_preferences(&self, _publication: &MutexGuard<()>) -> bool {
        let adopted = {
            let mut module = self.preferences.lock().unwrap();
            let current = module.current();
            externally_changed(
                &self.app_data_dir.join(profile_files::PREFERENCES_FILE),
                &mut self.preferences_seen.lock().unwrap(),
                &current,
                || {
                    let files = ProfileFiles::new(self.app_data_dir.clone());
                    let Some(mut next) = PreferencesStore::load(&files)? else {
                        return Ok(None);
                    };
                    preferences::validate(&next)?;
                    // The login item lives in macOS; the file's copy can be out of date.
                    next.launch_at_login = current.launch_at_login;
                    Ok(Some(next))
                },
            )
            .map(|next| {
                module.accept_import(next.clone());
                (current, next)
            })
        };
        adopted.is_some_and(|(previous, next)| self.publish_preferences(previous, next))
    }

    fn adopt_external_policy(&self, _publication: &MutexGuard<()>, policy: &mut PolicyModule) {
        let current = policy.current();
        let next = externally_changed(
            &self.app_data_dir.join(profile_files::POLICY_FILE),
            &mut self.policy_seen.lock().unwrap(),
            &current,
            || {
                let files = ProfileFiles::new(self.app_data_dir.clone());
                let next = SettingsStore::load(&files)?;
                if let Some(next) = &next {
                    settings::validate(next)?;
                }
                Ok(next)
            },
        );
        if let Some(next) = next {
            let to_system_auto =
                next.mode == ThermalPolicyMode::SystemAuto && current.mode != next.mode;
            policy.accept_import(next);
            if to_system_auto {
                let _ = policy.force_restore_system_auto();
                // The restore also ended any Dust Blast.
                self.live.lock().unwrap().dust_blast_secs = 0;
            }
        }
    }

    fn update_policy(&self, change: ThermalPolicyChange) -> Result<(), String> {
        let publication = self.publication.lock().unwrap();
        let mut policy = self.policy.lock().unwrap();
        self.adopt_external_policy(&publication, &mut policy);
        let result = policy.update(change);
        // Still under the policy lock, so settings reach the UI in the order they were saved.
        self.live.lock().unwrap().policy_settings = policy.current();
        result.map(|_| ())
    }

    /// Returns whether it opened the window.
    fn publish_preferences(
        &self,
        previous: ApplicationPreferences,
        next: ApplicationPreferences,
    ) -> bool {
        let previous_layout = previous.layout_density;
        let next_layout = next.layout_density;
        if shortcuts::changed(&previous, &next) {
            self.refresh_shortcuts();
        }
        let layout_changed = previous_layout != next_layout;
        let show_window = crate::workspace::opens_window(
            previous_layout,
            next_layout,
            self.island_expanded.load(Ordering::Relaxed),
            self.window_visible.load(Ordering::Relaxed),
        );
        let _ = self.telemetry_interval_tx.send(next.telemetry_interval_ms);
        self.prometheus.update(
            next.prometheus_exporter_enabled,
            next.prometheus_exporter_port,
        );
        system_extras::set_workspace_roots(next.workspace_roots.clone());
        system_extras::set_enabled_features(next.enabled_features);
        let assertions = (previous.keep_awake_rules != next.keep_awake_rules
            || previous.enabled_features.awake != next.enabled_features.awake)
            .then(|| {
                self.samples
                    .assertions
                    .sample(|| update_awake_rules(&self.awake, &next).assertions)
            });

        {
            let mut live = self.live.lock().unwrap();
            self.normal_window_size
                .lock()
                .unwrap()
                .layout_changed(previous_layout, next_layout);
            live.preferences = next;
            if assertions.is_some() {
                self.samples
                    .publish_awake(&mut live, &self.awake, assertions);
            }
        }
        if layout_changed && let Some(app) = self.app_slot.lock().unwrap().as_ref() {
            if show_window {
                self.window_visible.store(true, Ordering::SeqCst);
                app.update(|state, _| state.set_tab(state.active_tab));
                app.open();
            }
            if self.window_visible.load(Ordering::Relaxed) {
                app.update(move |_, tx| tx.resize_window(layout_window_size(next_layout)));
            }
        }
        self.sync_tray_click_policy(previous_layout, next_layout);
        self.push_live_to_ui();
        show_window
    }

    pub fn select_thermal_mode(&self, mode: ThermalPolicyMode) -> Result<(), String> {
        self.update_policy(ThermalPolicyChange::SelectMode(mode))?;
        self.live.lock().unwrap().dust_blast_secs = 0;
        self.push_live_to_ui();
        Ok(())
    }

    pub fn start_dust_blast(self: &Arc<Self>) {
        let snapshot = self
            .live
            .lock()
            .unwrap()
            .telemetry
            .clone()
            .unwrap_or_else(statpulse_core::telemetry_snapshot);
        let result = self.policy.lock().unwrap().start_dust_blast(&snapshot);
        let id = match result {
            Ok(id) => id,
            Err(err) => {
                self.live.lock().unwrap().status_message =
                    Some(format!("Dust Blast could not start: {err}"));
                self.push_live_to_ui();
                return;
            }
        };
        {
            let mut live = self.live.lock().unwrap();
            live.dust_blast_secs = 15;
            live.status_message = Some("Dust Blast started (15 seconds)".into());
        }
        self.push_live_to_ui();

        let runtime = self.clone();
        self.tokio.spawn(async move {
            for remaining in (0..15).rev() {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !runtime.policy.lock().unwrap().dust_blast_is_active(id) {
                    return;
                }
                {
                    let mut live = runtime.live.lock().unwrap();
                    live.dust_blast_secs = remaining;
                }
                runtime.push_live_to_ui();
            }
            let result = runtime.policy.lock().unwrap().finish_dust_blast(id);
            {
                let mut live = runtime.live.lock().unwrap();
                live.dust_blast_secs = 0;
                live.status_message = Some(match result {
                    Ok(()) => "Dust Blast finished".into(),
                    Err(err) => format!("Could not restore fan control after Dust Blast: {err}"),
                });
            }
            runtime.push_live_to_ui();
        });
    }

    pub fn cancel_dust_blast(&self) {
        let result = self.policy.lock().unwrap().cancel_dust_blast();
        {
            let mut live = self.live.lock().unwrap();
            live.dust_blast_secs = 0;
            live.status_message = Some(match result {
                Ok(()) => "Dust Blast stopped".into(),
                Err(err) => {
                    format!("Could not restore fan control after stopping Dust Blast: {err}")
                }
            });
        }
        self.push_live_to_ui();
    }

    pub fn set_keep_awake(&self, enabled: bool, duration_secs: Option<u64>) {
        let result = self
            .awake
            .lock()
            .unwrap()
            .set_keep_awake(enabled, duration_secs);
        let assertions = self
            .samples
            .assertions
            .sample(statpulse_core::awake::read_sleep_assertions);
        {
            let mut live = self.live.lock().unwrap();
            self.samples
                .publish_awake(&mut live, &self.awake, Some(assertions));
            live.status_message = Some(match result {
                Ok(()) if enabled => "Keep Awake started".into(),
                Ok(()) => "Keep Awake stopped".into(),
                Err(err) => format!("Keep Awake could not start: {err}"),
            });
        }
        self.push_live_to_ui();
    }

    pub fn toggle_keep_awake_rule(&self, field: &str) {
        let current = self.preferences.lock().unwrap().current().keep_awake_rules;
        let mut next = current;
        match field {
            "awake_rule_ac" => next.while_on_ac = !next.while_on_ac,
            "awake_rule_ports" => next.while_ports_active = !next.while_ports_active,
            "awake_rule_ai" => next.while_ai_agents_active = !next.while_ai_agents_active,
            _ => return,
        }
        let _ =
            self.apply_preference(ApplicationPreferenceChange::SetKeepAwakeRules { value: next });
    }

    pub fn execute_quick_switch(&self, id: QuickSwitchId) {
        let result = system_extras::run_quick_switch(id);
        let msg = match result {
            Ok(_) => format!("{} applied", id.label()),
            Err(e) => format!("{} failed: {e}", id.label()),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.push_live_to_ui();
    }

    pub fn run_maintenance(&self, id: &str) {
        let msg = match id {
            "maint_cleanup_orphans" => match system_extras::cleanup_orphaned_dev_servers() {
                Ok(n) => format!("Cleaned {n} orphaned dev server(s)"),
                Err(e) => format!("Cleanup failed: {e}"),
            },
            "maint_flush_dns" => match system_extras::run_maintenance_action("flush_dns") {
                Ok(m) => m,
                Err(e) => format!("DNS flush failed: {e}"),
            },
            "maint_purge_ram" => match system_extras::run_maintenance_action("purge_ram") {
                Ok(m) => m,
                Err(e) => format!("RAM purge failed: {e}"),
            },
            _ => return,
        };
        let extras = self
            .samples
            .extras
            .sample(system_extras::collect_system_extras);
        {
            let mut live = self.live.lock().unwrap();
            live.status_message = Some(msg);
            self.samples.publish_extras(&mut live, extras);
        }
        self.push_live_to_ui();
    }

    /// Call on the UI thread, so selections apply in the order they were made.
    pub fn select_history_window(&self, window: &str) {
        self.live.lock().unwrap().history_window = window.into();
    }

    pub fn refresh_history(&self) {
        let window = self.live.lock().unwrap().history_window.clone();
        let payload = self.history.ordered_payload(&window);
        self.history
            .publish(&mut self.live.lock().unwrap(), payload);
        self.push_live_to_ui();
    }

    pub fn toggle_recording(&self) {
        let active = self.live.lock().unwrap().recording_active;
        let Some(payload) = self.history.toggle_recording(!active) else {
            return;
        };
        self.live.lock().unwrap().status_message = Some(if payload.recording_active {
            "Recording telemetry session".into()
        } else {
            "Stopped telemetry recording".into()
        });
        self.refresh_history();
    }

    pub fn export_history_csv(&self) {
        let window = self.live.lock().unwrap().history_window.clone();
        let result = self
            .history
            .state
            .lock()
            .unwrap()
            .1
            .export_history(&window, "csv");
        match result {
            Ok(csv) => {
                copy_to_macos_clipboard(&csv);
                self.live.lock().unwrap().status_message =
                    Some(format!("Copied {window} telemetry CSV to clipboard"));
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("CSV export failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn start_focus_timer(self: &Arc<Self>, minutes: u32) {
        let secs = minutes.saturating_mul(60).max(60);
        let epoch = self.focus_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut live = self.live.lock().unwrap();
            live.focus_remaining_secs = secs;
            live.status_message = Some(format!("Focus timer started ({minutes}m)"));
        }
        self.push_live_to_ui();

        let runtime = self.clone();
        self.tokio.spawn(async move {
            let mut remaining = secs;
            while remaining > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if runtime.focus_epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }
                remaining -= 1;
                runtime.live.lock().unwrap().focus_remaining_secs = remaining;
                runtime.push_live_to_ui();
            }
            if runtime.focus_epoch.load(Ordering::SeqCst) != epoch {
                return;
            }
            let id = runtime.next_alert_id.fetch_add(1, Ordering::Relaxed);
            *runtime.island_alert.lock().unwrap() = Some(IslandAlert {
                id,
                title: "Focus session complete".into(),
                detail: Some(format!("{minutes}m deep work finished")),
                tone: "good",
                tab: Some(AppTab::Awake),
                expires_at_ms: clock::now_unix_ms() + 6_000,
            });
            runtime.live.lock().unwrap().status_message = Some("Focus session complete".into());
            runtime.push_live_to_ui();
        });
    }

    pub fn stop_focus_timer(&self) {
        self.focus_epoch.fetch_add(1, Ordering::SeqCst);
        let mut live = self.live.lock().unwrap();
        live.focus_remaining_secs = 0;
        live.status_message = Some("Focus timer stopped".into());
        drop(live);
        self.push_live_to_ui();
    }

    pub fn set_fan_speed(&self, fan_id: usize, rpm: i32) {
        let snapshot = self.live.lock().unwrap().telemetry.clone();
        let res = self.policy.lock().unwrap().direct_actuation(
            DirectFanActuationRequest::Target { fan_id, rpm },
            snapshot.as_ref(),
        );
        if let Err(err) = res {
            self.live.lock().unwrap().status_message = Some(format!("Fan speed failed: {err}"));
        } else {
            self.refresh_now();
            return;
        }
        self.push_live_to_ui();
    }

    pub fn set_fan_mode(&self, fan_id: usize, manual: bool, rpm: Option<i32>) {
        let request = if manual {
            DirectFanActuationRequest::Target {
                fan_id,
                rpm: rpm.unwrap_or(2400),
            }
        } else {
            DirectFanActuationRequest::SystemAuto { fan_id }
        };
        let snapshot = self.live.lock().unwrap().telemetry.clone();
        let res = self
            .policy
            .lock()
            .unwrap()
            .direct_actuation(request, snapshot.as_ref());
        if let Err(err) = res {
            self.live.lock().unwrap().status_message = Some(format!("Fan mode failed: {err}"));
            self.push_live_to_ui();
        } else {
            self.refresh_now();
        }
    }

    pub fn upsert_thermal_rule(&self, rule: ThermalRule) {
        match self.update_policy(ThermalPolicyChange::UpsertRule(rule)) {
            Ok(()) => {
                let mut live = self.live.lock().unwrap();
                live.status_message = Some("Thermal rule saved".into());
            }
            Err(err) => {
                self.live.lock().unwrap().status_message = Some(format!("Rule error: {err}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn delete_thermal_rule(&self, rule_id: String) {
        match self.update_policy(ThermalPolicyChange::DeleteRule(rule_id)) {
            Ok(()) => {
                let mut live = self.live.lock().unwrap();
                live.status_message = Some("Thermal rule removed".into());
            }
            Err(err) => {
                self.live.lock().unwrap().status_message = Some(format!("Delete failed: {err}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn install_fan_actuation_helper(&self) {
        let mut msg = None;
        if let Ok(exe) = std::env::current_exe()
            && let Some(resources) = exe
                .parent()
                .and_then(|p| p.parent())
                .map(|contents| contents.join("Resources/fan-actuation"))
        {
            match installer::install(&resources, false) {
                Ok(_) => msg = Some("Fan actuation daemon installed".into()),
                Err(e) => msg = Some(format!("Helper install failed: {e}")),
            }
        }
        let status = client::status();
        let mut live = self.live.lock().unwrap();
        live.fan_actuation_status = status;
        live.status_message = msg
            .or_else(|| Some("Helper bundle resources not found (run from packaged .app)".into()));
        drop(live);
        self.push_live_to_ui();
    }

    pub fn terminate_process(&self, target: system_extras::ProcessTarget, name: &str) {
        let pid = target.pid();
        let msg = match target.terminate() {
            Ok(()) => format!("Sent SIGTERM to {name} (PID {pid})"),
            Err(e) => format!("Terminate failed: {e}"),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.refresh_now();
    }

    pub fn set_process_paused(&self, target: system_extras::ProcessTarget, paused: bool) {
        let pid = target.pid();
        let msg = match target.set_paused(paused) {
            Ok(()) => format!("{} PID {pid}", if paused { "Paused" } else { "Resumed" }),
            Err(e) => format!("Signal failed: {e}"),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.refresh_now();
    }

    pub fn inspect_process(&self, target: system_extras::ProcessTarget) {
        match target.inspect() {
            Ok(details) => {
                self.live.lock().unwrap().inspected_process = Some(details);
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Inspect failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn clean_cache(&self, id: &str) {
        let res = system_extras::clean_rebuildable_cache(id);
        let mut live = self.live.lock().unwrap();
        match res {
            Ok(caches) => {
                if let Some(extras) = live.extras.as_mut() {
                    extras.caches = caches;
                }
                live.status_message = Some("Cache cleaned".into());
            }
            Err(e) => {
                live.status_message = Some(format!("Cache clean failed: {e}"));
            }
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn clean_stale_caches(&self) {
        let res = system_extras::clean_stale_rebuildable_caches(14);
        let mut live = self.live.lock().unwrap();
        match res {
            Ok((count, caches)) => {
                if let Some(extras) = live.extras.as_mut() {
                    extras.caches = caches;
                }
                live.status_message = Some(format!("Cleaned {count} stale cache(s)"));
            }
            Err(e) => {
                live.status_message = Some(format!("Clean failed: {e}"));
            }
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn thin_apfs_snapshots(&self) {
        let msg = match system_extras::thin_apfs_snapshots() {
            Ok(freed) => format!("Thinned {freed} APFS snapshot(s)"),
            Err(e) => format!("Thin snapshots failed: {e}"),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.refresh_now();
    }

    pub fn run_nvme_benchmark(&self) {
        {
            let mut live = self.live.lock().unwrap();
            live.nvme_benchmark_running = true;
        }
        self.push_live_to_ui();
        let res = system_extras::run_nvme_benchmark();
        let mut live = self.live.lock().unwrap();
        live.nvme_benchmark_running = false;
        match res {
            Ok(result) => live.nvme_benchmark = Some(result),
            Err(e) => live.status_message = Some(format!("NVMe benchmark failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn toggle_launch_agent(&self, plist_path: &str, enable: bool) {
        let res = system_extras::toggle_launch_agent(plist_path, enable);
        let mut live = self.live.lock().unwrap();
        match res {
            Ok(agents) => {
                if let Some(extras) = live.extras.as_mut() {
                    extras.launch_agents = agents;
                }
                live.status_message = Some(if enable {
                    "LaunchAgent enabled".into()
                } else {
                    "LaunchAgent disabled".into()
                });
            }
            Err(e) => live.status_message = Some(format!("LaunchAgent failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn control_container(&self, id: &str, action: &str) {
        let res = system_extras::control_container(id, action);
        let mut live = self.live.lock().unwrap();
        match res {
            Ok(containers) => {
                if let Some(extras) = live.extras.as_mut() {
                    extras.containers = containers;
                }
                live.status_message = Some(format!("Container {action} requested"));
            }
            Err(e) => live.status_message = Some(format!("Container failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn fetch_container_logs(&self, id: &str, name: &str) {
        match system_extras::fetch_container_logs(id, 80) {
            Ok(logs) => {
                let mut live = self.live.lock().unwrap();
                live.container_logs_target = Some((id.to_string(), name.to_string()));
                live.container_logs = Some(if logs.trim().is_empty() {
                    "(no log output)".into()
                } else {
                    logs
                });
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Logs failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn export_profile_json(&self) {
        let bundle = profile_files::ConfigurationBundle {
            version: 1,
            preferences: self.preferences.lock().unwrap().current(),
            thermal_policy: self.policy.lock().unwrap().current(),
        };
        let msg = match serde_json::to_string_pretty(&bundle) {
            Ok(json) => {
                copy_to_macos_clipboard(&json);
                let path = desktop_profile_path();
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(&path, &json) {
                    Ok(()) => format!("Exported profile to {} & clipboard", path.display()),
                    Err(e) => format!("Copied JSON to clipboard (write failed: {e})"),
                }
            }
            Err(e) => format!("Profile serialize failed: {e}"),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.push_live_to_ui();
    }

    pub fn import_profile_from_desktop(&self) {
        let path = desktop_profile_path();
        let msg = match std::fs::read_to_string(&path)
            .map_err(|e| format!("read {}: {e}", path.display()))
            .and_then(|raw| {
                serde_json::from_str::<profile_files::ConfigurationBundle>(&raw)
                    .map_err(|e| format!("invalid bundle JSON: {e}"))
            })
            .and_then(|bundle| {
                let _pub_guard = self.publication.lock().unwrap();
                let pf = ProfileFiles::new(self.app_data_dir.clone());
                let mut login = MacLoginItem::running()?;
                pf.import(&bundle, &mut login, || {
                    power_management::restore_system_auto();
                    Ok(())
                })?;
                let reloaded_prefs = ApplicationPreferencesModule::load(pf.clone(), login)?;
                let reloaded_policy = ThermalPolicyState::load(pf, ProductionFanActuation);
                let next_prefs = reloaded_prefs.current();
                let next_layout = next_prefs.layout_density;
                let previous = self.preferences.lock().unwrap().current();
                let previous_layout = previous.layout_density;
                let shortcuts_changed = shortcuts::changed(&previous, &next_prefs);
                *self.preferences.lock().unwrap() = reloaded_prefs;
                if shortcuts_changed {
                    self.refresh_shortcuts();
                }
                *self.policy.lock().unwrap() = reloaded_policy;
                let _ = self
                    .telemetry_interval_tx
                    .send(next_prefs.telemetry_interval_ms);
                self.prometheus.update(
                    next_prefs.prometheus_exporter_enabled,
                    next_prefs.prometheus_exporter_port,
                );
                system_extras::set_workspace_roots(next_prefs.workspace_roots.clone());
                system_extras::set_enabled_features(next_prefs.enabled_features);
                let assertions = self
                    .samples
                    .assertions
                    .sample(|| update_awake_rules(&self.awake, &next_prefs).assertions);
                let policy = self.policy.lock().unwrap();
                let mut live = self.live.lock().unwrap();
                live.preferences = next_prefs;
                live.policy_settings = policy.current();
                drop(policy);
                self.samples
                    .publish_awake(&mut live, &self.awake, Some(assertions));
                drop(live);
                self.sync_tray_click_policy(previous_layout, next_layout);
                Ok(format!("Imported profile from {}", path.display()))
            }) {
            Ok(ok_msg) => ok_msg,
            Err(err) => format!("Import failed: {err}"),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.push_live_to_ui();
    }

    pub fn reveal_in_finder(&self, path: &str) {
        if let Err(e) = system_extras::reveal_in_finder(path) {
            self.live.lock().unwrap().status_message = Some(format!("Reveal failed: {e}"));
            self.push_live_to_ui();
        }
    }

    pub fn run_network_quality(&self) {
        {
            let mut live = self.live.lock().unwrap();
            live.speed_test_running = true;
        }
        self.push_live_to_ui();
        let res = system_extras::run_network_quality();
        let mut live = self.live.lock().unwrap();
        live.speed_test_running = false;
        match res {
            Ok(result) => live.speed_test = Some(result),
            Err(e) => live.status_message = Some(format!("Speed test failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn refresh_app_connections(&self, process_name: &str) {
        match system_extras::list_app_connections(process_name) {
            Ok(conns) => {
                let mut live = self.live.lock().unwrap();
                live.app_connections_target = Some(process_name.to_string());
                live.app_connections = conns;
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("lsof failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn refresh_ports(&self) {
        ports::invalidate_ports_cache();
        let sample = self.samples.ports.start();
        match ports::list_listening_ports() {
            Ok(list) => {
                let mut live = self.live.lock().unwrap();
                self.samples.publish_ports(&mut live, (sample, list));
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Ports failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn probe_localhost_ports(&self) {
        let port_nums: Vec<u16> = self
            .live
            .lock()
            .unwrap()
            .ports
            .iter()
            .take(12)
            .map(|p| p.port)
            .collect();
        let probes = system_extras::probe_localhost_ports(&port_nums);
        self.live.lock().unwrap().port_probes = probes;
        self.push_live_to_ui();
    }

    pub fn refresh_devices(&self) {
        let devices = self.samples.collect_devices();
        let mut live = self.live.lock().unwrap();
        self.samples.publish_devices(&mut live, devices);
        drop(live);
        self.push_live_to_ui();
    }

    pub fn charge_top_up(&self) {
        let prefs = self.preferences.lock().unwrap().current();
        if !prefs.enabled_features.devices {
            return;
        }
        let battery = self.live.lock().unwrap().battery().cloned();
        if let Some(battery) = battery {
            let mut charge = self.charge_runtime.lock().unwrap();
            charge.top_up_active = true;
            charge_policy::enforce_charge_policy(&prefs.charge_limit, &battery, &mut charge);
        }
    }

    /// Returns whether the change succeeded. Does not refresh the shown mode.
    pub fn change_power_mode(&self, mode: &'static str) -> bool {
        let result = client::set_power_mode(mode);
        let changed = result.is_ok();
        let message = match result {
            Ok(()) => format!("Power mode set to {mode}"),
            Err(e) => format!("Power mode change failed: {e}"),
        };
        self.show_status(message);
        changed
    }

    pub fn set_audio_volume(&self, out: Option<u8>, inp: Option<u8>, muted: Option<bool>) {
        match system_extras::set_audio_volume(out, inp, muted) {
            Ok(audio) => {
                let mut live = self.live.lock().unwrap();
                if let Some(extras) = live.extras.as_mut() {
                    extras.audio = audio;
                }
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Audio failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn toggle_mic_mute(&self) {
        match system_extras::toggle_mic_mute() {
            Ok(audio) => {
                let mut live = self.live.lock().unwrap();
                if let Some(extras) = live.extras.as_mut() {
                    extras.audio = audio;
                }
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Mic mute failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn set_audio_device(&self, device_id: u32, kind: &str) {
        match system_extras::set_audio_device(device_id, kind) {
            Ok(audio) => {
                let mut live = self.live.lock().unwrap();
                if let Some(extras) = live.extras.as_mut() {
                    extras.audio = audio;
                }
                live.status_message = Some(format!("Switched default {kind} device"));
            }
            Err(e) => {
                self.live.lock().unwrap().status_message =
                    Some(format!("Audio device failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn set_app_audio_volume(&self, pid: u32, object_id: u32, volume: f32, muted: bool) {
        match system_extras::set_app_audio_volume(pid, object_id, volume, muted) {
            Ok(audio) => {
                let mut live = self.live.lock().unwrap();
                if let Some(extras) = live.extras.as_mut() {
                    extras.audio = audio;
                }
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Mixer failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn control_media_playback(&self, action: &str) {
        match system_extras::control_media_playback(action) {
            Ok(now_playing) => {
                let mut live = self.live.lock().unwrap();
                if let Some(extras) = live.extras.as_mut() {
                    extras.audio.now_playing = now_playing;
                }
            }
            Err(e) => {
                self.live.lock().unwrap().status_message = Some(format!("Media failed: {e}"));
            }
        }
        self.push_live_to_ui();
    }

    pub fn resolve_agent_approval(&self, id: &str, decision: &str) {
        let msg = match self.hooks_state.resolve_approval(id, decision) {
            Ok(true) => format!("Approval {decision}"),
            Ok(false) => "Approval request expired".into(),
            Err(e) => format!("Approval error: {e}"),
        };
        let mut live = self.live.lock().unwrap();
        live.agent_hooks = self.hooks_state.status();
        live.status_message = Some(msg);
        drop(live);
        self.push_live_to_ui();
    }

    pub fn install_claude_hooks(&self, enable: bool) {
        let msg = match agent_hooks::install_claude_code_hooks(enable, None) {
            Ok(installed) => {
                if installed {
                    "Claude Code hooks installed".into()
                } else {
                    "Claude Code hooks removed".into()
                }
            }
            Err(e) => format!("Claude hooks failed: {e}"),
        };
        let mut live = self.live.lock().unwrap();
        live.agent_hooks = self.hooks_state.status();
        live.status_message = Some(msg);
        drop(live);
        self.push_live_to_ui();
    }

    pub fn unload_ollama_model(&self, name: &str) {
        let res = system_extras::unload_ollama_model(name);
        let mut live = self.live.lock().unwrap();
        match res {
            Ok(models) => {
                if let Some(extras) = live.extras.as_mut() {
                    extras.ollama_models = models;
                }
                live.status_message = Some(format!("Unloaded {name}"));
            }
            Err(e) => live.status_message = Some(format!("Unload failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn stop_local_llm(&self, id: &str, name: &str, runtime: &str) {
        let res = system_extras::stop_local_llm(id, name, runtime);
        let mut live = self.live.lock().unwrap();
        match res {
            Ok(models) => {
                if let Some(extras) = live.extras.as_mut() {
                    extras.ollama_models = models;
                }
                live.status_message = Some(format!("Stopped {name}"));
            }
            Err(e) => live.status_message = Some(format!("Stop failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn benchmark_local_llm(&self, id: &str, model: &str, runtime: &str) {
        self.live.lock().unwrap().llm_benchmark_running = true;
        self.push_live_to_ui();
        let res = system_extras::benchmark_local_llm(id, model, runtime);
        let mut live = self.live.lock().unwrap();
        live.llm_benchmark_running = false;
        match res {
            Ok(result) => live.llm_benchmark = Some(result),
            Err(e) => live.status_message = Some(format!("Benchmark failed: {e}")),
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn open_in_editor(&self, path: &str) {
        if let Err(e) = system_extras::open_in_editor(path, None) {
            self.live.lock().unwrap().status_message = Some(format!("Open editor failed: {e}"));
            self.push_live_to_ui();
        }
    }

    pub fn run_user_script(&self, script_id: &str) {
        let msg = match system_extras::run_user_script(script_id) {
            Ok(out) => {
                if out.trim().is_empty() {
                    format!("Ran script {script_id}")
                } else {
                    out
                }
            }
            Err(e) => format!("Script failed: {e}"),
        };
        self.live.lock().unwrap().status_message = Some(msg);
        self.push_live_to_ui();
    }

    pub fn check_for_update(&self) {
        self.live.lock().unwrap().update_checking = true;
        self.push_live_to_ui();
        let res = app_update::check_for_update();
        let mut live = self.live.lock().unwrap();
        live.update_checking = false;
        match res {
            Ok(Some(offer)) => {
                live.status_message = Some(format!("Update v{} available", offer.version));
                live.update_offer = Some(offer);
            }
            Ok(None) => {
                live.update_offer = None;
                live.status_message = Some("StatPulse is up to date".into());
            }
            Err(e) => {
                live.status_message = Some(format!("Update check failed: {e}"));
            }
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn prepare_update(&self, version: &str) {
        self.live.lock().unwrap().update_preparing = true;
        self.push_live_to_ui();
        let res = app_update::prepare(version);
        let mut live = self.live.lock().unwrap();
        live.update_preparing = false;
        match res {
            Ok(()) => {
                live.update_ready_version = Some(version.to_string());
                live.status_message = Some(format!("Update v{version} downloaded & verified"));
            }
            Err(e) => {
                live.status_message = Some(format!("Download failed: {e}"));
            }
        }
        drop(live);
        self.push_live_to_ui();
    }

    pub fn install_update(self: &Arc<Self>, version: String) {
        let app = self.app_slot.lock().unwrap().clone();
        let Some(app) = app else {
            return;
        };
        if let Err(error) = self.history.begin_update() {
            self.show_install_failure(error);
            return;
        }
        shortcuts::clear();
        {
            let mut live = self.live.lock().unwrap();
            live.update_installing = true;
            live.status_message = Some(format!("Installing StatPulse v{version}..."));
        }
        self.push_live_to_ui();
        let runtime = self.clone();
        std::thread::spawn(move || {
            match app_update::install(&version, || {
                runtime
                    .history
                    .close()
                    .map_err(|error| format!("could not save telemetry history: {error}"))
            }) {
                Ok(()) => app.quit(),
                Err(error) => {
                    runtime.history.resume_after_failed_update();
                    runtime.refresh_shortcuts();
                    runtime.finish_install_failure(error);
                }
            }
        });
    }

    pub fn accept_history_handoff(&self) {
        self.history.accept_handoff();
        agent_hooks::spawn_hook_server(self.hooks_state.clone(), self.tokio.handle());
        self.refresh_history();
    }

    fn show_install_failure(&self, error: String) {
        self.live.lock().unwrap().status_message = Some(format!("Install failed: {error}"));
        self.push_live_to_ui();
    }

    fn finish_install_failure(&self, error: String) {
        {
            let mut live = self.live.lock().unwrap();
            live.update_installing = false;
            live.status_message = Some(format!("Install failed: {error}"));
        }
        self.push_live_to_ui();
    }

    fn refresh_shortcuts(&self) {
        if let Some(app) = self.app_slot.lock().unwrap().as_ref() {
            app.update(|state, _| {
                if let Some(runtime) = &state.runtime
                    && runtime.history.is_active()
                {
                    shortcuts::apply(&runtime.preferences.lock().unwrap().current());
                }
            });
        }
    }

    pub fn toggle_dashboard_shortcut(self: &Arc<Self>) {
        if self.layout_density() == LayoutDensity::DynamicIsland {
            if let Some(overlay) = self.island_slot.lock().unwrap().as_ref() {
                overlay.update(|state, tx| {
                    tx.animated();
                    if state.island_expanded || state.is_island_expanding() {
                        state.collapse_island();
                    } else {
                        state.expand_island();
                    }
                });
            }
        } else {
            let app = self.app_slot.lock().unwrap().clone();
            let tray_slot = self.tray_slot.lock().unwrap().clone();
            if let (Some(app), Some(slot)) = (app, tray_slot) {
                tray::toggle_popover_window(self, &app, &slot);
            }
        }
    }

    pub fn show_status(&self, message: String) {
        self.live.lock().unwrap().status_message = Some(message);
        self.push_live_to_ui();
    }

    pub fn discard_update(&self, version: &str) {
        if self.live.lock().unwrap().update_installing {
            return;
        }
        let _ = app_update::discard(version);
        let mut live = self.live.lock().unwrap();
        live.update_offer = None;
        live.update_ready_version = None;
        drop(live);
        self.push_live_to_ui();
    }

    pub fn shutdown(&self) {
        if let Err(error) = self.history.close() {
            eprintln!("statpulse-rune: could not save telemetry history: {error}");
        }
        self.awake.lock().unwrap().stop();
        power_management::restore_system_auto();
    }

    fn sync_tray_click_policy(&self, previous: LayoutDensity, next: LayoutDensity) {
        if tray::menu_on_primary_click(previous) == tray::menu_on_primary_click(next) {
            return;
        }
        // Rune configures the native click policy on creation, which requires the UI thread.
        if let Some(app) = self.app_slot.lock().unwrap().as_ref() {
            let tray_app = app.clone();
            app.update(move |state, _| {
                if let Some(runtime) = &state.runtime {
                    runtime.rebuild_tray(tray_app);
                }
            });
        }
    }

    fn rebuild_tray(self: &Arc<Self>, app: AppHandle<AppState>) {
        let Some(slot) = self.tray_slot.lock().unwrap().clone() else {
            return;
        };
        if self.layout_density() == LayoutDensity::DynamicIsland {
            let previous = slot.lock().unwrap().take();
            self.last_tray_icon_hash.store(0, Ordering::SeqCst);
            *self.last_tray_title.lock().unwrap() = None;
            *self.last_island_tray_key.lock().unwrap() = None;
            drop(previous);
            return;
        }
        let tray = match tray::build_tray(self, app, &slot) {
            Ok(tray) => tray,
            Err(error) => {
                eprintln!("statpulse-rune: could not update tray click behavior: {error}");
                return;
            }
        };
        let previous = {
            let mut guard = slot.lock().unwrap();
            self.last_tray_icon_hash.store(0, Ordering::SeqCst);
            *self.last_tray_title.lock().unwrap() = None;
            *self.last_island_tray_key.lock().unwrap() = None;
            guard.replace(tray)
        };
        drop(previous);
        self.push_live_to_ui();
    }

    fn apply_tray_render(
        &self,
        tray_render: Option<(statpulse_core::menu_bar::MenuBarPresentation, bool)>,
    ) {
        if let Some((presentation, keep_awake_active)) = tray_render
            && let Some(tray_arc) = self.tray_slot.lock().unwrap().as_ref()
            && let Ok(guard) = tray_arc.lock()
            && let Some(tray_handle) = guard.as_ref()
        {
            tray::apply_tray_presentation(
                tray_handle,
                presentation,
                keep_awake_active,
                &self.last_tray_icon_hash,
                &self.last_tray_title,
            );
        }
    }

    pub fn push_live_to_ui(&self) {
        let window_visible = self.window_visible.load(Ordering::Relaxed);
        let alert = self.current_island_alert();
        let tray_update = self.tray_update.lock().unwrap();
        let (tray_render, island_changed) = {
            let live = self.live.lock().unwrap();
            (
                self.tray_render(&live),
                self.island_changed(&live, alert.as_ref()),
            )
        };

        self.apply_tray_render(tray_render);
        drop(tray_update);
        if island_changed {
            self.sync_island(false, false);
        }
        if window_visible
            && let Some(app) = self.app_slot.lock().unwrap().as_ref()
            && self.window_update.request(UiUpdate::default())
        {
            app.update_if(|state, _| {
                let Some(rt) = &state.runtime else {
                    return false;
                };
                rt.window_update.take();
                if !rt.window_visible.load(Ordering::SeqCst) {
                    return false;
                }
                state.live = rt.snapshot_live();
                state.window_visible = true;
                true
            });
        }
    }

    fn tray_render(
        &self,
        live: &LiveData,
    ) -> Option<(statpulse_core::menu_bar::MenuBarPresentation, bool)> {
        let snapshot = live.telemetry.as_ref()?;
        let keep_awake_active = live.awake.keep_awake_active;
        let key = statpulse_core::menu_bar::dynamic_island_tray_key(
            snapshot,
            &live.preferences,
            keep_awake_active,
        );
        let mut last_key = self.last_island_tray_key.lock().unwrap();
        if key.is_some() && *last_key == key {
            return None;
        }
        *last_key = key;
        Some((
            statpulse_core::menu_bar::render_menu_bar(
                snapshot,
                &live.preferences,
                &live.temp_history,
            ),
            keep_awake_active,
        ))
    }

    fn island_changed(&self, live: &LiveData, alert: Option<&IslandAlert>) -> bool {
        let steady_collapsed = live.preferences.layout_density == LayoutDensity::DynamicIsland
            && !self.island_expanded.load(Ordering::SeqCst)
            && !self.island_expanding.load(Ordering::SeqCst)
            && !self.island_collapsing.load(Ordering::SeqCst)
            && *self.last_island_visible.lock().unwrap() == Some(true);
        !steady_collapsed
            || self.last_island_alert_id.load(Ordering::Relaxed) != alert.map_or(0, |a| a.id)
            || self.last_island_approval_count.load(Ordering::Relaxed)
                != live.agent_hooks.pending_approvals.len()
            || *self.last_collapsed_pill_key.lock().unwrap()
                != Some(island::collapsed_pill_key(live, alert))
    }
}

pub(crate) fn trim_live_data_to_pill(live: &mut LiveData) {
    const KEEP_COLLAPSED_HISTORY_SAMPLES: usize = 80;
    if live.history_samples.len() > KEEP_COLLAPSED_HISTORY_SAMPLES {
        let excess = live.history_samples.len() - KEEP_COLLAPSED_HISTORY_SAMPLES;
        live.history_samples.drain(..excess);
        live.history_samples.shrink_to_fit();
    }
    live.history_comparison = None;
    live.ports = Vec::new();
    live.port_probes = Vec::new();
    live.devices = None;
    live.container_logs = None;
    live.container_logs_target = None;
    live.inspected_process = None;
    live.app_connections = Vec::new();
    live.app_connections_target = None;
    live.awake.assertions = Vec::new();
    let keep_ai_tokens = live.preferences.alerts.enabled
        && (live.preferences.alerts.ai_5h_token_quota > 0
            || live.preferences.alerts.ai_burn_rate_usd_per_hour > 0);
    let agents_enabled = live.preferences.enabled_features.agents;
    if let Some(ex) = live.extras.as_mut() {
        ex.trim_to_pill_only(agents_enabled, keep_ai_tokens);
    }
}

fn build_history_sample(
    snap: &HardwareTelemetrySnapshot,
    extras: Option<&SystemExtrasSnapshot>,
) -> HistorySample {
    let temp = match &snap.temperatures {
        Availability::Available { value } => value.cpu_celsius.unwrap_or(0.0),
        _ => 0.0,
    };
    let gpu_temp = match &snap.temperatures {
        Availability::Available { value } => value.gpu_celsius.unwrap_or(0.0),
        _ => 0.0,
    };
    let fan_rpm = match &snap.fans {
        Availability::Available { value } => {
            value.first().map(|f| f.speed_rpm as f64).unwrap_or(0.0)
        }
        _ => 0.0,
    };
    let cpu = match &snap.top_processes {
        Availability::Available { value } => {
            value.iter().map(|p| p.cpu_percent).sum::<f64>().min(100.0)
        }
        _ => 0.0,
    };
    let bat_power = match &snap.battery {
        Availability::Available { value } => value.power_watts,
        _ => None,
    };
    let sys_power = extras
        .map(|e| e.silicon_power.package_watts)
        .filter(|w| *w > 0.0)
        .or(bat_power)
        .unwrap_or(0.0);
    let mem_pct = extras
        .map(|e| {
            if e.memory.total_gb > 0.0 {
                (e.memory.used_gb / e.memory.total_gb * 100.0).min(100.0)
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    let (net_down_kbps, net_up_kbps) = extras
        .filter(|e| matches!(e.network.counter_sample, Some(Ok(_))))
        .map(|e| {
            (
                Some(e.network.rx_bytes_per_sec / 1024.0),
                Some(e.network.tx_bytes_per_sec / 1024.0),
            )
        })
        .unwrap_or((None, None));
    HistorySample {
        ts_ms: snap.captured_at_unix_ms,
        temp,
        cpu,
        mem_pct,
        fan_rpm,
        sys_power,
        gpu_pct: gpu_temp,
        net_down_kbps,
        net_up_kbps,
    }
}

fn desktop_profile_path() -> std::path::PathBuf {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    home.join("Desktop/statpulse-profile.json")
}

pub fn copy_to_macos_clipboard(text: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if let Ok(mut child) = Command::new("/usr/bin/pbcopy")
        .stdin(Stdio::piped())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_history_saves_samples_before_the_periodic_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let history = RuntimeHistory::new(path.clone(), false);
        let mut sample = build_history_sample(&headless_fixture().telemetry.unwrap(), None);
        sample.ts_ms = clock::now_unix_ms();
        history.toggle_recording(true).unwrap();
        history.record_sample(sample.clone());
        assert!(!path.exists());

        history.close().unwrap();
        let saved = std::fs::read(&path).unwrap();
        let restored = TelemetryHistoryStore::new(Some(path.clone()));
        assert_eq!(restored.get_payload("1h").samples.len(), 1);
        assert_eq!(
            restored.get_payload("1h").recent_sessions[0].sample_count,
            1
        );

        sample.temp += 10.0;
        history.record_sample(sample);
        assert_eq!(history.get_payload("2m").samples.len(), 1);
        history.close().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), saved);
    }

    #[test]
    fn update_handoff_preserves_the_replacements_history_and_resumes_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let history = RuntimeHistory::new(path.clone(), false);
        let replacement = RuntimeHistory::new(path.clone(), true);
        let mut sample = build_history_sample(&headless_fixture().telemetry.unwrap(), None);
        sample.ts_ms = clock::now_unix_ms();
        history.toggle_recording(true).unwrap();
        history.record_sample(sample.clone());

        history.begin_update().unwrap();
        assert!(!history.is_active());
        let before = history.get_payload("2m");
        sample.temp += 10.0;
        history.record_sample(sample.clone());
        assert!(replacement.toggle_recording(true).is_none());
        replacement.record_sample(sample.clone());
        assert!(replacement.get_payload("2m").samples.is_empty());
        assert!(!path.exists());
        history.resume_after_failed_update();
        let after = history.get_payload("2m");
        assert!(after.recording_active);
        assert_eq!(
            after.active_recording_started_ms,
            before.active_recording_started_ms
        );
        assert_eq!(after.active_recording_samples, 2);
        assert_eq!(after.recent_sessions.len(), before.recent_sessions.len());

        history.begin_update().unwrap();
        history.close().unwrap();
        replacement.accept_handoff();
        let payload = replacement.get_payload("1h");
        assert_eq!(payload.recent_sessions[0].sample_count, 2);
        assert!(!payload.recording_active);
        assert_eq!(payload.samples[0].temp, sample.temp);
        assert!(history.toggle_recording(true).is_none());
        sample.temp += 10.0;
        replacement.record_sample(sample.clone());
        replacement.close().unwrap();
        history.close().unwrap();
        let restored = TelemetryHistoryStore::new(Some(path));
        assert_eq!(restored.get_payload("1h").samples[0].temp, sample.temp);
    }

    #[test]
    fn reloaded_preferences_replace_the_keep_awake_managers_rules() {
        let awake = Mutex::new(KeepAwakeManager::with_rules(KeepAwakeRules {
            while_on_ac: true,
            ..Default::default()
        }));
        let mut prefs = ApplicationPreferences::default();
        prefs.enabled_features.awake = false;
        prefs.keep_awake_rules.while_ports_active = true;

        let status = update_awake_rules(&awake, &prefs);
        assert_eq!(status.rules, prefs.keep_awake_rules);
        assert_eq!(awake.lock().unwrap().rules(), prefs.keep_awake_rules);
        assert!(!status.keep_awake_active);
    }

    #[test]
    fn periodic_awake_observation_skips_disabled_rules_and_discards_stale_conditions() {
        let rules = KeepAwakeRules {
            while_on_ac: true,
            ..Default::default()
        };
        let awake = Mutex::new(KeepAwakeManager::with_rules(rules));
        reevaluate_awake_rules(&awake, false, |_| panic!("disabled feature must not probe"));
        reevaluate_awake_rules(&awake, true, |observed_rules| {
            assert_eq!(*observed_rules, rules);
            awake
                .lock()
                .unwrap()
                .change_rules(|r| r.while_ports_active = true);
            RuleConditions {
                on_ac: true,
                dev_ports: 0,
                ai_active: false,
            }
        });
        let mut manager = awake.lock().unwrap();
        assert!(manager.rules().while_ports_active);
        assert!(!manager.is_active_fast());
    }

    #[test]
    fn periodic_charge_policy_runs_for_heat_protection_and_to_release_a_hold() {
        let mut prefs = ChargeLimitPreferences {
            enabled: false,
            heat_protection_enabled: false,
            ..Default::default()
        };
        let mut runtime = ChargePolicyRuntime::default();
        assert!(!periodic_charge_policy_active(&prefs, &runtime));
        prefs.enabled = true;
        assert!(periodic_charge_policy_active(&prefs, &runtime));
        prefs.enabled = false;
        prefs.heat_protection_enabled = true;
        assert!(periodic_charge_policy_active(&prefs, &runtime));
        prefs.heat_protection_enabled = false;
        runtime.last_applied_enabled = Some(false);
        assert!(periodic_charge_policy_active(&prefs, &runtime));
    }

    #[test]
    fn disabling_devices_retries_charging_restore_until_the_helper_confirms() {
        let mut runtime = ChargePolicyRuntime {
            holding: true,
            last_applied_enabled: Some(false),
            ..Default::default()
        };
        release_disabled_charge_hold(&mut runtime, || Err("helper unavailable".into()));
        assert_eq!(runtime.last_applied_enabled, Some(false));
        assert!(runtime.holding);

        let mut enabled = false;
        release_disabled_charge_hold(&mut runtime, || {
            enabled = true;
            Ok(())
        });
        assert!(enabled);
        assert_eq!(runtime.last_applied_enabled, None);
        assert!(!runtime.holding);
        release_disabled_charge_hold(&mut runtime, || panic!("no charge hold to release"));
    }

    #[test]
    fn missing_battery_releases_a_charge_hold_only_after_the_grace_period() {
        let held = || ChargePolicyRuntime {
            holding: true,
            last_applied_enabled: Some(false),
            ..Default::default()
        };
        let start = Instant::now();
        let mut runtime = held();
        let mut missing_since = None;
        for secs in [0, 5, 14] {
            release_charge_hold_without_battery(
                &mut runtime,
                &mut missing_since,
                start + Duration::from_secs(secs),
                || panic!("a short gap must not toggle charging"),
            );
        }
        let expired = start + BATTERY_MISSING_GRACE;
        release_charge_hold_without_battery(&mut runtime, &mut missing_since, expired, || {
            Err("helper unavailable".into())
        });
        assert_eq!(runtime.last_applied_enabled, Some(false));

        let mut enabled = false;
        release_charge_hold_without_battery(&mut runtime, &mut missing_since, expired, || {
            enabled = true;
            Ok(())
        });
        assert!(enabled && !runtime.holding);
        assert_eq!(runtime.last_applied_enabled, None);
        release_charge_hold_without_battery(&mut runtime, &mut missing_since, expired, || {
            panic!("no charge hold to release")
        });

        // A reading in between restarts the wait.
        runtime = held();
        missing_since = None;
        release_charge_hold_without_battery(&mut runtime, &mut missing_since, expired, || {
            panic!("the wait restarted")
        });
    }

    #[test]
    fn refresh_requests_during_a_run_share_one_rerun() {
        let gate = RefreshGate::default();
        let mut runs = 0;
        assert!(gate.claim());
        gate.run_claimed(|| {
            runs += 1;
            if runs == 1 {
                assert!(!gate.claim() && !gate.claim() && !gate.claim());
            }
        });
        assert_eq!(runs, 2);
        assert!(gate.claim());

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            gate.run_claimed(|| panic!("collector failed"));
        }));
        assert!(panicked.is_err());
        assert!(gate.claim());
    }

    #[test]
    fn a_sample_never_replaces_one_that_started_later() {
        let order = SampleOrder::default();
        let slow = order.start();
        let fast = order.start();
        assert!(order.publish(fast));
        assert!(!order.publish(slow));
        assert!(order.publish(order.start()));
    }

    #[test]
    fn each_collector_keeps_its_own_order() {
        let orders = SampleOrders::default();
        let fixture = headless_fixture();
        let (ports, devices) = (fixture.ports.clone(), fixture.devices.clone().unwrap());
        let mut live = LiveData::default();

        // A refresh starts every collector, then a newer sample lists only the ports.
        let old_ports = orders.ports.sample(Vec::new);
        let old_devices = orders.devices.sample(|| (devices, "Low Power".into()));
        let old_extras = orders.extras.sample(|| fixture.extras.clone().unwrap());
        let new_ports = orders.ports.sample(|| ports.clone());
        orders.publish_ports(&mut live, new_ports);

        orders.publish_ports(&mut live, old_ports);
        assert_eq!(live.ports.len(), ports.len());
        assert_eq!(live.open_ports_count, ports.len());
        orders.publish_devices(&mut live, old_devices);
        assert_eq!(live.macos_power_mode, "Low Power");
        orders.publish_extras(&mut live, old_extras);
        assert!(live.extras.is_some());
    }

    #[test]
    fn older_assertions_never_replace_newer_ones() {
        let orders = SampleOrders::default();
        let awake = Mutex::new(KeepAwakeManager::with_rules(KeepAwakeRules::default()));
        let mut live = headless_fixture();
        let shown = live.awake.assertions.clone();
        assert!(!shown.is_empty());
        let old = orders.assertions.sample(Vec::new);
        let new = orders.assertions.sample(|| shown.clone());
        orders.publish_awake(&mut live, &awake, Some(new));
        orders.publish_awake(&mut live, &awake, Some(old));
        assert_eq!(live.awake.assertions.len(), shown.len());
        orders.publish_awake(&mut live, &awake, None);
        assert_eq!(live.awake.assertions.len(), shown.len());
    }

    #[test]
    fn pushes_share_one_pending_ui_update_until_it_runs() {
        let pending = PendingUpdate::default();
        assert!(pending.request(UiUpdate::default()));
        assert!(!pending.request(UiUpdate {
            animated: true,
            release_heap: false,
        }));
        assert!(!pending.request(UiUpdate {
            animated: false,
            release_heap: true,
        }));
        assert_eq!(
            pending.take(),
            UiUpdate {
                animated: true,
                release_heap: true,
            }
        );
        assert!(pending.request(UiUpdate::default()));
        assert_eq!(pending.take(), UiUpdate::default());
    }

    #[test]
    fn refresh_runs_slow_collectors_only_for_their_tab_or_when_empty() {
        let mut live = headless_fixture();
        assert!(live.devices.is_some());
        assert!(!live.awake.assertions.is_empty());
        let plan = |tab, live: &LiveData| RefreshPlan::for_tab(tab, true, live);
        for tab in AppTab::ALL {
            let p = plan(tab, &live);
            assert_eq!(p.collect_devices, tab == AppTab::Devices);
            assert_eq!(p.collect_sleep_assertions, tab == AppTab::Awake);
            assert_eq!(
                p.collect_history_payload,
                matches!(tab, AppTab::Home | AppTab::Fans | AppTab::Network)
            );
        }
        live.devices = None;
        live.awake.assertions.clear();
        assert!(plan(AppTab::Home, &live).collect_devices);
        assert!(plan(AppTab::Home, &live).collect_sleep_assertions);
        assert!(!RefreshPlan::for_tab(AppTab::Home, false, &live).collect_devices);
    }

    #[test]
    fn history_for_a_window_no_longer_selected_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let history = RuntimeHistory::new(dir.path().join("history.json"), false);
        let mut live = headless_fixture();
        live.history_window = "1h".into();
        let shown = live.history_samples.len();
        assert!(shown > 0);
        history.publish(&mut live, history.ordered_payload("2m"));
        assert_eq!(live.history_samples.len(), shown);
        history.publish(&mut live, history.ordered_payload("1h"));
        assert!(live.history_samples.is_empty());
    }

    #[test]
    fn a_payload_from_before_a_recording_change_never_replaces_a_later_one() {
        let dir = tempfile::tempdir().unwrap();
        let history = RuntimeHistory::new(dir.path().join("history.json"), false);
        let mut live = headless_fixture();
        let window = live.history_window.clone();
        let stale = history.ordered_payload(&window);
        history.toggle_recording(true).unwrap();
        history.publish(&mut live, history.ordered_payload(&window));
        assert!(live.recording_active);
        history.publish(&mut live, stale);
        assert!(live.recording_active);
    }

    #[test]
    fn a_charge_limit_saved_by_another_process_is_adopted_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(profile_files::PREFERENCES_FILE);
        let mut files = ProfileFiles::new(dir.path().to_path_buf());
        let mut current = ApplicationPreferences::default();
        PreferencesStore::save(&mut files, &current).unwrap();
        let mut seen = None;
        let mut check = |current: &ApplicationPreferences| {
            let mut reads = 0;
            let next = externally_changed(&path, &mut seen, current, || {
                reads += 1;
                PreferencesStore::load(&ProfileFiles::new(dir.path().to_path_buf()))
            });
            (next, reads)
        };
        assert_eq!(check(&current), (None, 1));
        assert_eq!(check(&current), (None, 0));

        let mut external = current.clone();
        external.charge_limit.enabled = !external.charge_limit.enabled;
        PreferencesStore::save(&mut files, &external).unwrap();
        assert_eq!(check(&current), (Some(external.clone()), 1));
        current = external;
        assert_eq!(check(&current), (None, 0));

        // The app's own save is not a change to adopt.
        current.charge_limit.limit_percent = 70;
        PreferencesStore::save(&mut files, &current).unwrap();
        assert_eq!(check(&current), (None, 1));
        assert_eq!(check(&current), (None, 0));
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_reported_and_taken_back_in_the_window() {
        use rune::{App, AppSpec, Env};

        let dir = tempfile::tempdir().unwrap();
        let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
        // Without a background refresh, only the change itself updates the window.
        assert!(runtime.refresh_gate.claim());
        runtime.window_visible.store(true, Ordering::SeqCst);
        let rt = runtime.clone();
        let size = (460.0, 720.0);
        let app = App::new(AppSpec::new(
            "StatPulse",
            size,
            || AppState::new(None, headless_fixture(), true),
            crate::shell::view,
        ))
        .init(move || {
            let mut state = AppState::new(Some(rt), headless_fixture(), true);
            // What the window shows from the click until the change is saved.
            state.live.preferences.traffic_light_menu_bar = true;
            state
        });
        *runtime.app_slot.lock().unwrap() = Some(app.handle());
        let mut window = app.headless_runtime(size, Env::default());
        window.frame(0.0);
        let path = dir.path().join(profile_files::PREFERENCES_FILE);
        std::fs::write(&path, "not json").unwrap();

        let change = ApplicationPreferenceChange::SetTrafficLightMenuBar { value: true };
        assert!(runtime.apply_preference(change).is_err());
        window.frame(0.1);

        assert!(!window.state.live.preferences.traffic_light_menu_bar);
        let message = window.state.live.status_message.as_deref();
        assert!(message.is_some_and(|message| message.starts_with("Setting not saved: ")));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");

        // The next change that is saved takes the message back, and no other one.
        std::fs::remove_file(path).unwrap();
        let change = |value| ApplicationPreferenceChange::SetTrafficLightMenuBar { value };
        runtime.apply_preference(change(true)).unwrap();
        window.frame(0.2);
        assert_eq!(window.state.live.status_message, None);
        runtime.show_status("Cache cleaned".into());
        runtime.apply_preference(change(false)).unwrap();
        window.frame(0.3);
        let message = window.state.live.status_message.as_deref();
        assert_eq!(message, Some("Cache cleaned"));
    }

    #[test]
    fn charge_limit_buttons_keep_what_the_mcp_server_saved_meanwhile() {
        use rune::{App, AppSpec, Env};

        // Tab, button, and what the click changes in the limit that is stored.
        type Expect = fn(&mut ChargeLimitPreferences);
        let buttons: [(AppTab, &str, Expect); 5] = [
            (AppTab::Settings, "set-cl-up", |c| c.limit_percent = 65),
            (AppTab::Settings, "set-cl-h-dn", |c| {
                c.heat_protection_celsius = 40
            }),
            (AppTab::Settings, "set-cl-h-tog", |c| {
                c.heat_protection_enabled = false
            }),
            (AppTab::Devices, "dev-cap-dn", |c| c.limit_percent = 55),
            (AppTab::Devices, "dev-charge-limit-btn", |_| {}),
        ];
        let mut wrong = Vec::new();
        for (tab, button, expect) in buttons {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(profile_files::PREFERENCES_FILE);
            let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
            assert!(runtime.refresh_gate.claim());
            let rt = runtime.clone();
            let size = (460.0, 2_400.0);
            let app = App::new(AppSpec::new(
                "StatPulse",
                size,
                || AppState::new(None, headless_fixture(), true),
                crate::shell::view,
            ))
            .init(move || {
                let mut state = AppState::new(Some(rt), headless_fixture(), true);
                state.active_tab = tab;
                state.live.preferences = ApplicationPreferences::default();
                state
            });
            let mut window = app.headless_runtime(size, Env::default());
            window.frame(0.0);

            // Saved after the window was drawn.
            let mut files = ProfileFiles::new(dir.path().to_path_buf());
            let mut stored = ApplicationPreferences::default();
            stored.charge_limit.enabled = true;
            stored.charge_limit.limit_percent = 60;
            stored.charge_limit.heat_protection_celsius = 42;
            PreferencesStore::save(&mut files, &stored).unwrap();
            let saved = std::fs::metadata(&path).unwrap().modified().unwrap();

            let (x, y) = window.find(button).expect(button);
            window.pointer_move(x, y);
            window.pointer_down(x, y);
            window.pointer_up(x, y);
            window.frame(0.02);
            wait_until(button, || {
                std::fs::metadata(&path)
                    .and_then(|file| file.modified())
                    .is_ok_and(|at| at != saved)
            });

            expect(&mut stored.charge_limit);
            let saved = PreferencesStore::load(&files).unwrap().unwrap();
            if saved.charge_limit != stored.charge_limit {
                wrong.push((button, saved.charge_limit));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn inspect_refuses_a_row_whose_pid_was_reused() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
        let mut state = AppState::new(Some(runtime), headless_fixture(), true);
        state.live.status_message = None;
        state.inspect_process(std::process::id(), 1);
        let message = state.live.status_message.as_deref();
        assert!(message.is_some_and(|message| message.contains("changed or exited")));
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn failed_power_mode_change_shows_its_message_in_a_closed_window() {
        use rune::{App, AppSpec, Env};

        for changed in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
            // Without a background refresh, only the change itself updates the window.
            assert!(runtime.refresh_gate.claim());
            let rt = runtime.clone();
            let size = (460.0, 720.0);
            let app = App::new(AppSpec::new(
                "StatPulse",
                size,
                || AppState::new(None, headless_fixture(), true),
                crate::shell::view,
            ))
            .init(move || AppState::new(Some(rt), headless_fixture(), true));
            *runtime.app_slot.lock().unwrap() = Some(app.handle());
            let mut window = app.headless_runtime(size, Env::default());
            window.frame(0.0);

            let rt = runtime.clone();
            std::thread::spawn(move || {
                crate::deep_link::change_power_mode(
                    &rt,
                    |rt| {
                        rt.show_status("Power mode change failed: test".into());
                        changed
                    },
                    |_| {},
                );
            })
            .join()
            .unwrap();
            window.frame(0.1);

            assert_eq!(runtime.window_visible.load(Ordering::SeqCst), !changed);
            let message = window.state.live.status_message.as_deref();
            assert_eq!(message == Some("Power mode change failed: test"), !changed);
        }
    }

    #[test]
    fn a_profile_import_can_always_take_the_policy_lock() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
        let files = ProfileFiles::new(dir.path().to_path_buf());
        let publication = runtime.publication.lock().unwrap();
        let writers = files
            .with_writable(|| {
                // Like an import: the file is written, and the file lock is still held.
                let saved = serde_json::json!({ (profile_files::POLICY_KEY): {
                    "mode": ThermalPolicyMode::Performance, "rules": []
                }});
                std::fs::write(
                    dir.path().join(profile_files::POLICY_FILE),
                    saved.to_string(),
                )
                .unwrap();
                let tick = runtime.clone();
                let update = runtime.clone();
                let writers = [
                    std::thread::spawn(move || tick.adopt_external_settings()),
                    std::thread::spawn(move || {
                        update
                            .update_policy(ThermalPolicyChange::SelectMode(
                                ThermalPolicyMode::Quiet,
                            ))
                            .unwrap()
                    }),
                ];
                std::thread::sleep(Duration::from_millis(200));
                let free = runtime.policy.try_lock().is_ok();
                Ok((free, writers))
            })
            .unwrap();
        drop(publication);
        let (free, writers) = writers;
        for writer in writers {
            writer.join().unwrap();
        }
        assert!(free, "a writer waits for the file lock with policy held");
        assert_eq!(
            runtime.live.lock().unwrap().policy_settings.mode,
            ThermalPolicyMode::Quiet
        );
    }

    #[test]
    fn a_saved_policy_is_published_before_the_next_change_can_start() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
        let live = runtime.live.lock().unwrap();
        let update = runtime.clone();
        let writer = std::thread::spawn(move || {
            update
                .select_thermal_mode(ThermalPolicyMode::Quiet)
                .unwrap()
        });
        let path = dir.path().join(profile_files::POLICY_FILE);
        wait_until("the change is saved", || path.exists());
        std::thread::sleep(Duration::from_millis(100));
        assert!(runtime.policy.try_lock().is_err());
        drop(live);
        writer.join().unwrap();
        assert_eq!(
            runtime.live.lock().unwrap().policy_settings.mode,
            ThermalPolicyMode::Quiet
        );
    }

    #[test]
    fn a_tray_look_is_shown_before_the_next_one_is_computed() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
        {
            let mut live = runtime.live.lock().unwrap();
            live.telemetry = headless_fixture().telemetry;
            live.preferences.layout_density = LayoutDensity::DynamicIsland;
        }
        let tray = runtime.tray_slot.lock().unwrap();
        let push = runtime.clone();
        let pusher = std::thread::spawn(move || push.push_live_to_ui());
        wait_until("the look is computed", || {
            runtime.last_island_tray_key.lock().unwrap().is_some()
        });
        assert!(runtime.tray_update.try_lock().is_err());
        drop(tray);
        pusher.join().unwrap();
        assert!(runtime.tray_update.try_lock().is_ok());
    }

    #[test]
    fn a_payload_read_before_a_later_selection_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = StatPulseRuntime::with_profile(dir.path().into(), true).unwrap();
        runtime.select_history_window("1h");
        let slow = runtime.history.ordered_payload("1h");
        runtime.select_history_window("7d");
        runtime.refresh_history();
        let mut live = runtime.live.lock().unwrap();
        live.history_samples = headless_fixture().history_samples;
        let shown = live.history_samples.len();
        runtime.history.publish(&mut live, slow);
        assert_eq!(live.history_window, "7d");
        assert_eq!(live.history_samples.len(), shown);
    }

    #[test]
    fn an_unreadable_profile_file_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        std::fs::write(&path, "{}").unwrap();
        let mut seen = None;
        assert_eq!(
            externally_changed(&path, &mut seen, &1, || Err("import in progress".into())),
            None
        );
        assert_eq!(
            externally_changed(&path, &mut seen, &1, || Ok(Some(2))),
            Some(2)
        );
    }

    #[test]
    fn hidden_layout_change_displaces_last_visible_size() {
        let mut size = NormalWindowSize::default();
        size.remember((600.0, 710.0));

        size.layout_changed(LayoutDensity::DynamicIsland, LayoutDensity::DynamicIsland);
        assert_eq!(
            size.for_layout(LayoutDensity::DynamicIsland),
            (600.0, 710.0)
        );

        size.layout_changed(LayoutDensity::DynamicIsland, LayoutDensity::Compact);
        assert_eq!(
            size.for_layout(LayoutDensity::Compact),
            layout_window_size(LayoutDensity::Compact)
        );
    }

    #[test]
    fn history_does_not_repeat_cached_rates_after_a_failed_network_read() {
        let data = headless_fixture();
        let snapshot = data.telemetry.unwrap();
        let mut extras = data.extras.unwrap();
        let good = build_history_sample(&snapshot, Some(&extras));
        assert!(good.net_down_kbps.unwrap() > 0.0 && good.net_up_kbps.unwrap() > 0.0);

        extras.network.counter_sample = Some(Err(()));
        let failed = build_history_sample(&snapshot, Some(&extras));
        assert_eq!((failed.net_down_kbps, failed.net_up_kbps), (None, None));
        assert_eq!(failed.mem_pct, good.mem_pct);

        extras.network.counter_sample = None;
        let waiting = build_history_sample(&snapshot, Some(&extras));
        assert_eq!((waiting.net_down_kbps, waiting.net_up_kbps), (None, None));
    }

    #[test]
    fn hidden_ticks_gate_devices_ports_history_and_sleep_assertions() {
        for tick in [0_u64, 3, 4, 10, 12, 60] {
            let hidden = VisibleTickPlan::for_tick(false, AppTab::Home, tick);
            assert_eq!(
                hidden,
                VisibleTickPlan {
                    collect_devices: false,
                    collect_ports: false,
                    collect_history_payload: false,
                    collect_sleep_assertions: false,
                }
            );
        }

        assert_eq!(
            VisibleTickPlan::for_tick(true, AppTab::Home, 0),
            VisibleTickPlan {
                collect_devices: false,
                collect_ports: true,
                collect_history_payload: true,
                collect_sleep_assertions: false,
            }
        );
        assert_eq!(
            VisibleTickPlan::for_tick(true, AppTab::Devices, 10),
            VisibleTickPlan {
                collect_devices: true,
                collect_ports: false,
                collect_history_payload: false,
                collect_sleep_assertions: false,
            }
        );
        assert_eq!(
            VisibleTickPlan::for_tick(true, AppTab::Awake, 4),
            VisibleTickPlan {
                collect_devices: false,
                collect_ports: false,
                collect_history_payload: false,
                collect_sleep_assertions: true,
            }
        );
        assert_eq!(
            VisibleTickPlan::for_tick(true, AppTab::Ports, 3),
            VisibleTickPlan {
                collect_devices: false,
                collect_ports: true,
                collect_history_payload: false,
                collect_sleep_assertions: false,
            }
        );
    }

    #[test]
    fn extras_sections_map_tabs_and_ai_alerts() {
        let mut prefs = ApplicationPreferences::default();
        prefs.alerts.ai_5h_token_quota = 0;
        prefs.alerts.ai_burn_rate_usd_per_hour = 0;

        assert_eq!(
            extras_sections_for(AppTab::Home, &prefs),
            ExtrasSections::core_only()
        );
        assert!(extras_sections_for(AppTab::System, &prefs).storage_deep);
        assert!(extras_sections_for(AppTab::System, &prefs).system_host);
        assert!(extras_sections_for(AppTab::Agents, &prefs).agents_deep);
        assert!(extras_sections_for(AppTab::Agents, &prefs).ai_tokens);
        assert!(extras_sections_for(AppTab::Ports, &prefs).containers);
        assert!(extras_sections_for(AppTab::Network, &prefs).network_deep);
        assert!(extras_sections_for(AppTab::Volume, &prefs).audio_deep);
        assert!(!extras_sections_for(AppTab::Home, &prefs).audio_deep);

        prefs.alerts.enabled = true;
        prefs.alerts.ai_5h_token_quota = 100_000;
        assert!(extras_sections_for(AppTab::Home, &prefs).ai_tokens);
    }

    #[test]
    fn display_sleep_or_lock_raises_cadence_floor_below_lease_expiry() {
        assert_eq!(adaptive_floor_ms(false), 0);
        assert_eq!(adaptive_floor_ms(true), 4_000);
        assert_eq!(effective_tick_interval_ms(1_500, false), 1_500);
        assert_eq!(effective_tick_interval_ms(1_500, true), 4_000);
        assert_eq!(effective_tick_interval_ms(5_000, true), 5_000);
    }
}
