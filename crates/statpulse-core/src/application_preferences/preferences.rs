use super::contract::{
    ApplicationPreferenceChange, ApplicationPreferences, ChargeLimitPreferences,
    CustomShortcutBinding, GlobalShortcutPreset, SUPPORTED_TELEMETRY_INTERVALS_MS,
};

pub trait PreferencesStore {
    fn load(&self) -> Result<Option<ApplicationPreferences>, String>;
    // Run `operation` while the store is known writable; file-backed stores
    // hold the profile lock and refuse while an import is unrecovered.
    fn with_writable<T>(&self, operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        operation()
    }
    fn save(&mut self, preferences: &ApplicationPreferences) -> Result<(), String>;
    // Save what `change` makes of the stored preferences and return it;
    // file-backed stores let no other process save in between.
    fn modify(
        &mut self,
        change: impl FnOnce(Option<ApplicationPreferences>) -> Result<ApplicationPreferences, String>,
    ) -> Result<ApplicationPreferences, String> {
        let next = change(self.load()?)?;
        self.save(&next)?;
        Ok(next)
    }
}

pub trait AutostartAdapter {
    fn is_enabled(&self) -> Result<bool, String>;
    fn set_enabled(&mut self, enabled: bool) -> Result<(), String>;
}

pub struct ApplicationPreferencesModule<S, A> {
    store: S,
    autostart: A,
    current: ApplicationPreferences,
}

impl<S: PreferencesStore, A: AutostartAdapter> ApplicationPreferencesModule<S, A> {
    pub fn load(store: S, autostart: A) -> Result<Self, String> {
        let current = store.load()?.unwrap_or_default();
        validate(&current)?;
        Ok(Self {
            store,
            autostart,
            current,
        })
    }

    pub fn current(&self) -> ApplicationPreferences {
        self.current.clone()
    }

    // Re-read the OS login-item state and publish it; a denied or malformed
    // query fails rather than pretending the stored value is confirmed.
    pub fn confirmed_current(&mut self) -> Result<ApplicationPreferences, String> {
        self.current.launch_at_login = self.autostart.is_enabled()?;
        Ok(self.current.clone())
    }

