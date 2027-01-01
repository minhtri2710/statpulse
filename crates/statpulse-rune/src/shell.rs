use crate::icons;
use crate::island::{self, IslandAlert};
use crate::navigation::{AppTab, filter_enabled_tabs, get_tab_badge, resolve_active_tab};
use crate::runtime::{LiveData, StatPulseRuntime};
use crate::theme::{LookPalette, ThermalLoad, hex, palette_for, rgba};
use crate::views;
use crate::views::apps::AppsSort;
use crate::views::ports::PortsFilter;
use crate::views::{
    CONTROL_HEIGHT, CONTROL_LABEL_SIZE, CONTROL_RADIUS, DETAIL_SIZE, LABEL_SIZE, SPACE_MD,
    SPACE_SM, TITLE_SIZE, WORKSPACE_INSET,
};
use rune::{
    Color, Current, Cx, El, Family, HelpKey, Icon, Key, KeyEvent, OverlayHandle, ScrollSpec,
    Shadow, SystemMaterial, TextEdit, TextStyle, Transition, Tx, col, el, row, text,
};
use rune_kit::{Badge, BadgeVariant, Kit};
use rune_motion::motion;
use statpulse_core::application_preferences::contract::{
    ApplicationPreferenceChange, LayoutDensity, QuickSwitchId,
};
use statpulse_core::hardware_telemetry::contract::Availability;
use statpulse_core::system_extras::ProcessTarget;
use statpulse_core::thermal_policy::contract::{ThermalPolicyMode, ThermalRule, ThermalTarget};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct AppState {
    pending_action: Option<PendingAction>,
    pub runtime: Option<Arc<StatPulseRuntime>>,
    pub live: LiveData,
    pub active_tab: AppTab,
    pub cmd_palette_open: bool,
    pub window_visible: bool,
    pub headless: bool,
    pub chart_hover: Option<usize>,
    pub fan_targets: HashMap<usize, i32>,
    pub rule_editor_open: bool,
    pub rule_name_edit: TextEdit,
    pub rule_target: ThermalTarget,
    pub rule_low_c: f64,
    pub rule_high_c: f64,
    pub rule_min_pct: u8,
    pub rule_max_pct: u8,
    pub apps_search: TextEdit,
    pub apps_sort: AppsSort,
    pub ports_search: TextEdit,
    pub ports_filter: PortsFilter,
    pub hide_system_ports: bool,
    pub show_launch_agents: bool,
    pub show_health_report: bool,
    pub cmd_query: TextEdit,
    pub cmd_selected_idx: usize,
    pub rule_editing_id: Option<String>,
    pub workspace_root_input: TextEdit,
    pub update_modal_open: bool,
    pub island_preview: bool,
    pub island_expanded: bool,
    pub island_alert: Option<IslandAlert>,
    pub island_has_notch: bool,
    pub island_handle: Option<OverlayHandle<AppState>>,
    pub audio_out_vol: Option<u8>,
    pub audio_in_vol: Option<u8>,
}

enum PendingAction {
    StopProcess {
        pid: u32,
        name: String,
        target: Option<ProcessTarget>,
    },
    CleanOrphans,
    DustBlast,
    EmptyTrash,
    CleanStaleCaches,
    CleanCache {
        id: String,
        label: String,
    },
    StopContainer {
        id: String,
        name: String,
    },
}

impl AppState {
    pub fn new(runtime: Option<Arc<StatPulseRuntime>>, live: LiveData, headless: bool) -> Self {
        Self {
            pending_action: None,
            runtime,
            live,
            active_tab: AppTab::Home,
            cmd_palette_open: false,
            window_visible: headless,
            headless,
            chart_hover: None,
            fan_targets: HashMap::new(),
            rule_editor_open: false,
            rule_name_edit: TextEdit::default(),
            rule_target: ThermalTarget::Hottest,
            rule_low_c: 55.0,
            rule_high_c: 85.0,
            rule_min_pct: 25,
            rule_max_pct: 100,
            apps_search: TextEdit::default(),
            apps_sort: AppsSort::Cpu,
            ports_search: TextEdit::default(),
            ports_filter: PortsFilter::All,
            hide_system_ports: false,
            show_launch_agents: false,
            show_health_report: false,
            cmd_query: TextEdit::default(),
            cmd_selected_idx: 0,
            rule_editing_id: None,
            workspace_root_input: TextEdit::default(),
            update_modal_open: false,
            island_preview: false,
            island_expanded: false,
            island_alert: None,
            island_has_notch: true,
            island_handle: None,
            audio_out_vol: None,
            audio_in_vol: None,
        }
    }

    pub fn is_island_expanding(&self) -> bool {
        self.runtime
            .as_ref()
            .is_some_and(|rt| rt.is_island_expanding())
    }

    pub fn has_pending_action(&self) -> bool {
        self.pending_action.is_some()
    }

    pub fn expand_island(&mut self) {
        // The normal window may have left the runtime collecting for its own tab.
        self.set_tab(self.active_tab);
        let expand_now = self
            .runtime
            .as_ref()
            .is_none_or(|rt| rt.begin_island_expand());
        if expand_now {
            if let Some(rt) = &self.runtime {
                self.live = rt.snapshot_live();
            }
            self.island_expanded = true;
            if let Some(h) = &self.island_handle {
                h.request_keys();
            }
        }
    }

    pub fn collapse_island(&mut self) {
        self.island_expanded = false;
        views::command_palette::close(self);
        self.pending_action = None;
        if let Some(h) = &self.island_handle {
            h.release_keys();
        }
        if let Some(rt) = &self.runtime {
            rt.begin_island_collapse();
        }
    }

    pub fn toggle_command_palette(&mut self) {
        self.cmd_palette_open = !self.cmd_palette_open;
        self.cmd_selected_idx = 0;
        if self.cmd_palette_open
            && let Some(h) = &self.island_handle
        {
            h.request_keys();
        }
    }

    fn open_pending_action(&mut self, action: PendingAction) {
        self.pending_action = Some(action);
        if let Some(h) = &self.island_handle {
            h.request_keys();
        }
    }

    pub(crate) fn spawn_rt(&self, f: impl FnOnce(Arc<StatPulseRuntime>) + Send + 'static) {
        if let Some(rt) = &self.runtime {
            let rt = rt.clone();
            std::thread::spawn(move || f(rt));
        }
    }

    pub fn set_tab(&mut self, tab: AppTab) {
        self.active_tab = tab;
        if let Some(rt) = &self.runtime {
            rt.set_active_tab(tab);
        }
    }

    pub fn select_thermal_mode(&mut self, mode: ThermalPolicyMode) {
        self.live.policy_settings.mode = mode.clone();
        self.spawn_rt(move |rt| {
            let _ = rt.select_thermal_mode(mode);
        });
    }

    pub fn cycle_thermal_mode(&mut self) {
        let next = match self.live.policy_settings.mode {
            ThermalPolicyMode::SystemAuto => ThermalPolicyMode::Quiet,
            ThermalPolicyMode::Quiet => ThermalPolicyMode::Performance,
            ThermalPolicyMode::Performance => ThermalPolicyMode::Custom,
            ThermalPolicyMode::Custom => ThermalPolicyMode::SystemAuto,
        };
        self.select_thermal_mode(next);
    }

    pub fn trigger_refresh(&mut self) {
        if let Some(rt) = &self.runtime {
            rt.refresh_in_background();
        }
    }

    pub fn start_dust_blast(&mut self) {
        self.open_pending_action(PendingAction::DustBlast);
    }

    pub fn cancel_dust_blast(&mut self) {
        self.spawn_rt(|rt| rt.cancel_dust_blast());
    }

    pub fn set_history_window(&mut self, window: &'static str) {
        self.live.history_window = window.into();
        if let Some(rt) = &self.runtime {
            rt.select_history_window(window);
        }
        self.spawn_rt(|rt| rt.refresh_history());
    }

    pub fn toggle_recording(&mut self) {
        self.spawn_rt(|rt| rt.toggle_recording());
    }

    pub fn export_history_csv(&mut self) {
        self.spawn_rt(|rt| rt.export_history_csv());
    }

    pub fn start_focus_timer(&mut self, minutes: u32) {
        self.live.focus_remaining_secs = minutes.saturating_mul(60);
        self.spawn_rt(move |rt| rt.start_focus_timer(minutes));
    }

    pub fn stop_focus_timer(&mut self) {
        self.live.focus_remaining_secs = 0;
        self.spawn_rt(|rt| rt.stop_focus_timer());
    }

