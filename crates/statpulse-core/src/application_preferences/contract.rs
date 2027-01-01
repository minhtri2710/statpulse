use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

pub const SUPPORTED_TELEMETRY_INTERVALS_MS: [u32; 3] = [1_000, 1_500, 2_500];

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeepAwakeRules {
    #[serde(default)]
    pub while_on_ac: bool,
    #[serde(default)]
    pub while_ports_active: bool,
    #[serde(default)]
    pub while_ai_agents_active: bool,
}

impl KeepAwakeRules {
    pub fn any_enabled(&self) -> bool {
        self.while_on_ac || self.while_ports_active || self.while_ai_agents_active
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TemperatureUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuBarStyle {
    #[default]
    CompactText,
    CombinedTempFan,
    CombinedTempPower,
    StackedReadout,
    TachometerGauge,
    SparklineMini,
    PerCoreBars,
    BarChart,
    Pie,
    Ring,
    Meter,
    UpDownGraph,
    BatteryIcon,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartPalette {
    #[default]
    Default,
    OkabeIto,
    Monochrome,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PopoverLook {
    #[default]
    LiquidGlass,
    Classic,
    TrafficLight,
    ThermalAmber,
    Terminal,
    Blueprint,
    Pill,
    Neon,
    Sunset,
    Badge,
    Mint,
    Bold,
    Catppuccin,
    TokyoNight,
    Nord,
    Gruvbox,
    RosePine,
    Dracula,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutDensity {
    #[default]
    Comfortable,
    Compact,
    DynamicIsland,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DynamicIslandDisplayMode {
    #[default]
    Primary,
    FollowCursor,
    AllDisplays,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomShortcutBinding {
    /// Carbon virtual key code (kVK_ANSI_*, kVK_F1..F20, kVK_Space, etc., 0..=127)
    pub key_code: u16,
    /// Modifier bitmask: 1 = Cmd (⌘), 2 = Shift (⇧), 4 = Option (⌥), 8 = Control (⌃)
    pub modifiers: u8,
    /// Formatted display label, e.g. "⌘⇧S" or "⌘⌥Space"
    pub label: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalShortcutPreset {
    Disabled,
    #[default]
    CmdShiftS,
    OptSpace,
    Custom,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AlertPreferences {
    pub enabled: bool,
    #[serde(default)]
    pub native_notifications: bool,
    pub high_cpu_celsius: u8,
    pub high_swap_mb: u32,
    pub low_disk_gb: u16,
    pub notify_charge_limit: bool,
    pub charge_limit_percent: u8,
    pub battery_heat_celsius: u8,
    #[serde(default)]
    pub ai_burn_rate_usd_per_hour: u16,
    #[serde(default = "default_true")]
    pub notify_agent_runaway: bool,
    #[serde(default)]
    pub ai_5h_token_quota: u64,
}

fn default_true() -> bool {
    true
}

impl Default for AlertPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            native_notifications: false,
            high_cpu_celsius: 85,
            high_swap_mb: 4096,
            low_disk_gb: 15,
            notify_charge_limit: false,
            charge_limit_percent: 80,
            battery_heat_celsius: 38,
            ai_burn_rate_usd_per_hour: 0,
            notify_agent_runaway: true,
            ai_5h_token_quota: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChargeLimitPreferences {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_charge_limit_pct")]
    pub limit_percent: u8,
    #[serde(default = "default_true")]
    pub sailing_enabled: bool,
    #[serde(default = "default_sailing_delta")]
    pub sailing_delta_percent: u8,
    #[serde(default = "default_true")]
    pub heat_protection_enabled: bool,
    #[serde(default = "default_heat_protection_c")]
    pub heat_protection_celsius: u8,
}

fn default_charge_limit_pct() -> u8 {
    80
}

fn default_sailing_delta() -> u8 {
    5
}

fn default_heat_protection_c() -> u8 {
    38
}

impl Default for ChargeLimitPreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            limit_percent: 80,
            sailing_enabled: true,
            sailing_delta_percent: 5,
            heat_protection_enabled: true,
            heat_protection_celsius: 38,
        }
    }
}

/// One change to the charge limit. It applies to what is stored when it is
/// saved, which can be newer than what the button that made it showed.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "field", rename_all = "snake_case")]
pub enum ChargeLimitChange {
    Enabled { value: bool },
    StepLimit { percent: i8, enable: bool },
    Sailing { value: bool },
    HeatProtection { value: bool },
    StepHeat { celsius: i8 },
}

impl ChargeLimitPreferences {
    pub const LIMIT_PERCENT: RangeInclusive<u8> = 50..=100;
    pub const HEAT_CELSIUS: RangeInclusive<u8> = 34..=45;

    pub fn apply(&mut self, change: ChargeLimitChange) {
        let step = |value: u8, by: i8, range: RangeInclusive<u8>| {
            value
                .saturating_add_signed(by)
                .clamp(*range.start(), *range.end())
        };
        match change {
            ChargeLimitChange::Enabled { value } => self.enabled = value,
            ChargeLimitChange::StepLimit { percent, enable } => {
                self.limit_percent = step(self.limit_percent, percent, Self::LIMIT_PERCENT);
                self.enabled |= enable;
            }
            ChargeLimitChange::Sailing { value } => self.sailing_enabled = value,
            ChargeLimitChange::HeatProtection { value } => self.heat_protection_enabled = value,
            ChargeLimitChange::StepHeat { celsius } => {
                self.heat_protection_celsius =
                    step(self.heat_protection_celsius, celsius, Self::HEAT_CELSIUS);
            }
        }
    }
}

fn default_prometheus_port() -> u16 {
    9108
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AutoThermalTriggers {
    pub performance_on_heavy_load: bool,
    pub quiet_on_battery: bool,
    #[serde(default)]
    pub performance_apps: Vec<String>,
}

pub fn default_workspace_roots() -> Vec<String> {
    vec!["Work".to_string()]
}

pub fn is_valid_workspace_root_name(root: &str) -> bool {
    !root.is_empty()
        && root.len() <= 64
        && root != "."
        && root != ".."
        && !root.contains('/')
        && !root.contains('\\')
        && !root.contains('\0')
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickSwitchId {
    ToggleDarkMode,
    ToggleHiddenFiles,
    ToggleDesktopIcons,
    ClearClipboard,
    EmptyTrash,
}

impl QuickSwitchId {
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw {
            "toggle_dark_mode" => Some(Self::ToggleDarkMode),
            "toggle_hidden_files" => Some(Self::ToggleHiddenFiles),
            "toggle_desktop_icons" => Some(Self::ToggleDesktopIcons),
            "clear_clipboard" => Some(Self::ClearClipboard),
            "empty_trash" => Some(Self::EmptyTrash),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleDarkMode => "Dark Mode",
            Self::ToggleHiddenFiles => "Hidden Files",
            Self::ToggleDesktopIcons => "Desktop Icons",
            Self::ClearClipboard => "Clipboard Cleared",
            Self::EmptyTrash => "Trash Emptied",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EnabledFeatures {
    #[serde(default = "default_true")]
    pub fans: bool,
    #[serde(default = "default_true")]
    pub system: bool,
    #[serde(default = "default_true")]
    pub apps: bool,
    #[serde(default = "default_true")]
    pub network: bool,
    #[serde(default = "default_true")]
    pub devices: bool,
    #[serde(default = "default_true")]
    pub volume: bool,
    #[serde(default = "default_true")]
    pub ports: bool,
    #[serde(default = "default_true")]
    pub agents: bool,
    #[serde(default = "default_true")]
    pub awake: bool,
    #[serde(default = "default_true")]
    pub design: bool,
}

impl Default for EnabledFeatures {
    fn default() -> Self {
        Self {
            fans: true,
            system: true,
            apps: true,
            network: true,
            devices: true,
            volume: true,
            ports: true,
            agents: true,
            awake: true,
            design: true,
        }
    }
}

impl EnabledFeatures {
    pub fn is_tab_enabled(&self, tab: &str) -> bool {
        match tab {
            "fans" => self.fans,
            "system" => self.system,
            "apps" => self.apps,
            "network" => self.network,
            "devices" => self.devices,
            "volume" => self.volume,
            "ports" => self.ports,
            "agents" => self.agents,
            "awake" => self.awake,
            "design" => self.design,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ApplicationPreferences {
    pub temperature_unit: TemperatureUnit,
    pub telemetry_interval_ms: u32,
    pub launch_at_login: bool,
    #[serde(default)]
    pub menu_bar_style: MenuBarStyle,
    #[serde(default)]
    pub traffic_light_menu_bar: bool,
    #[serde(default)]
    pub popover_look: PopoverLook,
    #[serde(default)]
    pub layout_density: LayoutDensity,
    #[serde(default)]
    pub dynamic_island_display: DynamicIslandDisplayMode,
    #[serde(default)]
    pub chart_palette: ChartPalette,
    #[serde(default)]
    pub keep_awake_rules: KeepAwakeRules,
    #[serde(default)]
    pub global_shortcut: GlobalShortcutPreset,
    #[serde(default)]
    pub global_shortcut_custom: Option<CustomShortcutBinding>,
    #[serde(default)]
    pub alerts: AlertPreferences,
    #[serde(default)]
    pub auto_thermal: AutoThermalTriggers,
    #[serde(default)]
    pub mic_mute_shortcut: bool,
    #[serde(default)]
    pub mic_mute_shortcut_custom: Option<CustomShortcutBinding>,
    #[serde(default = "default_workspace_roots")]
    pub workspace_roots: Vec<String>,
    #[serde(default)]
    pub charge_limit: ChargeLimitPreferences,
    #[serde(default)]
    pub auto_duck_media_on_call: bool,
    #[serde(default)]
    pub prometheus_exporter_enabled: bool,
    #[serde(default = "default_prometheus_port")]
    pub prometheus_exporter_port: u16,
    #[serde(default)]
    pub enabled_features: EnabledFeatures,
}

impl Default for ApplicationPreferences {
    fn default() -> Self {
        Self {
            temperature_unit: TemperatureUnit::Celsius,
            telemetry_interval_ms: 1_500,
            launch_at_login: false,
            menu_bar_style: MenuBarStyle::default(),
            traffic_light_menu_bar: false,
            popover_look: PopoverLook::default(),
            layout_density: LayoutDensity::default(),
            dynamic_island_display: DynamicIslandDisplayMode::default(),
            chart_palette: ChartPalette::default(),
            keep_awake_rules: KeepAwakeRules::default(),
            global_shortcut: GlobalShortcutPreset::default(),
            global_shortcut_custom: None,
            alerts: AlertPreferences::default(),
            auto_thermal: AutoThermalTriggers::default(),
            mic_mute_shortcut: false,
            mic_mute_shortcut_custom: None,
            workspace_roots: default_workspace_roots(),
            charge_limit: ChargeLimitPreferences::default(),
            auto_duck_media_on_call: false,
            prometheus_exporter_enabled: false,
            prometheus_exporter_port: 9108,
            enabled_features: EnabledFeatures::default(),
        }
    }
}

impl ApplicationPreferences {
    pub fn effective_global_binding(&self) -> Option<(u16, u8)> {
        match self.global_shortcut {
            GlobalShortcutPreset::Disabled => None,
            GlobalShortcutPreset::OptSpace => Some((0x31, 4)),
            GlobalShortcutPreset::CmdShiftS => Some((0x01, 1 | 2)),
            GlobalShortcutPreset::Custom => self
                .global_shortcut_custom
                .as_ref()
                .map(|b| (b.key_code, b.modifiers)),
        }
    }

    pub fn effective_mic_binding(&self) -> Option<(u16, u8)> {
        if !self.mic_mute_shortcut {
            return None;
        }
        Some(
            self.mic_mute_shortcut_custom
                .as_ref()
                .map(|b| (b.key_code, b.modifiers))
                .unwrap_or((0x2E, 1 | 2)),
        )
    }
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ApplicationPreferenceChange {
    SetTemperatureUnit {
        value: TemperatureUnit,
    },
    SetTelemetryIntervalMs {
        value: u32,
    },
    SetLaunchAtLogin {
        value: bool,
    },
    SetMenuBarStyle {
        value: MenuBarStyle,
    },
    SetTrafficLightMenuBar {
        value: bool,
    },
    SetPopoverLook {
        value: PopoverLook,
    },
    SetLayoutDensity {
        value: LayoutDensity,
    },
    SetDynamicIslandDisplay {
        value: DynamicIslandDisplayMode,
    },
    SetChartPalette {
        value: ChartPalette,
    },
    SetKeepAwakeRules {
        value: KeepAwakeRules,
    },
    SetGlobalShortcut {
        value: GlobalShortcutPreset,
    },
    SetGlobalShortcutCustom {
        value: Option<CustomShortcutBinding>,
    },
    SetAlerts {
        value: AlertPreferences,
    },
    SetAutoThermal {
        value: AutoThermalTriggers,
    },
    SetMicMuteShortcut {
        value: bool,
    },
    SetMicMuteShortcutCustom {
        value: Option<CustomShortcutBinding>,
    },
    SetWorkspaceRoots {
        value: Vec<String>,
    },
    SetChargeLimit {
        value: ChargeLimitChange,
    },
    SetAutoDuckMediaOnCall {
        value: bool,
    },
    SetPrometheusExporter {
        enabled: bool,
        port: u16,
    },
    SetEnabledFeatures {
        value: EnabledFeatures,
    },
}