    pub fn update(
        &mut self,
        change: ApplicationPreferenceChange,
    ) -> Result<ApplicationPreferences, String> {
        if let ApplicationPreferenceChange::SetLaunchAtLogin { value } = change {
            let outcome = self
                .store
                .with_writable(|| match self.autostart.set_enabled(value) {
                    Ok(()) => self.autostart.is_enabled().map(|actual| (actual, None)),
                    Err(error) => {
                        let actual = self.autostart.is_enabled().map_err(|read| {
                            format!("{error}; actual launch-at-login state is unknown: {read}")
                        })?;
                        Ok((
                            actual,
                            Some(format!("{error}; launch at login remains {actual}")),
                        ))
                    }
                });
            let (actual, error) = outcome?;
            self.current.launch_at_login = actual;
            // Another process may have saved while macOS answered. After an
            // error its change stays out of `current`: the app then adopts
            // it from the store like any change made elsewhere.
            let saved = self.store.modify(|stored| {
                let mut next = stored.unwrap_or_else(|| self.current.clone());
                next.launch_at_login = actual;
                validate(&next)?;
                Ok(next)
            });
            if let Some(error) = error {
                return Err(error);
            }
            self.current = saved?;
            return Ok(self.current.clone());
        }
        // The CLI and MCP server save to the same file, so change what is
        // stored, under one lock. An unreadable store is an error, not replaced.
        self.current = self.store.modify(|stored| {
            let mut updated = match stored {
                Some(stored) => ApplicationPreferences {
                    // Confirmed against the OS by this process, maybe not saved yet.
                    launch_at_login: self.current.launch_at_login,
                    ..stored
                },
                None => self.current.clone(),
            };
            match change {
                ApplicationPreferenceChange::SetLaunchAtLogin { .. } => unreachable!(),
                ApplicationPreferenceChange::SetTemperatureUnit { value } => {
                    updated.temperature_unit = value;
                }
                ApplicationPreferenceChange::SetTelemetryIntervalMs { value } => {
                    updated.telemetry_interval_ms = value;
                }
                ApplicationPreferenceChange::SetMenuBarStyle { value } => {
                    updated.menu_bar_style = value;
                }
                ApplicationPreferenceChange::SetTrafficLightMenuBar { value } => {
                    updated.traffic_light_menu_bar = value;
                }
                ApplicationPreferenceChange::SetPopoverLook { value } => {
                    updated.popover_look = value;
                }
                ApplicationPreferenceChange::SetLayoutDensity { value } => {
                    updated.layout_density = value;
                }
                ApplicationPreferenceChange::SetDynamicIslandDisplay { value } => {
                    updated.dynamic_island_display = value;
                }
                ApplicationPreferenceChange::SetChartPalette { value } => {
                    updated.chart_palette = value;
                }
                ApplicationPreferenceChange::SetKeepAwakeRules { value } => {
                    updated.keep_awake_rules = value;
                }
                ApplicationPreferenceChange::SetGlobalShortcut { value } => {
                    updated.global_shortcut = value;
                }
                ApplicationPreferenceChange::SetGlobalShortcutCustom { value } => {
                    if value.is_some() {
                        updated.global_shortcut = GlobalShortcutPreset::Custom;
                    } else if updated.global_shortcut == GlobalShortcutPreset::Custom {
                        updated.global_shortcut = GlobalShortcutPreset::CmdShiftS;
                    }
                    updated.global_shortcut_custom = value;
                }
                ApplicationPreferenceChange::SetAlerts { value } => {
                    updated.alerts = value;
                }
                ApplicationPreferenceChange::SetAutoThermal { value } => {
                    updated.auto_thermal = value;
                }
                ApplicationPreferenceChange::SetMicMuteShortcut { value } => {
                    updated.mic_mute_shortcut = value;
                }
                ApplicationPreferenceChange::SetMicMuteShortcutCustom { value } => {
                    if value.is_some() {
                        updated.mic_mute_shortcut = true;
                    }
                    updated.mic_mute_shortcut_custom = value;
                }
                ApplicationPreferenceChange::SetWorkspaceRoots { value } => {
                    updated.workspace_roots = value;
                }
                ApplicationPreferenceChange::SetChargeLimit { value } => {
                    updated.charge_limit.apply(value);
                }
                ApplicationPreferenceChange::SetAutoDuckMediaOnCall { value } => {
                    updated.auto_duck_media_on_call = value;
                }
                ApplicationPreferenceChange::SetPrometheusExporter { enabled, port } => {
                    updated.prometheus_exporter_enabled = enabled;
                    updated.prometheus_exporter_port = port;
                }
                ApplicationPreferenceChange::SetEnabledFeatures { value } => {
                    updated.enabled_features = value;
                }
            }
            validate(&updated)?;
            Ok(updated)
        })?;
        Ok(self.current.clone())
    }

    pub fn accept_import(&mut self, next: ApplicationPreferences) {
        self.current = next;
    }
}

fn is_function_key_code(key_code: u16) -> bool {
    matches!(
        key_code,
        0x7A | 0x78
            | 0x63
            | 0x76
            | 0x60
            | 0x61
            | 0x62
            | 0x64
            | 0x65
            | 0x6D
            | 0x67
            | 0x6F
            | 0x69
            | 0x6B
            | 0x71
            | 0x6A
            | 0x40
            | 0x4F
            | 0x50
            | 0x5A
    )
}

fn validate_shortcut(binding: &CustomShortcutBinding, field: &str) -> Result<(), String> {
    if binding.key_code > 0x7F {
        return Err(format!("{field} key code is out of range"));
    }
    if binding.modifiers == 0 || (binding.modifiers & !0x0F) != 0 {
        return Err(format!("{field} must include a modifier key"));
    }
    if !is_function_key_code(binding.key_code) && (binding.modifiers & (1 | 4 | 8)) == 0 {
        return Err(format!(
            "{field} must include ⌘, ⌥, or ⌃ for non-function keys"
        ));
    }
    let trimmed = binding.label.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 24 {
        return Err(format!("{field} label must be 1..=24 characters"));
    }
    Ok(())
}