    pub fn fetch_container_logs(&mut self, id: impl Into<String>, name: impl Into<String>) {
        let id = id.into();
        let name = name.into();
        self.spawn_rt(move |rt| rt.fetch_container_logs(&id, &name));
    }

    pub fn clear_container_logs(&mut self) {
        self.live.container_logs_target = None;
        self.live.container_logs = None;
    }

    pub fn export_profile_json(&mut self) {
        self.spawn_rt(|rt| rt.export_profile_json());
    }

    pub fn import_profile_from_desktop(&mut self) {
        self.spawn_rt(|rt| rt.import_profile_from_desktop());
    }

    pub fn set_fan_speed(&mut self, fan_id: usize, rpm: i32) {
        self.spawn_rt(move |rt| rt.set_fan_speed(fan_id, rpm));
    }

    pub fn set_fan_mode(&mut self, fan_id: usize, manual: bool, rpm: Option<i32>) {
        self.spawn_rt(move |rt| rt.set_fan_mode(fan_id, manual, rpm));
    }

    pub fn upsert_thermal_rule(&mut self, rule: ThermalRule) {
        self.spawn_rt(move |rt| rt.upsert_thermal_rule(rule));
    }

    pub fn delete_thermal_rule(&mut self, rule_id: impl Into<String>) {
        let rule_id = rule_id.into();
        self.spawn_rt(move |rt| rt.delete_thermal_rule(rule_id));
    }

    pub fn install_fan_actuation_helper(&mut self) {
        self.spawn_rt(|rt| rt.install_fan_actuation_helper());
    }

    pub fn run_maintenance(&mut self, id: &'static str) {
        self.spawn_rt(move |rt| rt.run_maintenance(id));
    }

    pub fn execute_quick_switch(&mut self, id: QuickSwitchId) {
        if id == QuickSwitchId::EmptyTrash {
            self.open_pending_action(PendingAction::EmptyTrash);
            return;
        }
        self.spawn_rt(move |rt| rt.execute_quick_switch(id));
    }

    pub fn thin_apfs_snapshots(&mut self) {
        self.spawn_rt(|rt| rt.thin_apfs_snapshots());
    }

    pub fn run_nvme_benchmark(&mut self) {
        self.spawn_rt(|rt| rt.run_nvme_benchmark());
    }

    pub fn clean_stale_caches(&mut self) {
        self.open_pending_action(PendingAction::CleanStaleCaches);
    }

    pub fn clean_cache(&mut self, id: impl Into<String>, label: impl Into<String>) {
        self.open_pending_action(PendingAction::CleanCache {
            id: id.into(),
            label: label.into(),
        });
    }

    pub fn reveal_in_finder(&mut self, path: impl Into<String>) {
        let path = path.into();
        self.spawn_rt(move |rt| rt.reveal_in_finder(&path));
    }

    pub fn restart_container(&mut self, id: impl Into<String>) {
        let id = id.into();
        self.spawn_rt(move |rt| rt.control_container(&id, "restart"));
    }

    pub fn stop_container(&mut self, id: impl Into<String>, name: impl Into<String>) {
        self.open_pending_action(PendingAction::StopContainer {
            id: id.into(),
            name: name.into(),
        });
    }

    pub fn toggle_launch_agent(&mut self, plist_path: impl Into<String>, enable: bool) {
        let plist_path = plist_path.into();
        self.spawn_rt(move |rt| rt.toggle_launch_agent(&plist_path, enable));
    }

    pub fn cleanup_orphaned_dev_servers(&mut self) {
        self.open_pending_action(PendingAction::CleanOrphans);
    }

    pub fn terminate_process(&mut self, pid: u32, start_sec: u64, name: impl Into<String>) {
        let target = if self.runtime.is_some() {
            match ProcessTarget::listed(pid, start_sec) {
                Ok(target) => Some(target),
                Err(err) => {
                    self.live.status_message = Some(format!("{err} Refresh before trying again."));
                    return;
                }
            }
        } else {
            None
        };
        self.open_pending_action(PendingAction::StopProcess {
            pid,
            name: name.into(),
            target,
        });
    }

    fn confirm_pending_action(&mut self) {
        match self.pending_action.take() {
            Some(PendingAction::StopProcess {
                name,
                target: Some(target),
                ..
            }) => {
                self.spawn_rt(move |rt| rt.terminate_process(target, &name));
            }
            Some(PendingAction::CleanOrphans) => self.run_maintenance("maint_cleanup_orphans"),
            Some(PendingAction::DustBlast) => self.spawn_rt(|rt| rt.start_dust_blast()),
            Some(PendingAction::EmptyTrash) => {
                self.spawn_rt(|rt| rt.execute_quick_switch(QuickSwitchId::EmptyTrash));
            }
            Some(PendingAction::CleanStaleCaches) => self.spawn_rt(|rt| rt.clean_stale_caches()),
            Some(PendingAction::CleanCache { id, .. }) => {
                self.spawn_rt(move |rt| rt.clean_cache(&id));
            }
            Some(PendingAction::StopContainer { id, .. }) => {
                self.spawn_rt(move |rt| rt.control_container(&id, "stop"));
            }
            Some(PendingAction::StopProcess { target: None, .. }) | None => {}
        }
    }

    pub fn set_process_paused(&mut self, pid: u32, start_sec: u64, paused: bool) {
        match ProcessTarget::listed(pid, start_sec) {
            Ok(target) => self.spawn_rt(move |rt| rt.set_process_paused(target, paused)),
            Err(err) => {
                self.live.status_message = Some(format!("{err} Refresh before trying again."));
            }
        }
    }

    pub fn inspect_process(&mut self, pid: u32, start_sec: u64) {
        match ProcessTarget::listed(pid, start_sec) {
            Ok(target) => self.spawn_rt(move |rt| rt.inspect_process(target)),
            Err(err) => {
                self.live.status_message = Some(format!("{err} Refresh before trying again."));
            }
        }
    }

    pub fn clear_inspected_process(&mut self) {
        self.live.inspected_process = None;
    }

    pub fn run_network_quality(&mut self) {
        self.spawn_rt(|rt| rt.run_network_quality());
    }

    pub fn refresh_app_connections(&mut self, process_name: impl Into<String>) {
        let name = process_name.into();
        self.spawn_rt(move |rt| rt.refresh_app_connections(&name));
    }

    pub fn clear_app_connections(&mut self) {
        self.live.app_connections_target = None;
        self.live.app_connections.clear();
    }

    pub fn refresh_ports(&mut self) {
        self.spawn_rt(|rt| rt.refresh_ports());
    }

    pub fn probe_localhost_ports(&mut self) {
        self.spawn_rt(|rt| rt.probe_localhost_ports());
    }

    pub fn select_workspace_mode(&mut self, value: LayoutDensity) {
        if self.headless && value != LayoutDensity::DynamicIsland {
            self.collapse_island();
            self.window_visible = true;
        }
        self.apply_preference(ApplicationPreferenceChange::SetLayoutDensity { value });
    }

    pub fn apply_preference(&mut self, change: ApplicationPreferenceChange) {
        let p = &mut self.live.preferences;
        match &change {
            ApplicationPreferenceChange::SetTemperatureUnit { value } => {
                p.temperature_unit = *value
            }
            ApplicationPreferenceChange::SetTelemetryIntervalMs { value } => {
                p.telemetry_interval_ms = *value
            }
            ApplicationPreferenceChange::SetLaunchAtLogin { value } => p.launch_at_login = *value,
            ApplicationPreferenceChange::SetMenuBarStyle { value } => p.menu_bar_style = *value,
            ApplicationPreferenceChange::SetTrafficLightMenuBar { value } => {
                p.traffic_light_menu_bar = *value
            }
            ApplicationPreferenceChange::SetPopoverLook { value } => p.popover_look = *value,
            ApplicationPreferenceChange::SetLayoutDensity { value } => p.layout_density = *value,
            ApplicationPreferenceChange::SetDynamicIslandDisplay { value } => {
                p.dynamic_island_display = *value
            }
            ApplicationPreferenceChange::SetChartPalette { value } => p.chart_palette = *value,
            ApplicationPreferenceChange::SetKeepAwakeRules { value } => p.keep_awake_rules = *value,
            ApplicationPreferenceChange::SetGlobalShortcut { value } => p.global_shortcut = *value,
            ApplicationPreferenceChange::SetGlobalShortcutCustom { value } => {
                p.global_shortcut_custom = value.clone()
            }
            ApplicationPreferenceChange::SetAlerts { value } => p.alerts = *value,
            ApplicationPreferenceChange::SetAutoThermal { value } => p.auto_thermal = value.clone(),
            ApplicationPreferenceChange::SetMicMuteShortcut { value } => {
                p.mic_mute_shortcut = *value
            }
            ApplicationPreferenceChange::SetMicMuteShortcutCustom { value } => {
                p.mic_mute_shortcut_custom = value.clone()
            }
            ApplicationPreferenceChange::SetWorkspaceRoots { value } => {
                p.workspace_roots = value.clone()
            }
            ApplicationPreferenceChange::SetChargeLimit { value } => p.charge_limit.apply(*value),
            ApplicationPreferenceChange::SetAutoDuckMediaOnCall { value } => {
                p.auto_duck_media_on_call = *value
            }
            ApplicationPreferenceChange::SetPrometheusExporter { enabled, port } => {
                p.prometheus_exporter_enabled = *enabled;
                p.prometheus_exporter_port = *port;
            }
            ApplicationPreferenceChange::SetEnabledFeatures { value } => {
                p.enabled_features = *value
            }
        }
        self.spawn_rt(move |rt| {
            let _ = rt.apply_preference(change);
        });
    }