pub fn validate(preferences: &ApplicationPreferences) -> Result<(), String> {
    if !SUPPORTED_TELEMETRY_INTERVALS_MS.contains(&preferences.telemetry_interval_ms) {
        return Err("telemetry interval must be 1000, 1500, or 2500 milliseconds".into());
    }
    if let Some(binding) = &preferences.global_shortcut_custom {
        validate_shortcut(binding, "global shortcut")?;
    }
    if preferences.global_shortcut == GlobalShortcutPreset::Custom
        && preferences.global_shortcut_custom.is_none()
    {
        return Err("custom global shortcut requires a key binding".into());
    }
    if let Some(binding) = &preferences.mic_mute_shortcut_custom {
        validate_shortcut(binding, "mic mute shortcut")?;
    }
    if let (Some(global), Some(mic)) = (
        preferences.effective_global_binding(),
        preferences.effective_mic_binding(),
    ) {
        if global == mic {
            return Err(
                "global hotkey and mic mute hotkey cannot use the same key combination".into(),
            );
        }
    }
    if !(60..=105).contains(&preferences.alerts.high_cpu_celsius) {
        return Err("high CPU alert threshold must be between 60°C and 105°C".into());
    }
    if !(50..=100).contains(&preferences.alerts.charge_limit_percent) {
        return Err("battery charge alert target must be between 50% and 100%".into());
    }
    if !(32..=50).contains(&preferences.alerts.battery_heat_celsius) {
        return Err("battery heat alert threshold must be between 32°C and 50°C".into());
    }
    if !(2..=500).contains(&preferences.alerts.low_disk_gb) {
        return Err("low disk alert threshold must be between 2 GB and 500 GB".into());
    }
    if preferences.alerts.ai_burn_rate_usd_per_hour > 500 {
        return Err("AI burn rate alert must be 500 USD/hr or less".into());
    }
    if preferences.workspace_roots.len() > 8 {
        return Err("at most 8 workspace scan folders are supported".into());
    }
    for root in &preferences.workspace_roots {
        if !crate::application_preferences::contract::is_valid_workspace_root_name(root) {
            return Err(format!(
                "workspace root '{root}' must be a single home-relative folder name"
            ));
        }
    }
    if !ChargeLimitPreferences::LIMIT_PERCENT.contains(&preferences.charge_limit.limit_percent) {
        return Err("charge limit must be between 50% and 100%".into());
    }
    if !(3..=15).contains(&preferences.charge_limit.sailing_delta_percent) {
        return Err("sailing mode band must be between 3% and 15%".into());
    }
    if !ChargeLimitPreferences::HEAT_CELSIUS
        .contains(&preferences.charge_limit.heat_protection_celsius)
    {
        return Err("battery heat protection threshold must be between 34°C and 45°C".into());
    }
    if preferences.prometheus_exporter_port < 1024 {
        return Err("Prometheus exporter port must be between 1024 and 65535".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application_preferences::contract::ChargeLimitChange;
    use crate::application_preferences::contract::TemperatureUnit;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct MemoryStore {
        value: Rc<RefCell<Option<ApplicationPreferences>>>,
        fail_save: bool,
    }

    impl PreferencesStore for MemoryStore {
        fn load(&self) -> Result<Option<ApplicationPreferences>, String> {
            Ok(self.value.borrow().clone())
        }

        fn save(&mut self, preferences: &ApplicationPreferences) -> Result<(), String> {
            if self.fail_save {
                return Err("save failed".into());
            }
            *self.value.borrow_mut() = Some(preferences.clone());
            Ok(())
        }
    }

    struct MemoryAutostart {
        enabled: bool,
        fail_set: bool,
    }

    impl AutostartAdapter for MemoryAutostart {
        fn is_enabled(&self) -> Result<bool, String> {
            Ok(self.enabled)
        }

        fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
            if self.fail_set {
                return Err("autostart failed".into());
            }
            self.enabled = enabled;
            Ok(())
        }
    }

    fn module(store: MemoryStore) -> ApplicationPreferencesModule<MemoryStore, MemoryAutostart> {
        ApplicationPreferencesModule::load(
            store,
            MemoryAutostart {
                enabled: false,
                fail_set: false,
            },
        )
        .unwrap()
    }

    #[test]
    fn update_keeps_a_change_saved_by_another_process() {
        let store = MemoryStore::default();
        let mut app = module(store.clone());
        let mut cli = module(store.clone());
        cli.update(ApplicationPreferenceChange::SetChargeLimit {
            value: ChargeLimitChange::Enabled { value: true },
        })
        .unwrap();

        let updated = app
            .update(ApplicationPreferenceChange::SetTemperatureUnit {
                value: TemperatureUnit::Fahrenheit,
            })
            .unwrap();

        assert!(updated.charge_limit.enabled);
        assert!(store.value.borrow().as_ref().unwrap().charge_limit.enabled);
    }

    #[test]
    fn first_launch_uses_defaults_until_autostart_is_confirmed() {
        let mut loaded = ApplicationPreferencesModule::load(
            MemoryStore::default(),
            MemoryAutostart {
                enabled: true,
                fail_set: false,
            },
        )
        .unwrap();
        assert_eq!(loaded.current().telemetry_interval_ms, 1_500);
        // The stored snapshot is not a confirmed OS state; confirming re-reads
        // the adapter and publishes the actual value.
        assert!(!loaded.current().launch_at_login);
        assert!(loaded.confirmed_current().unwrap().launch_at_login);
        assert!(loaded.current().launch_at_login);
    }

    #[test]
    fn persisted_preferences_survive_reload() {
        let store = MemoryStore::default();
        let shared = store.clone();
        let mut preferences = module(store);
        preferences
            .update(ApplicationPreferenceChange::SetTemperatureUnit {
                value: TemperatureUnit::Fahrenheit,
            })
            .unwrap();
        assert_eq!(
            module(shared).current().temperature_unit,
            TemperatureUnit::Fahrenheit
        );
    }

    #[test]
    fn launch_at_login_survives_reload() {
        let store = MemoryStore::default();
        module(store.clone())
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: true })
            .unwrap();
        assert!(module(store).current().launch_at_login);
    }

    /// Another process saves this interval while the slow login item call runs.
    struct SlowAutostart {
        store: MemoryStore,
        interval_ms: u32,
        fail_set: bool,
    }

    impl AutostartAdapter for SlowAutostart {
        fn is_enabled(&self) -> Result<bool, String> {
            Ok(true)
        }

        fn set_enabled(&mut self, _: bool) -> Result<(), String> {
            self.store.save(&ApplicationPreferences {
                telemetry_interval_ms: self.interval_ms,
                ..Default::default()
            })?;
            if self.fail_set {
                return Err("autostart failed".into());
            }
            Ok(())
        }
    }

    fn slow_module(
        store: &MemoryStore,
        interval_ms: u32,
        fail_set: bool,
    ) -> ApplicationPreferencesModule<MemoryStore, SlowAutostart> {
        let autostart = SlowAutostart {
            store: store.clone(),
            interval_ms,
            fail_set,
        };
        ApplicationPreferencesModule::load(store.clone(), autostart).unwrap()
    }

    #[test]
    fn launch_at_login_keeps_a_change_saved_while_macos_answers() {
        let store = MemoryStore::default();
        slow_module(&store, 2_500, false)
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: true })
            .unwrap();
        let saved = module(store).current();
        assert!(saved.launch_at_login);
        assert_eq!(saved.telemetry_interval_ms, 2_500);
    }

    #[test]
    fn launch_at_login_that_fails_leaves_a_change_saved_meanwhile_to_be_adopted() {
        let store = MemoryStore::default();
        let mut preferences = slow_module(&store, 2_500, true);
        assert!(preferences
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: false })
            .is_err());
        // The app applies a stored change only while it differs from this.
        assert_eq!(preferences.current().telemetry_interval_ms, 1_500);
        assert!(preferences.current().launch_at_login);
        let saved = module(store).current();
        assert_eq!(saved.telemetry_interval_ms, 2_500);
        assert!(saved.launch_at_login);
    }

    #[test]
    fn launch_at_login_that_fails_leaves_an_earlier_change_to_be_adopted() {
        let store = MemoryStore::default();
        let mut preferences = slow_module(&store, 2_500, true);
        // Saved by another process before the switch starts.
        *store.value.borrow_mut() = Some(ApplicationPreferences {
            telemetry_interval_ms: 2_500,
            ..Default::default()
        });
        assert!(preferences
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: false })
            .is_err());
        assert_eq!(preferences.current().telemetry_interval_ms, 1_500);
    }

    #[test]
    fn launch_at_login_does_not_take_over_invalid_stored_preferences() {
        let mut preferences = slow_module(&MemoryStore::default(), 9_999, false);
        assert!(preferences
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: true })
            .is_err());
        assert_eq!(preferences.current().telemetry_interval_ms, 1_500);
        assert!(preferences.current().launch_at_login);
    }

    #[test]
    fn launch_at_login_that_cannot_be_saved_still_shows_the_actual_state() {
        let mut preferences = module(MemoryStore {
            fail_save: true,
            ..Default::default()
        });
        assert!(preferences
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: true })
            .is_err());
        assert!(preferences.current().launch_at_login);
    }

    #[test]
    fn a_change_keeps_a_charge_limit_saved_at_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        let files = crate::profile_files::ProfileFiles::new(dir.path().to_path_buf());
        let mut mcp = files.clone();
        let mcp = std::thread::spawn(move || {
            let mut saved = ApplicationPreferences::default().charge_limit.limit_percent;
            for limit in (60..=90).cycle().take(100) {
                PreferencesStore::modify(&mut mcp, |stored| {
                    let mut next = stored.unwrap_or_default();
                    assert_eq!(
                        next.charge_limit.limit_percent, saved,
                        "an older limit was saved"
                    );
                    next.charge_limit.limit_percent = limit;
                    saved = limit;
                    Ok(next)
                })
                .unwrap();
            }
        });
        let autostart = MemoryAutostart {
            enabled: false,
            fail_set: false,
        };
        let mut app = ApplicationPreferencesModule::load(files, autostart).unwrap();
        for value in [true, false].into_iter().cycle() {
            app.update(ApplicationPreferenceChange::SetTrafficLightMenuBar { value })
                .unwrap();
            if mcp.is_finished() {
                break;
            }
        }
        mcp.join().unwrap();
    }

    #[test]
    fn other_changes_keep_a_charge_limit_another_process_stored() {
        use crate::application_preferences::contract::*;
        use ApplicationPreferenceChange as Change;

        type Expect = fn(&mut ApplicationPreferences);
        let defaults = ApplicationPreferences::default();
        let shortcut = |key_code| CustomShortcutBinding {
            key_code,
            modifiers: 1 | 4,
            label: "test".into(),
        };
        let changes: Vec<(Change, Expect)> = vec![
            (
                Change::SetTemperatureUnit {
                    value: TemperatureUnit::Fahrenheit,
                },
                |p| p.temperature_unit = TemperatureUnit::Fahrenheit,
            ),
            (Change::SetTelemetryIntervalMs { value: 2_500 }, |p| {
                p.telemetry_interval_ms = 2_500
            }),
            (
                Change::SetMenuBarStyle {
                    value: MenuBarStyle::Ring,
                },
                |p| p.menu_bar_style = MenuBarStyle::Ring,
            ),
            (
                Change::SetTrafficLightMenuBar {
                    value: !defaults.traffic_light_menu_bar,
                },
                |p| p.traffic_light_menu_bar = !p.traffic_light_menu_bar,
            ),
            (
                Change::SetPopoverLook {
                    value: PopoverLook::Nord,
                },
                |p| p.popover_look = PopoverLook::Nord,
            ),
            (
                Change::SetLayoutDensity {
                    value: LayoutDensity::Compact,
                },
                |p| p.layout_density = LayoutDensity::Compact,
            ),
            (
                Change::SetDynamicIslandDisplay {
                    value: DynamicIslandDisplayMode::AllDisplays,
                },
                |p| p.dynamic_island_display = DynamicIslandDisplayMode::AllDisplays,
            ),
            (
                Change::SetChartPalette {
                    value: ChartPalette::Monochrome,
                },
                |p| p.chart_palette = ChartPalette::Monochrome,
            ),
            (
                Change::SetKeepAwakeRules {
                    value: KeepAwakeRules {
                        while_on_ac: true,
                        ..Default::default()
                    },
                },
                |p| p.keep_awake_rules.while_on_ac = true,
            ),
            (
                Change::SetGlobalShortcut {
                    value: GlobalShortcutPreset::OptSpace,
                },
                |p| p.global_shortcut = GlobalShortcutPreset::OptSpace,
            ),
            (
                Change::SetGlobalShortcutCustom {
                    value: Some(shortcut(0x11)),
                },
                |p| {
                    p.global_shortcut = GlobalShortcutPreset::Custom;
                    p.global_shortcut_custom = Some(CustomShortcutBinding {
                        key_code: 0x11,
                        modifiers: 1 | 4,
                        label: "test".into(),
                    });
                },
            ),
            (
                Change::SetAlerts {
                    value: AlertPreferences {
                        high_cpu_celsius: 77,
                        ..defaults.alerts
                    },
                },
                |p| p.alerts.high_cpu_celsius = 77,
            ),
            (
                Change::SetAutoThermal {
                    value: AutoThermalTriggers {
                        quiet_on_battery: true,
                        ..Default::default()
                    },
                },
                |p| p.auto_thermal.quiet_on_battery = true,
            ),
            (
                Change::SetMicMuteShortcut {
                    value: !defaults.mic_mute_shortcut,
                },
                |p| p.mic_mute_shortcut = !p.mic_mute_shortcut,
            ),
            (
                Change::SetMicMuteShortcutCustom {
                    value: Some(shortcut(0x10)),
                },
                |p| {
                    p.mic_mute_shortcut = true;
                    p.mic_mute_shortcut_custom = Some(CustomShortcutBinding {
                        key_code: 0x10,
                        modifiers: 1 | 4,
                        label: "test".into(),
                    });
                },
            ),
            (
                Change::SetWorkspaceRoots {
                    value: vec!["Elsewhere".into()],
                },
                |p| p.workspace_roots = vec!["Elsewhere".into()],
            ),
            (
                Change::SetAutoDuckMediaOnCall {
                    value: !defaults.auto_duck_media_on_call,
                },
                |p| p.auto_duck_media_on_call = !p.auto_duck_media_on_call,
            ),
            (
                Change::SetPrometheusExporter {
                    enabled: true,
                    port: 9_999,
                },
                |p| {
                    p.prometheus_exporter_enabled = true;
                    p.prometheus_exporter_port = 9_999;
                },
            ),
            (
                Change::SetEnabledFeatures {
                    value: EnabledFeatures {
                        design: !defaults.enabled_features.design,
                        ..defaults.enabled_features
                    },
                },
                |p| p.enabled_features.design = !p.enabled_features.design,
            ),
        ];
        for (change, expect) in changes {
            let store = MemoryStore::default();
            let mut app = module(store.clone());
            // Saved by the MCP server after the app started.
            let mut expected = defaults.clone();
            expected.charge_limit.enabled = true;
            expected.charge_limit.limit_percent = 65;
            *store.value.borrow_mut() = Some(expected.clone());
            expect(&mut expected);
            assert_ne!(expected, *store.value.borrow().as_ref().unwrap());

            let label = format!("{change:?}");
            assert_eq!(app.update(change), Ok(expected.clone()), "{label}");
            assert_eq!(app.current(), expected, "{label}");
            assert_eq!(*store.value.borrow(), Some(expected), "{label}");
        }
    }

    #[test]
    fn unreadable_preferences_are_neither_replaced_nor_shown_as_changed() {
        let dir = tempfile::tempdir().unwrap();
        let files = crate::profile_files::ProfileFiles::new(dir.path().to_path_buf());
        let autostart = MemoryAutostart {
            enabled: false,
            fail_set: false,
        };
        let mut app = ApplicationPreferencesModule::load(files, autostart).unwrap();
        let change = |value| ApplicationPreferenceChange::SetTrafficLightMenuBar { value };
        app.update(change(true)).unwrap();
        let before = app.current();
        let path = dir.path().join(crate::profile_files::PREFERENCES_FILE);
        // The second one is a JSON object whose preferences cannot be read.
        for broken in [
            "not json",
            r#"{"preferences": {"telemetry_interval_ms": "fast"}}"#,
        ] {
            std::fs::write(&path, broken).unwrap();
            assert!(app.update(change(false)).is_err(), "{broken}");
            assert_eq!(app.current(), before);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        }
    }

    #[test]
    fn invalid_cadence_is_rejected_without_mutation() {
        let mut preferences = module(MemoryStore::default());
        assert!(preferences
            .update(ApplicationPreferenceChange::SetTelemetryIntervalMs { value: 999 })
            .is_err());
        assert_eq!(preferences.current().telemetry_interval_ms, 1_500);
    }

    #[test]
    fn persistence_failure_leaves_current_state_unchanged() {
        let mut preferences = module(MemoryStore {
            fail_save: true,
            ..Default::default()
        });
        assert!(preferences
            .update(ApplicationPreferenceChange::SetTemperatureUnit {
                value: TemperatureUnit::Fahrenheit,
            })
            .is_err());
        assert_eq!(
            preferences.current().temperature_unit,
            TemperatureUnit::Celsius
        );
    }

    #[test]
    fn autostart_failure_reports_actual_state() {
        let mut preferences = ApplicationPreferencesModule::load(
            MemoryStore::default(),
            MemoryAutostart {
                enabled: false,
                fail_set: true,
            },
        )
        .unwrap();
        let error = preferences
            .update(ApplicationPreferenceChange::SetLaunchAtLogin { value: true })
            .unwrap_err();
        assert!(error.contains("remains false"));
        assert!(!preferences.current().launch_at_login);
    }

    #[test]
    fn design_and_menu_bar_preferences_persist_and_reload() {
        use crate::application_preferences::contract::{
            ChartPalette, DynamicIslandDisplayMode, LayoutDensity, MenuBarStyle, PopoverLook,
        };

        let store = MemoryStore::default();
        let shared = store.clone();
        let mut preferences = module(store);

        preferences
            .update(ApplicationPreferenceChange::SetMenuBarStyle {
                value: MenuBarStyle::StackedReadout,
            })
            .unwrap();
        preferences
            .update(ApplicationPreferenceChange::SetTrafficLightMenuBar { value: true })
            .unwrap();
        preferences
            .update(ApplicationPreferenceChange::SetPopoverLook {
                value: PopoverLook::Terminal,
            })
            .unwrap();
        preferences
            .update(ApplicationPreferenceChange::SetLayoutDensity {
                value: LayoutDensity::Compact,
            })
            .unwrap();
        preferences
            .update(ApplicationPreferenceChange::SetDynamicIslandDisplay {
                value: DynamicIslandDisplayMode::AllDisplays,
            })
            .unwrap();
        preferences
            .update(ApplicationPreferenceChange::SetChartPalette {
                value: ChartPalette::OkabeIto,
            })
            .unwrap();

        let reloaded = module(shared).current();
        assert_eq!(reloaded.menu_bar_style, MenuBarStyle::StackedReadout);
        assert!(reloaded.traffic_light_menu_bar);
        assert_eq!(reloaded.popover_look, PopoverLook::Terminal);
        assert_eq!(reloaded.layout_density, LayoutDensity::Compact);
        assert_eq!(
            reloaded.dynamic_island_display,
            DynamicIslandDisplayMode::AllDisplays
        );
        assert_eq!(reloaded.chart_palette, ChartPalette::OkabeIto);
    }

    #[test]
    fn legacy_preferences_json_without_design_fields_deserializes_with_defaults() {
        use crate::application_preferences::contract::{
            ChartPalette, DynamicIslandDisplayMode, LayoutDensity, MenuBarStyle, PopoverLook,
        };

        let legacy_json = r#"{
            "temperature_unit": "fahrenheit",
            "telemetry_interval_ms": 1000,
            "launch_at_login": true
        }"#;
        let parsed: ApplicationPreferences = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.temperature_unit, TemperatureUnit::Fahrenheit);
        assert_eq!(parsed.telemetry_interval_ms, 1000);
        assert!(parsed.launch_at_login);
        assert_eq!(parsed.menu_bar_style, MenuBarStyle::CompactText);
        assert!(!parsed.traffic_light_menu_bar);
        assert_eq!(parsed.popover_look, PopoverLook::LiquidGlass);
        assert_eq!(parsed.layout_density, LayoutDensity::Comfortable);
        assert_eq!(
            parsed.dynamic_island_display,
            DynamicIslandDisplayMode::Primary
        );
        assert_eq!(parsed.chart_palette, ChartPalette::Default);
    }

    #[test]
    fn custom_shortcuts_validate_persist_and_reject_conflicts() {
        let store = MemoryStore::default();
        let mut preferences = module(store);

        let custom_global = CustomShortcutBinding {
            key_code: 0x11, // T
            modifiers: 1 | 4,
            label: "⌘⌥T".into(),
        };
        let updated = preferences
            .update(ApplicationPreferenceChange::SetGlobalShortcutCustom {
                value: Some(custom_global.clone()),
            })
            .unwrap();
        assert_eq!(updated.global_shortcut, GlobalShortcutPreset::Custom);
        assert_eq!(updated.global_shortcut_custom, Some(custom_global.clone()));

        // Reject Shift-only non-function key
        assert!(preferences
            .update(ApplicationPreferenceChange::SetMicMuteShortcutCustom {
                value: Some(CustomShortcutBinding {
                    key_code: 0x00,
                    modifiers: 2,
                    label: "⇧A".into(),
                }),
            })
            .is_err());

        // Reject out-of-range key code
        assert!(preferences
            .update(ApplicationPreferenceChange::SetMicMuteShortcutCustom {
                value: Some(CustomShortcutBinding {
                    key_code: 0x99,
                    modifiers: 1,
                    label: "⌘?".into(),
                }),
            })
            .is_err());

        // Reject duplicate binding with active global hotkey
        assert!(preferences
            .update(ApplicationPreferenceChange::SetMicMuteShortcutCustom {
                value: Some(custom_global),
            })
            .is_err());

        // Distinct custom mic binding succeeds and enables mic_mute_shortcut
        let custom_mic = CustomShortcutBinding {
            key_code: 0x7A, // F1
            modifiers: 2,   // Shift+F1 (function key allows Shift-only)
            label: "⇧F1".into(),
        };
        let updated = preferences
            .update(ApplicationPreferenceChange::SetMicMuteShortcutCustom {
                value: Some(custom_mic.clone()),
            })
            .unwrap();
        assert!(updated.mic_mute_shortcut);
        assert_eq!(updated.mic_mute_shortcut_custom, Some(custom_mic));
    }

    #[test]
    fn validates_charge_limit_and_prometheus_preferences() {
        let mut preferences = module(MemoryStore::default());

        let mut too_low = ApplicationPreferences::default();
        too_low.charge_limit.limit_percent = 45;
        assert!(validate(&too_low).is_err());

        assert!(preferences
            .update(ApplicationPreferenceChange::SetPrometheusExporter {
                enabled: true,
                port: 80,
            })
            .is_err());

        // Steps stop at the ends of the valid range.
        for (step, limit, heat) in [(-5, 50, 34), (5, 100, 45)] {
            for _ in 0..12 {
                for value in [
                    ChargeLimitChange::StepLimit {
                        percent: step,
                        enable: true,
                    },
                    ChargeLimitChange::StepHeat { celsius: step },
                ] {
                    preferences
                        .update(ApplicationPreferenceChange::SetChargeLimit { value })
                        .unwrap();
                }
            }
            let updated = preferences.current().charge_limit;
            assert!(updated.enabled);
            assert_eq!(updated.limit_percent, limit);
            assert_eq!(updated.heat_protection_celsius, heat);
        }

        let prom = preferences
            .update(ApplicationPreferenceChange::SetPrometheusExporter {
                enabled: true,
                port: 9108,
            })
            .unwrap();
        assert!(prom.prometheus_exporter_enabled);
        assert_eq!(prom.prometheus_exporter_port, 9108);
    }

    #[test]
    fn enabled_features_persist_and_deserialize_with_defaults() {
        use crate::application_preferences::contract::EnabledFeatures;

        let store = MemoryStore::default();
        let shared = store.clone();
        let mut preferences = module(store);

        assert_eq!(
            preferences.current().enabled_features,
            EnabledFeatures::default()
        );

        let next = EnabledFeatures {
            agents: false,
            design: false,
            ..EnabledFeatures::default()
        };
        let updated = preferences
            .update(ApplicationPreferenceChange::SetEnabledFeatures { value: next })
            .unwrap();
        assert!(!updated.enabled_features.agents);
        assert!(!updated.enabled_features.design);
        assert!(updated.enabled_features.fans);

        let reloaded = module(shared).current();
        assert_eq!(reloaded.enabled_features, next);
        assert!(!reloaded.enabled_features.is_tab_enabled("agents"));
        assert!(!reloaded.enabled_features.is_tab_enabled("design"));
        assert!(reloaded.enabled_features.is_tab_enabled("home"));
        assert!(reloaded.enabled_features.is_tab_enabled("settings"));

        // Legacy JSON without enabled_features defaults all flags to true
        let legacy: ApplicationPreferences = serde_json::from_str(
            r#"{
                "temperature_unit": "celsius",
                "telemetry_interval_ms": 1500,
                "launch_at_login": false
            }"#,
        )
        .unwrap();
        assert_eq!(legacy.enabled_features, EnabledFeatures::default());

        // Partial enabled_features JSON defaults omitted flags to true
        let partial: ApplicationPreferences = serde_json::from_str(
            r#"{
                "temperature_unit": "celsius",
                "telemetry_interval_ms": 1500,
                "launch_at_login": false,
                "enabled_features": {"agents": false}
            }"#,
        )
        .unwrap();
        assert!(!partial.enabled_features.agents);
        assert!(partial.enabled_features.fans);
        assert!(partial.enabled_features.system);
        assert!(partial.enabled_features.design);
    }
}