    pub fn refresh_devices(&mut self) {
        self.spawn_rt(|rt| rt.refresh_devices());
    }

    pub fn set_audio_volume(&mut self, out: Option<u8>, inp: Option<u8>, muted: Option<bool>) {
        if let Some(extras) = self.live.extras.as_mut() {
            if let Some(o) = out {
                extras.audio.output_volume = o;
            }
            if let Some(i) = inp {
                extras.audio.input_volume = i;
            }
            if let Some(m) = muted {
                extras.audio.output_muted = m;
            }
        }
        self.audio_out_vol = None;
        self.audio_in_vol = None;
        self.spawn_rt(move |rt| rt.set_audio_volume(out, inp, muted));
    }

    pub fn toggle_mic_mute(&mut self) {
        self.spawn_rt(|rt| rt.toggle_mic_mute());
    }

    pub fn set_audio_device(&mut self, device_id: u32, kind: &'static str) {
        self.spawn_rt(move |rt| rt.set_audio_device(device_id, kind));
    }

    pub fn set_app_audio_volume(&mut self, pid: u32, object_id: u32, volume: f32, muted: bool) {
        self.spawn_rt(move |rt| rt.set_app_audio_volume(pid, object_id, volume, muted));
    }

    pub fn control_media_playback(&mut self, action: &'static str) {
        self.spawn_rt(move |rt| rt.control_media_playback(action));
    }

    pub fn set_keep_awake(&mut self, enabled: bool, duration_secs: Option<u64>) {
        self.spawn_rt(move |rt| rt.set_keep_awake(enabled, duration_secs));
    }

    pub fn toggle_keep_awake_rule(&mut self, field: &'static str) {
        self.spawn_rt(move |rt| rt.toggle_keep_awake_rule(field));
    }

    pub fn resolve_agent_approval(&mut self, id: impl Into<String>, decision: &'static str) {
        let id = id.into();
        self.spawn_rt(move |rt| rt.resolve_agent_approval(&id, decision));
    }

    pub fn install_claude_hooks(&mut self, enable: bool) {
        self.spawn_rt(move |rt| rt.install_claude_hooks(enable));
    }

    pub fn unload_ollama_model(&mut self, name: impl Into<String>) {
        let name = name.into();
        self.spawn_rt(move |rt| rt.unload_ollama_model(&name));
    }

    pub fn stop_local_llm(
        &mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        runtime: impl Into<String>,
    ) {
        let id = id.into();
        let name = name.into();
        let runtime = runtime.into();
        self.spawn_rt(move |rt| rt.stop_local_llm(&id, &name, &runtime));
    }

    pub fn benchmark_local_llm(
        &mut self,
        id: impl Into<String>,
        model: impl Into<String>,
        runtime: impl Into<String>,
    ) {
        let id = id.into();
        let model = model.into();
        let runtime = runtime.into();
        self.spawn_rt(move |rt| rt.benchmark_local_llm(&id, &model, &runtime));
    }

    pub fn open_in_editor(&mut self, path: impl Into<String>) {
        let path = path.into();
        self.spawn_rt(move |rt| rt.open_in_editor(&path));
    }

    pub fn run_user_script(&mut self, script_id: impl Into<String>) {
        let script_id = script_id.into();
        self.spawn_rt(move |rt| rt.run_user_script(&script_id));
    }

    pub fn check_for_update(&mut self) {
        self.spawn_rt(|rt| rt.check_for_update());
    }

    pub fn prepare_update(&mut self, version: impl Into<String>) {
        let v = version.into();
        self.spawn_rt(move |rt| rt.prepare_update(&v));
    }

    pub fn install_update(&mut self, version: impl Into<String>) {
        if self.live.update_installing {
            return;
        }
        if let Some(runtime) = &self.runtime {
            self.live.update_installing = true;
            runtime.install_update(version.into());
        }
    }

    pub fn discard_update(&mut self, version: impl Into<String>) {
        if self.live.update_installing {
            return;
        }
        let v = version.into();
        self.update_modal_open = false;
        self.live.update_offer = None;
        self.live.update_ready_version = None;
        self.spawn_rt(move |rt| rt.discard_update(&v));
    }

    pub fn trim_ui_live_memory(&mut self) {
        crate::runtime::trim_live_data_to_pill(&mut self.live);
        statpulse_core::macos_bridge::release_heap_pressure();
    }

    pub fn hide_normal_window(&mut self) {
        self.window_visible = false;
        if let Some(rt) = &self.runtime {
            rt.window_visible.store(false, Ordering::SeqCst);
            rt.trim_collapsed_memory();
        }
        self.trim_ui_live_memory();
    }
}

fn text_style(size: f32, weight: f32, palette: &LookPalette) -> TextStyle {
    let base = TextStyle::new(size, weight);
    if palette.mono_font {
        base.family(Family::SystemMono)
    } else {
        base
    }
}

fn tab_icon(tab: AppTab) -> &'static Icon {
    match tab {
        AppTab::Home => &icons::HOME,
        AppTab::Fans => &icons::FAN,
        AppTab::System => &icons::CPU,
        AppTab::Apps => &icons::LIST,
        AppTab::Network => &icons::WIFI,
        AppTab::Devices => &icons::USB,
        AppTab::Volume => &icons::VOLUME,
        AppTab::Ports => &icons::PORTS,
        AppTab::Agents => &icons::SPARKLES,
        AppTab::Awake => &icons::COFFEE,
        AppTab::Design => &icons::PALETTE,
        AppTab::Settings => &icons::SETTINGS,
    }
}

const NAV_RAIL_WIDTH: f32 = 64.0;
const NAV_ROW_HEIGHT: f32 = 40.0;
const NAV_ICON_SIZE: f32 = 16.0;
const HEADER_HEIGHT: f32 = 40.0;
const HEADER_ICON_SIZE: f32 = 14.0;

fn header_icon_button(
    key: &'static str,
    icon_ref: &'static Icon,
    a11y_label: &'static str,
    help_keys: impl IntoIterator<Item = HelpKey>,
    palette: &LookPalette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let radius = if palette.pill_buttons {
        999.0
    } else {
        CONTROL_RADIUS
    };
    row()
        .key(key)
        .role("button")
        .label(a11y_label)
        .focusable(true)
        .focus_ring(2.0, 1.0, palette.text)
        .help(a11y_label)
        .help_keys(help_keys)
        .size(CONTROL_HEIGHT, CONTROL_HEIGHT)
        .center()
        .radius(radius)
        .fill(palette.surface)
        .border(1.0, palette.card_border)
        .hover(palette.accent.alpha(0.18))
        .motion(motion::SNAPPY)
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(on_press)
        .child(
            rune::icon(icon_ref, HEADER_ICON_SIZE)
                .key(format!("{key}-ico"))
                .color(palette.text_tertiary),
        )
}

pub fn render_workspace(s: &AppState, is_island_host: bool) -> El {
    let prefs = &s.live.preferences;
    let load = ThermalLoad::from_cpu_celsius(s.live.cpu_celsius());
    let palette = palette_for(prefs.popover_look, prefs.chart_palette, load);
    let kit = Kit::neutral(true);

    let tabs = filter_enabled_tabs(&prefs.enabled_features);
    let active_tab = resolve_active_tab(s.active_tab, &prefs.enabled_features);
    let counts = s.live.tab_counts();

    let severity_color = match load {
        ThermalLoad::Cool => palette.good,
        ThermalLoad::Warm => palette.warn,
        ThermalLoad::Hot => palette.bad,
    };

    // Left vertical navigation rail
    let brand_badge = row()
        .key("rail-brand")
        .label("StatPulse Home")
        .size(28.0, 28.0)
        .center()
        .radius(8.0)
        .gradient(hex(0x06B6D4), hex(0x6366F1))
        .border(1.0, Color::WHITE.alpha(0.22))
        .box_shadow(Shadow {
            x: 0.0,
            y: 2.0,
            blur: 8.0,
            spread: 0.0,
            color: hex(0x06B6D4).alpha(0.32),
            inset: false,
        })
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut AppState| s.set_tab(AppTab::Home))
        .child(
            rune::icon(&icons::ACTIVITY, 15.0)
                .key("rail-brand-ico")
                .color(Color::WHITE),
        );

    let mut rail_scroll = col()
        .key("rail-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(2.0)
        .items_center()
        .scroll(ScrollSpec::default());

    let mut settings_btn: Option<El> = None;

    for (idx, tab) in tabs.into_iter().enumerate() {
        let is_active = tab == active_tab;
        let badge_count = get_tab_badge(tab, counts);
        let radius = if palette.pill_buttons {
            999.0
        } else {
            CONTROL_RADIUS
        };

        let mut icon_wrap = row()
            .key(format!("rail-{}-ico-wrap", tab.id()))
            .gap(2.0)
            .center()
            .child(
                rune::icon(tab_icon(tab), NAV_ICON_SIZE)
                    .key(format!("rail-{}-ico", tab.id()))
                    .color(if is_active {
                        palette.accent
                    } else {
                        palette.text_secondary
                    }),
            );

        if let Some(n) = badge_count {
            icon_wrap = icon_wrap.child(
                text(n.to_string())
                    .key(format!("rail-{}-badge", tab.id()))
                    .font(text_style(LABEL_SIZE, 700.0, &palette).features("'tnum' 1"))
                    .color(if is_active {
                        palette.accent
                    } else {
                        palette.text_tertiary
                    }),
            );
        } else if tab == AppTab::Awake && s.live.awake.keep_awake_active {
            icon_wrap = icon_wrap.child(
                el().key("rail-awake-dot")
                    .size(5.0, 5.0)
                    .radius(2.5)
                    .fill(palette.warn)
                    .box_shadow(Shadow {
                        x: 0.0,
                        y: 0.0,
                        blur: 6.0,
                        spread: 0.0,
                        color: palette.warn.alpha(0.8),
                        inset: false,
                    }),
            );
        }

        let mut btn = col()
            .key(format!("tab-{}", tab.id()))
            .role("tab")
            .label(tab.title())
            .focusable(true)
            .focus_ring(2.0, 1.0, palette.text)
            .help(tab.title())
            .size(NAV_RAIL_WIDTH - 2.0 * SPACE_SM, NAV_ROW_HEIGHT)
            .gap(2.0)
            .center()
            .radius(radius)
            .fill(if is_active {
                palette.accent.alpha(0.14)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if is_active {
                    palette.accent.alpha(0.35)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover(palette.surface.brightness(1.25))
            .motion(motion::SNAPPY)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut AppState| {
                s.set_tab(tab);
            })
            .child(icon_wrap)
            .child(
                text(tab.label())
                    .key(format!("tab-{}-lbl", tab.id()))
                    .font(text_style(
                        LABEL_SIZE,
                        if is_active { 600.0 } else { 500.0 },
                        &palette,
                    ))
                    .color(if is_active {
                        palette.accent
                    } else {
                        palette.text_secondary
                    }),
            );
        if idx < 9 {
            btn = btn.help_keys([HelpKey::cmd(), HelpKey::text((idx + 1).to_string())]);
        }
        if is_active {
            btn = btn.current(Current::Page);
        }

        if tab == AppTab::Settings {
            settings_btn = Some(btn);
        } else {
            rail_scroll = rail_scroll.child(btn);
        }
    }

    let mut rail = col()
        .key("shell-rail")
        .w(NAV_RAIL_WIDTH)
        .h_full()
        .py(SPACE_MD)
        .px(SPACE_SM)
        .gap(SPACE_MD)
        .items_center()
        .fill(palette.rail)
        .border_sides([0.0, 1.0, 0.0, 0.0], palette.card_border)
        .child(brand_badge)
        .child(rail_scroll);

    if let Some(s_btn) = settings_btn {
        rail = rail.child(s_btn);
    }

    // Header bar
    let policy_short = match s.live.policy_settings.mode {
        ThermalPolicyMode::SystemAuto => "★ Auto",
        ThermalPolicyMode::Quiet => "★ Quiet",
        ThermalPolicyMode::Performance => "★ Perf",
        ThermalPolicyMode::Custom => "★ Custom",
    };
    let mut header_right = row().key("shell-header-actions").gap(SPACE_SM).center_y();
    if s.live.awake.keep_awake_active {
        header_right = header_right.child(
            row()
                .key("hdr-awake-chip")
                .label("Keep Awake active — open Awake tab")
                .gap(3.0)
                .px(6.0)
                .py(4.0)
                .radius(999.0)
                .fill(palette.warn.alpha(0.18))
                .border(1.0, palette.warn.alpha(0.45))
                .center_y()
                .help("Keep Awake active — open Awake tab")
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut AppState| s.set_tab(AppTab::Awake))
                .child(
                    rune::icon(&icons::COFFEE, 10.0)
                        .key("hdr-awake-ico")
                        .color(palette.warn),
                )
                .child(
                    text(
                        s.live
                            .awake
                            .remaining_seconds
                            .map(|r| format!("{}m", (r / 60).max(1)))
                            .unwrap_or_else(|| "Awake".into()),
                    )
                    .key("hdr-awake-txt")
                    .font(text_style(LABEL_SIZE, 600.0, &palette).features("'tnum' 1"))
                    .color(palette.warn),
                ),
        );
    }
    if s.live.focus_remaining_secs > 0 {
        header_right = header_right.child(
            el().key("focus-badge").child(
                Badge::new(format!(
                    "Focus {}:{:02}",
                    s.live.focus_remaining_secs / 60,
                    s.live.focus_remaining_secs % 60
                ))
                .variant(BadgeVariant::Accent)
                .build(&kit),
            ),
        );
    }
    if s.live.dust_blast_secs > 0 {
        header_right = header_right.child(
            el().key("blast-badge").child(
                Badge::new(format!("Blast {}s", s.live.dust_blast_secs))
                    .variant(BadgeVariant::Warning)
                    .build(&kit),
            ),
        );
    }
    header_right = header_right
        .child(
            row()
                .key("btn-cycle-policy")
                .label("Cycle thermal policy")
                .px(SPACE_MD)
                .min_h(CONTROL_HEIGHT)
                .center()
                .radius(if palette.pill_buttons {
                    999.0
                } else {
                    CONTROL_RADIUS
                })
                .fill(palette.surface)
                .hover(palette.surface.brightness(1.25))
                .border(1.0, palette.border)
                .help("Cycle thermal policy")
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut AppState| s.cycle_thermal_mode())
                .child(
                    text(policy_short)
                        .key("btn-cycle-policy-t")
                        .font(text_style(CONTROL_LABEL_SIZE, 600.0, &palette))
                        .color(palette.text_tertiary),
                ),
        )
        .child(header_icon_button(
            "btn-cmd",
            &icons::COMMAND,
            "Command Palette",
            [HelpKey::cmd(), HelpKey::text("K")],
            &palette,
            |s, _| s.toggle_command_palette(),
        ))
        .child(header_icon_button(
            "btn-refresh",
            &icons::REFRESH,
            "Refresh Telemetry",
            [HelpKey::cmd(), HelpKey::text("R")],
            &palette,
            |s, _| s.trigger_refresh(),
        ))
        .child(if is_island_host {
            header_icon_button(
                "btn-collapse-island",
                &icons::CHEVRON_UP,
                "Collapse Dynamic Island",
                [HelpKey::text("Esc")],
                &palette,
                |s, _| s.collapse_island(),
            )
        } else {
            header_icon_button(
                "btn-hide",
                &icons::CLOSE,
                "Hide Window",
                [HelpKey::text("Esc")],
                &palette,
                |s, tx| {
                    s.hide_normal_window();
                    tx.close_window();
                },
            )
        });

    let header = row()
        .key("shell-header")
        .w_full()
        .h(HEADER_HEIGHT)
        .justify_between()
        .center_y()
        .px(WORKSPACE_INSET)
        .gap(SPACE_MD)
        .fill(palette.rail)
        .border_sides([0.0, 0.0, 1.0, 0.0], palette.card_border)
        .window_drag()
        .child(
            row()
                .key("shell-brand")
                .gap(SPACE_SM)
                .min_w(0.0)
                .shrink()
                .center_y()
                .child(
                    el().key("shell-severity-dot")
                        .size(7.0, 7.0)
                        .radius(3.5)
                        .fill(severity_color)
                        .box_shadow(Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 7.0,
                            spread: 0.0,
                            color: severity_color.alpha(0.75),
                            inset: false,
                        }),
                )
                .child(
                    text(active_tab.label())
                        .key("shell-title")
                        .min_w(0.0)
                        .shrink()
                        .truncate()
                        .font(text_style(TITLE_SIZE, 700.0, &palette))
                        .color(palette.text),
                ),
        )
        .child(header_right);

    // Active tab body
    let body_content = if s.island_preview {
        island::render_preview(&s.live, &palette, &kit)
    } else {
        let inner = match active_tab {
            AppTab::Home => views::home::render(s, &s.live, &palette, &kit),
            AppTab::Fans => views::fans::render(s, &s.live, &palette, &kit),
            AppTab::System => views::system::render(s, &s.live, &palette, &kit),
            AppTab::Apps => views::apps::render(s, &s.live, &palette, &kit),
            AppTab::Network => views::network::render(s, &s.live, &palette, &kit),
            AppTab::Ports => views::ports::render(s, &s.live, &palette, &kit),
            AppTab::Devices => views::devices::render(s, &s.live, &palette, &kit),
            AppTab::Volume => views::volume::render(s, &s.live, &palette, &kit),
            AppTab::Agents => views::agents::render(s, &s.live, &palette, &kit),
            AppTab::Awake => views::awake::render(s, &s.live, &palette, &kit),
            AppTab::Design => views::design::render(s, &s.live, &palette, &kit),
            AppTab::Settings => views::settings::render(s, &s.live, &palette, &kit),
        };
        el().key(format!("tab-view-{}", active_tab.id()))
            .w_full()
            .motion(motion::SNAPPY)
            .child(inner)
    };

    let mut body = col()
        .key("shell-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(WORKSPACE_INSET)
        .gap(SPACE_MD)
        .scroll(ScrollSpec::default());

    if let Some(msg) = &s.live.status_message {
        body = body.child(
            row()
                .key("shell-status-banner")
                .w_full()
                .justify_between()
                .center_y()
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(palette.surface)
                .border(1.0, palette.border)
                .child(
                    text(msg.clone())
                        .key("shell-status-msg")
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .font(text_style(DETAIL_SIZE, 500.0, &palette))
                        .color(palette.text),
                ),
        );
    }

    body = body.child(body_content);

    // Footer bar (matching .pp-foot)
    let footer = render_footer(s, &palette, false);

    let main_col = col()
        .key("shell-main-col")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(header)
        .child(body)
        .child(footer);

    row()
        .key("statpulse-workspace")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(rail)
        .child(main_col)
}

fn render_footer(s: &AppState, palette: &LookPalette, oled: bool) -> El {
    let smc_ok =
        s.live.telemetry.as_ref().is_some_and(|snapshot| {
            matches!(snapshot.temperatures, Availability::Available { .. })
        });
    let self_cost_txt = s
        .live
        .extras
        .as_ref()
        .map(|e| {
            format!(
                "self {:.1}% · {:.0} MB",
                e.self_cost.cpu_percent, e.self_cost.memory_mb
            )
        })
        .unwrap_or_default();

    let right_el = if let Some(offer) = &s.live.update_offer {
        row()
            .key("shell-footer-upd")
            .gap(4.0)
            .center_y()
            .cursor(rune::Cursor::Pointer)
            .on_press(|s: &mut AppState| s.update_modal_open = true)
            .child(
                rune::icon(&icons::SPARKLES, 10.5)
                    .key("shell-footer-upd-ico")
                    .color(palette.warn),
            )
            .child(
                text(format!("v{}", offer.version))
                    .key("shell-footer-upd-txt")
                    .font(text_style(9.5, 700.0, palette).features("'tnum' 1"))
                    .color(palette.warn),
            )
    } else {
        text(format!("v{}", statpulse_core::APP_VERSION))
            .key("shell-footer-ver")
            .font(text_style(9.5, 500.0, palette).features("'tnum' 1"))
            .color(palette.text_secondary)
    };

    row()
        .key("shell-footer")
        .w_full()
        .justify_between()
        .center_y()
        .px(if oled { 18.0 } else { WORKSPACE_INSET })
        .py(if oled { 8.0 } else { 6.0 })
        .fill(if oled { hex(0x000000) } else { palette.rail })
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.card_border)
        .child(
            row()
                .key("shell-footer-smc")
                .gap(5.0)
                .center_y()
                .child(
                    el().key("shell-footer-smc-dot")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(if smc_ok { palette.good } else { palette.bad }),
                )
                .child(
                    text(if smc_ok { "SMC: OK" } else { "SMC: Limited" })
                        .key("shell-footer-smc-lbl")
                        .font(text_style(9.5, 500.0, palette))
                        .color(palette.text_secondary),
                ),
        )
        .child(
            text(self_cost_txt)
                .key("shell-footer-self")
                .font(text_style(9.0, 500.0, palette).features("'tnum' 1"))
                .color(palette.text_secondary),
        )
        .child(right_el)
}

pub fn render_island_workspace(s: &AppState) -> El {
    const ISLAND_NAV_PILL_MIN_WIDTH: f32 = 80.0;

    let prefs = &s.live.preferences;
    let load = ThermalLoad::from_cpu_celsius(s.live.cpu_celsius());
    let palette = palette_for(prefs.popover_look, prefs.chart_palette, load).island_oled();
    let kit = Kit::neutral(true);
    let tabs = filter_enabled_tabs(&prefs.enabled_features);
    let active_tab = resolve_active_tab(s.active_tab, &prefs.enabled_features);
    let counts = s.live.tab_counts();

    let extras = s.live.extras.as_ref();
    let cam_busy = extras.is_some_and(|e| e.audio.camera_in_use);
    let mic_busy = extras
        .and_then(|e| e.audio.mic_in_use_by.as_ref())
        .is_some();
    let mic_muted = extras.is_some_and(|e| e.audio.input_muted);
    let now_playing = extras.and_then(|e| e.audio.now_playing.as_ref());
    let agents_cnt = s.live.agent_hooks.sessions.len();
    let fan_rpm = s.live.fans().first().map(|f| f.speed_rpm).unwrap_or(0);
    let watts = extras
        .map(|e| e.silicon_power.package_watts)
        .filter(|w| *w > 0.0)
        .or_else(|| s.live.battery().and_then(|b| b.power_watts))
        .unwrap_or(0.0);

    let (activity_target, activity_icon, activity_col, activity_label) =
        if s.live.dust_blast_secs > 0 {
            (
                AppTab::Fans,
                &icons::WIND,
                palette.accent,
                format!("Blast {}s", s.live.dust_blast_secs),
            )
        } else if cam_busy || mic_busy {
            (
                AppTab::Volume,
                &icons::MIC,
                palette.bad,
                if cam_busy { "Cam Active" } else { "Mic Active" }.into(),
            )
        } else if agents_cnt > 0 {
            (
                AppTab::Agents,
                &icons::SPARKLES,
                palette.accent,
                format!(
                    "{agents_cnt} AI Agent{}",
                    if agents_cnt > 1 { "s" } else { "" }
                ),
            )
        } else if s.live.focus_remaining_secs > 0 {
            (
                AppTab::Awake,
                &icons::TIMER,
                palette.accent,
                format!(
                    "Focus · {}:{:02}",
                    s.live.focus_remaining_secs / 60,
                    s.live.focus_remaining_secs % 60
                ),
            )
        } else if let Some(np) = now_playing.filter(|n| n.playing) {
            (
                AppTab::Volume,
                &icons::VOLUME,
                palette.accent,
                np.title.clone(),
            )
        } else if s.live.awake.keep_awake_active {
            (
                AppTab::Awake,
                &icons::COFFEE,
                palette.warn,
                "Awake Active".into(),
            )
        } else {
            (
                AppTab::System,
                &icons::ACTIVITY,
                palette.text_secondary,
                format!("{fan_rpm} RPM · {watts:.1}W"),
            )
        };

    let live_activity_pill = row()
        .key("di-live-activity")
        .label("Live Activity — jump to view")
        .gap(5.0)
        .px(8.0)
        .py(4.5)
        .radius(999.0)
        .fill(rgba(255, 255, 255, 0.08))
        .hover(rgba(255, 255, 255, 0.14))
        .border(1.0, rgba(255, 255, 255, 0.12))
        .center_y()
        .help("Live Activity — jump to view")
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState| s.set_tab(activity_target))
        .child(
            rune::icon(activity_icon, 11.0)
                .key("di-live-ico")
                .color(activity_col),
        )
        .child(
            text(activity_label)
                .key("di-live-lbl")
                .font(text_style(9.5, 600.0, &palette))
                .color(palette.text),
        );

    let policy_short = match s.live.policy_settings.mode {
        ThermalPolicyMode::SystemAuto => "Auto",
        ThermalPolicyMode::Quiet => "Quiet",
        ThermalPolicyMode::Performance => "Perf",
        ThermalPolicyMode::Custom => "Custom",
    };

    let mut quick_controls = row().key("di-quick-ctrls").gap(4.0).center_y();
    if let Some(np) = now_playing {
        quick_controls = quick_controls.child(
            row()
                .key("di-media-pp")
                .role("button")
                .label(if np.playing {
                    "Pause media"
                } else {
                    "Play media"
                })
                .focusable(true)
                .focus_ring(2.0, 1.0, palette.text)
                .size(22.0, 22.0)
                .center()
                .radius(6.0)
                .fill(palette.surface)
                .hover(palette.surface.brightness(1.25))
                .border(1.0, palette.border)
                .help(if np.playing {
                    "Pause media"
                } else {
                    "Play media"
                })
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut AppState| s.control_media_playback("play_pause"))
                .child(
                    rune::icon(
                        if np.playing {
                            &icons::PAUSE
                        } else {
                            &icons::PLAY
                        },
                        10.5,
                    )
                    .key("di-media-pp-ico")
                    .color(palette.text_tertiary),
                ),
        );
    }
    quick_controls = quick_controls
        .child(
            row()
                .key("di-mic-toggle")
                .role("button")
                .label(if mic_muted {
                    "Unmute microphone"
                } else {
                    "Mute microphone"
                })
                .focusable(true)
                .focus_ring(2.0, 1.0, palette.text)
                .size(22.0, 22.0)
                .center()
                .radius(6.0)
                .fill(if mic_muted {
                    palette.bad.alpha(0.18)
                } else {
                    palette.surface
                })
                .hover(palette.surface.brightness(1.25))
                .border(
                    1.0,
                    if mic_muted {
                        palette.bad.alpha(0.45)
                    } else {
                        palette.border
                    },
                )
                .help(if mic_muted { "Unmute Mic" } else { "Mute Mic" })
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut AppState| s.toggle_mic_mute())
                .child(
                    rune::icon(
                        if mic_muted {
                            &icons::MIC_OFF
                        } else {
                            &icons::MIC
                        },
                        10.5,
                    )
                    .key("di-mic-ico")
                    .color(if mic_muted {
                        palette.bad
                    } else {
                        palette.text_tertiary
                    }),
                ),
        )
        .child(views::action_chip(
            "di-policy-cycle",
            policy_short,
            false,
            None,
            &palette,
            |s| s.cycle_thermal_mode(),
        ))
        .child(
            views::action_chip(
                "di-blast-btn",
                if s.live.dust_blast_secs > 0 {
                    format!("{}s", s.live.dust_blast_secs)
                } else {
                    "Blast".into()
                },
                s.live.dust_blast_secs > 0,
                Some(if s.live.dust_blast_secs > 0 {
                    palette.bad
                } else {
                    palette.accent
                }),
                &palette,
                |s| {
                    if s.live.dust_blast_secs > 0 {
                        s.cancel_dust_blast();
                    } else {
                        s.start_dust_blast();
                    }
                },
            )
            .help("Run fans at maximum speed for 15 seconds, or stop an active blast"),
        )
        .child(header_icon_button(
            "di-btn-cmd",
            &icons::COMMAND,
            "Command Palette",
            [HelpKey::cmd(), HelpKey::text("K")],
            &palette,
            |s, _| s.toggle_command_palette(),
        ))
        .child(header_icon_button(
            "di-btn-collapse",
            &icons::CHEVRON_UP,
            "Collapse Dynamic Island",
            [HelpKey::text("Esc")],
            &palette,
            |s, _| s.collapse_island(),
        ));

    let activity_bar = row()
        .key("di-activity-bar")
        .w_full()
        .px(12.0)
        .py(5.0)
        .justify_between()
        .center_y()
        .fill(hex(0x000000))
        .border_sides([0.0, 0.0, 1.0, 0.0], rgba(255, 255, 255, 0.06))
        .child(live_activity_pill)
        .child(quick_controls);

    let mut nav_box = el()
        .key("di-nav")
        .w_full()
        .auto_fit_columns(ISLAND_NAV_PILL_MIN_WIDTH)
        .px(10.0)
        .py(5.0)
        .gap(4.0)
        .fill(hex(0x000000))
        .border_sides([0.0, 0.0, 1.0, 0.0], rgba(255, 255, 255, 0.06));
    for &tab in &tabs {
        let is_active = tab == active_tab;
        let badge = get_tab_badge(tab, counts);
        let mut pill = row()
            .key(format!("di-tab-{}", tab.id()))
            .role("tab")
            .label(tab.title())
            .focusable(true)
            .focus_ring(2.0, 1.0, palette.text)
            .gap(4.0)
            .px(7.0)
            .py(3.5)
            .center()
            .radius(999.0)
            .fill(if is_active {
                palette.accent.alpha(0.16)
            } else {
                rgba(255, 255, 255, 0.04)
            })
            .hover(rgba(255, 255, 255, 0.10))
            .border(
                1.0,
                if is_active {
                    palette.accent.alpha(0.42)
                } else {
                    Color::TRANSPARENT
                },
            )
            .motion(motion::SNAPPY)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut AppState| s.set_tab(tab))
            .child(
                text(tab.label())
                    .key(format!("di-tab-{}-lbl", tab.id()))
                    .font(text_style(9.5, 600.0, &palette))
                    .color(if is_active {
                        palette.accent
                    } else {
                        palette.text_secondary
                    }),
            );
        if tab == AppTab::Awake && s.live.awake.keep_awake_active {
            pill = pill.child(
                el().key("di-tab-awake-dot")
                    .size(5.0, 5.0)
                    .radius(2.5)
                    .fill(palette.warn),
            );
        }
        if let Some(n) = badge {
            pill = pill.child(
                text(n.to_string())
                    .key(format!("di-tab-{}-cnt", tab.id()))
                    .font(text_style(8.5, 700.0, &palette).features("'tnum' 1"))
                    .color(if is_active {
                        palette.accent
                    } else {
                        palette.text_tertiary
                    }),
            );
        }
        nav_box = nav_box.child(pill);
    }

    let inner = match active_tab {
        AppTab::Home => views::home::render(s, &s.live, &palette, &kit),
        AppTab::Fans => views::fans::render(s, &s.live, &palette, &kit),
        AppTab::System => views::system::render(s, &s.live, &palette, &kit),
        AppTab::Apps => views::apps::render(s, &s.live, &palette, &kit),
        AppTab::Network => views::network::render(s, &s.live, &palette, &kit),
        AppTab::Ports => views::ports::render(s, &s.live, &palette, &kit),
        AppTab::Devices => views::devices::render(s, &s.live, &palette, &kit),
        AppTab::Volume => views::volume::render(s, &s.live, &palette, &kit),
        AppTab::Agents => views::agents::render(s, &s.live, &palette, &kit),
        AppTab::Awake => views::awake::render(s, &s.live, &palette, &kit),
        AppTab::Design => views::design::render(s, &s.live, &palette, &kit),
        AppTab::Settings => views::settings::render(s, &s.live, &palette, &kit),
    };

    let mut body = col()
        .key("di-scroll-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .fill(hex(0x000000))
        .scroll(ScrollSpec::default());

    if let Some(msg) = &s.live.status_message {
        body = body.child(
            row()
                .key("di-status-banner")
                .w_full()
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(palette.surface)
                .border(1.0, palette.border)
                .child(
                    text(msg.clone())
                        .key("di-status-msg")
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .font(text_style(10.0, 500.0, &palette))
                        .color(palette.text),
                ),
        );
    }
    body = body.child(
        el().key(format!("di-tab-view-{}", active_tab.id()))
            .w_full()
            .motion(motion::SNAPPY)
            .child(inner),
    );

    col()
        .key("island-workspace")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(hex(0x000000))
        .child(activity_bar)
        .child(nav_box)
        .child(body)
        .child(render_footer(s, &palette, true))
}

pub fn render_island_workspace_host(s: &AppState) -> El {
    let prefs = &s.live.preferences;
    let load = ThermalLoad::from_cpu_celsius(s.live.cpu_celsius());
    let palette = palette_for(prefs.popover_look, prefs.chart_palette, load).island_oled();
    let kit = Kit::neutral(true);

    let mut host = el()
        .key("island-workspace-host")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(render_island_workspace(s));

    let modal_card = if let Some(action) = &s.pending_action {
        Some(render_action_confirmation(action, &palette))
    } else if s.cmd_palette_open {
        Some(views::command_palette::render(s, &s.live, &palette, &kit))
    } else if s.update_modal_open {
        render_update_modal(s, &palette)
    } else {
        None
    };

    if let Some(card_el) = modal_card {
        // Scope modals to `"island-workspace-host"` so `island-morph-shell` stays allowed
        // and `OverlayInput::Regions` keeps full hit-test coverage for clicks & backdrop dismissal.
        let card_el = card_el.modal_scope("island-workspace-host").hit();
        let backdrop = el()
            .key("di-modal-backdrop")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.65))
            .center()
            .px(20.0)
            .transition(Transition::opacity())
            .on_press(|s: &mut AppState| {
                s.cmd_palette_open = false;
                s.cmd_selected_idx = 0;
                if !s.live.update_installing {
                    s.update_modal_open = false;
                }
            })
            .child(
                el().key("di-modal-frame")
                    .w(390.0)
                    .max_w(440.0)
                    .transition(Transition::scale(0.95).combined(Transition::opacity()))
                    .enter_in_instant()
                    .child(card_el),
            );
        host = host.child(backdrop);
    }

    host
}

fn render_action_confirmation(action: &PendingAction, palette: &LookPalette) -> El {
    let (title, message, confirm) = match action {
        PendingAction::StopProcess { pid, name, .. } => (
            format!("Stop {name}?"),
            format!("This sends a termination signal to PID {pid}. Unsaved work may be lost."),
            "Stop Process",
        ),
        PendingAction::CleanOrphans => (
            "Stop orphaned dev servers?".into(),
            "Running dev servers detected as orphaned will be stopped. This cannot be undone."
                .into(),
            "Stop Servers",
        ),
        PendingAction::DustBlast => (
            "Run Dust Blast?".into(),
            "Fans will run at maximum speed for 15 seconds. You can stop the blast early.".into(),
            "Start Dust Blast",
        ),
        PendingAction::EmptyTrash => (
            "Empty Trash?".into(),
            "Everything in the Trash will be permanently deleted. This cannot be undone.".into(),
            "Empty Trash",
        ),
        PendingAction::CleanStaleCaches => (
            "Clean stale caches?".into(),
            "Developer caches older than 14 days will be deleted. Your tools rebuild them when needed."
                .into(),
            "Clean Caches",
        ),
        PendingAction::CleanCache { label, .. } => (
            format!("Clean {label}?"),
            "This cache will be deleted. Your tools rebuild it when needed.".into(),
            "Clean Cache",
        ),
        PendingAction::StopContainer { name, .. } => (
            format!("Stop {name}?"),
            "Apps that use this container will lose their connection.".into(),
            "Stop Container",
        ),
    };
    views::card("action-confirmation", palette)
        .role("alertdialog")
        .label(title.clone())
        .modal(false, |s: &mut AppState| s.pending_action = None)
        .child(views::section_head(
            "action-confirmation-title",
            title,
            None,
            palette,
        ))
        .child(
            text(message)
                .key("action-confirmation-message")
                .wrap()
                .font(text_style(DETAIL_SIZE, 400.0, palette))
                .color(palette.text),
        )
        .child(
            row()
                .justify_end()
                .gap(SPACE_MD)
                .child(
                    views::action_chip("action-cancel", "Cancel", false, None, palette, |s| {
                        s.pending_action = None;
                    })
                    .tab_always(true)
                    .autofocus(),
                )
                .child(
                    views::action_chip(
                        "action-confirm",
                        confirm,
                        true,
                        Some(palette.bad),
                        palette,
                        AppState::confirm_pending_action,
                    )
                    .tab_always(true)
                    .press_on_return(),
                ),
        )
}

fn render_update_modal(s: &AppState, palette: &LookPalette) -> Option<El> {
    let offer = s.live.update_offer.as_ref()?;
    let ver_dl = offer.version.clone();
    let ver_inst = offer.version.clone();
    let ver_disc = offer.version.clone();
    let is_installing = s.live.update_installing;
    let is_ready = s.live.update_ready_version.as_deref() == Some(offer.version.as_str());
    let action_btn = if is_installing {
        views::action_chip(
            "upd-installing",
            "Installing...",
            true,
            Some(palette.warn),
            palette,
            |_| {},
        )
    } else if is_ready {
        views::action_chip(
            "upd-install",
            "Install & Relaunch",
            true,
            Some(palette.good),
            palette,
            move |s| s.install_update(&ver_inst),
        )
    } else if s.live.update_preparing {
        views::action_chip(
            "upd-preparing",
            "Downloading...",
            true,
            Some(palette.warn),
            palette,
            |_| {},
        )
    } else {
        views::action_chip(
            "upd-download",
            "Download Update",
            true,
            Some(palette.accent),
            palette,
            move |s| s.prepare_update(&ver_dl),
        )
    };

    let mut actions_row = row().key("upd-modal-acts").gap(4.0).child(action_btn);
    if !is_installing {
        actions_row = actions_row.child(views::action_chip(
            "upd-later",
            "Later",
            false,
            None,
            palette,
            move |s| s.discard_update(&ver_disc),
        ));
    }

    let mut modal = views::card("shell-update-modal", palette)
        .border(1.5, palette.accent)
        .box_shadow(Shadow {
            x: 0.0,
            y: 14.0,
            blur: 32.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.60),
            inset: false,
        })
        .on_press(|_: &mut AppState| {})
        .child(views::section_head(
            "upd-modal-head",
            format!("Update Available · v{}", offer.version),
            Some(actions_row),
            palette,
        ))
        .child(
            text(&offer.name)
                .key("upd-modal-name")
                .font(text_style(10.5, 600.0, palette))
                .color(palette.text),
        );
    if !offer.body.trim().is_empty() {
        modal = modal.child(
            text(&offer.body)
                .key("upd-modal-body")
                .wrap()
                .font(text_style(9.5, 400.0, palette))
                .color(palette.text_secondary),
        );
    }
    Some(modal)
}

pub fn render_workspace_host(s: &AppState, is_island_host: bool) -> El {
    let prefs = &s.live.preferences;
    let load = ThermalLoad::from_cpu_celsius(s.live.cpu_celsius());
    let palette = palette_for(prefs.popover_look, prefs.chart_palette, load);
    let kit = Kit::neutral(true);

    let mut host = el()
        .key("statpulse-workspace-host")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(render_workspace(s, is_island_host));

    let modal_card = if let Some(action) = &s.pending_action {
        Some(render_action_confirmation(action, &palette))
    } else if s.cmd_palette_open {
        Some(views::command_palette::render(s, &s.live, &palette, &kit))
    } else if s.update_modal_open {
        render_update_modal(s, &palette)
    } else {
        None
    };

    if let Some(card_el) = modal_card {
        // Scope modals to `"island-workspace-host"` so `island-morph-shell` stays allowed
        // and `OverlayInput::Regions` keeps full hit-test coverage for clicks & backdrop dismissal.
        let card_el = card_el.modal_scope("island-workspace-host").hit();
        let backdrop = el()
            .key("modal-backdrop")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.55))
            .center()
            .px(20.0)
            .transition(Transition::opacity())
            .on_press(|s: &mut AppState| {
                s.cmd_palette_open = false;
                s.cmd_selected_idx = 0;
                if !s.live.update_installing {
                    s.update_modal_open = false;
                }
            })
            .child(
                el().key("modal-frame")
                    .w(380.0)
                    .max_w(420.0)
                    .transition(Transition::scale(0.95).combined(Transition::opacity()))
                    .enter_in_instant()
                    .child(card_el),
            );
        host = host.child(backdrop);
    }

    host
}

pub fn view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let prefs = &s.live.preferences;
    let load = ThermalLoad::from_cpu_celsius(s.live.cpu_celsius());
    let palette = palette_for(prefs.popover_look, prefs.chart_palette, load);

    if s.island_expanded && s.headless {
        return island::render_expanded_frame(s, &palette);
    }

    let mut root = col()
        .key("statpulse-shell")
        .w_full()
        .h_full()
        .min_h(0.0)
        .radius(14.0)
        .continuous_corners()
        .clip_rounded(14.0)
        .fill(palette.bg)
        .border(1.0, palette.border)
        .child(render_workspace_host(s, false));

    if palette.uses_glass_material {
        root = root.system_material(SystemMaterial::Popover);
    }

    root
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.pending_action.is_some() && matches!(ev.key, Key::Escape | Key::Command('.')) {
        s.pending_action = None;
        return true;
    }
    match ev.key {
        Key::Command('q') => {
            tx.quit();
            true
        }
        Key::Command('w') => {
            if s.island_expanded {
                s.collapse_island();
            } else {
                s.hide_normal_window();
                tx.close_window();
            }
            true
        }
        Key::Command('k') | Key::Command('p') => {
            s.toggle_command_palette();
            true
        }
        Key::Command(',') => {
            views::command_palette::close(s);
            s.set_tab(AppTab::Settings);
            true
        }
        Key::Command('r') => {
            s.trigger_refresh();
            true
        }
        Key::Command(ch @ '1'..='9') => {
            let idx = (ch as usize) - ('1' as usize);
            let tabs = filter_enabled_tabs(&s.live.preferences.enabled_features);
            if let Some(&tab) = tabs.get(idx) {
                s.set_tab(tab);
                return true;
            }
            false
        }
        Key::Escape => {
            if s.cmd_palette_open {
                views::command_palette::close(s);
            } else if s.update_modal_open {
                if !s.live.update_installing {
                    s.update_modal_open = false;
                }
            } else if s.island_expanded {
                s.collapse_island();
            } else {
                s.hide_normal_window();
                tx.close_window();
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod ux_tests {
    use super::*;
    use crate::runtime::headless_fixture;
    use rune::{App, AppSpec, Env, Mods};

    #[test]
    fn risky_actions_require_confirmation_in_both_workspaces() {
        for island_expanded in [false, true] {
            let size = if island_expanded {
                (560.0, 680.0)
            } else {
                (460.0, 720.0)
            };
            let app = App::new(AppSpec {
                on_key: Some(on_key),
                ..AppSpec::new(
                    "StatPulse",
                    size,
                    || AppState::new(None, headless_fixture(), true),
                    view,
                )
            })
            .init(move || {
                let mut s = AppState::new(None, headless_fixture(), true);
                s.island_expanded = island_expanded;
                s
            });
            let mut rt = app.headless_runtime(size, Env::default());
            rt.set_full_keyboard_access(false);
            rt.frame(0.0);
            rt.click("attn-orp-clean");
            rt.frame(0.1);
            assert!(matches!(
                rt.state.pending_action,
                Some(PendingAction::CleanOrphans)
            ));
            assert_eq!(rt.presented_focus_key(), Some("action-cancel"));
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            rt.frame(0.2);
            assert!(rt.state.pending_action.is_none());
            assert!(rt.state.window_visible);
            assert_eq!(rt.state.island_expanded, island_expanded);

            rt.click("attn-orp-clean");
            rt.frame(0.3);
            rt.key(KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            });
            assert!(rt.state.pending_action.is_some());
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            });
            rt.frame(0.4);
            assert_eq!(rt.presented_focus_key(), Some("action-confirm"));
            rt.key(KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            });
            rt.frame(0.5);
            assert!(rt.state.pending_action.is_none());

            rt.click("attn-exp-open");
            rt.frame(0.6);
            assert_eq!(rt.state.active_tab, AppTab::Ports);
            assert_eq!(rt.state.ports_filter, PortsFilter::Exposed);
        }
    }

    #[test]
    fn destructive_system_actions_wait_for_confirmation() {
        let size = (460.0, 2400.0);
        type Expected = fn(&PendingAction) -> bool;
        let cases: [(&str, Expected); 4] = [
            ("sw-trash", |a| matches!(a, PendingAction::EmptyTrash)),
            ("sys-clean-stale", |a| {
                matches!(a, PendingAction::CleanStaleCaches)
            }),
            ("sys-cache-1-clean", |a| {
                matches!(a, PendingAction::CleanCache { id, label }
                    if id == "derived" && label == "Xcode DerivedData")
            }),
            ("sys-cont-0-stop", |a| {
                matches!(a, PendingAction::StopContainer { id, name }
                    if id == "c1a2b3" && name == "postgres-dev")
            }),
        ];
        for (button, expected) in cases {
            let app = App::new(AppSpec {
                on_key: Some(on_key),
                ..AppSpec::new(
                    "StatPulse",
                    size,
                    || AppState::new(None, headless_fixture(), true),
                    view,
                )
            })
            .init(|| {
                let mut s = AppState::new(None, headless_fixture(), true);
                s.active_tab = AppTab::System;
                s
            });
            let mut rt = app.headless_runtime(size, Env::default());
            rt.frame(0.0);
            rt.click(button);
            rt.frame(0.1);
            assert!(
                rt.state.pending_action.as_ref().is_some_and(expected),
                "{button}"
            );
            assert_eq!(rt.presented_focus_key(), Some("action-cancel"), "{button}");
            rt.click("action-cancel");
            rt.frame(0.2);
            assert!(rt.state.pending_action.is_none(), "{button}");
        }
    }

    #[test]
    fn a_link_cannot_empty_the_trash_without_confirmation() {
        let mut state = AppState::new(None, headless_fixture(), true);
        let mut tx = Tx::default();
        crate::deep_link::open(&mut state, "statpulse://quick-switch/empty_trash", &mut tx);
        assert_eq!(state.active_tab, AppTab::System);
        assert!(matches!(
            state.pending_action,
            Some(PendingAction::EmptyTrash)
        ));
    }

    #[test]
    fn command_comma_opens_settings() {
        let mut state = AppState::new(None, headless_fixture(), true);
        let mut tx = Tx::default();
        let event = KeyEvent {
            key: Key::Command(','),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        };
        assert!(on_key(&mut state, &event, &mut tx));
        assert_eq!(state.active_tab, AppTab::Settings);
    }

    #[test]
    fn update_modal_shows_installing_and_blocks_discard() {
        let size = (640.0, 650.0);
        let app = App::new(AppSpec {
            on_key: Some(on_key),
            ..AppSpec::new(
                "StatPulse",
                size,
                || AppState::new(None, headless_fixture(), true),
                view,
            )
        })
        .init(|| {
            let mut s = AppState::new(None, headless_fixture(), true);
            s.live.update_offer = Some(statpulse_core::app_update::UpdateOffer {
                version: "2.0.1".into(),
                name: "StatPulse v2.0.1".into(),
                body: "Bug fixes".into(),
                published_at: None,
                release_url: "https://github.com/minhtri2710/statpulse/releases/tag/v2.0.1".into(),
            });
            s.live.update_ready_version = Some("2.0.1".into());
            s.update_modal_open = true;
            s
        });
        let mut rt = app.headless_runtime(size, Env::default());
        rt.frame(0.0);
        assert!(rt.presented_pose("upd-install").is_some());
        assert!(rt.presented_pose("upd-later").is_some());
        assert!(rt.presented_pose("upd-installing").is_none());

        rt.update(|s, _| s.live.update_installing = true);
        rt.frame(0.1);
        assert!(rt.presented_pose("upd-installing").is_some());
        assert!(rt.presented_pose("upd-install").is_none());
        assert!(rt.presented_pose("upd-later").is_none());

        rt.state.discard_update("2.0.1");
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.2);
        assert!(rt.state.update_modal_open);
        assert!(rt.state.live.update_offer.is_some());
    }
}
