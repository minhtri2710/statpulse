use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{
    SPACE_MD, action_chip, card, identified, kv_row, page, section_head, text_style,
};
use crate::workspace;
use rune::{El, TextEdit, el, row, text};
use rune_kit::{ControlSize, Kit, Switch, TextInput};
use statpulse_core::application_preferences::contract::{
    ApplicationPreferenceChange, DynamicIslandDisplayMode, GlobalShortcutPreset, LayoutDensity,
    SUPPORTED_TELEMETRY_INTERVALS_MS,
};

fn switch_row(
    key: &'static str,
    label: &'static str,
    checked: bool,
    palette: &LookPalette,
    kit: &Kit,
    on_toggle: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .w_full()
        .justify_between()
        .center_y()
        .gap(SPACE_MD)
        .child(
            text(label)
                .key(format!("{key}-lbl"))
                .shrink()
                .wrap()
                .font(text_style(10.0, 500.0, palette))
                .color(palette.text_secondary),
        )
        .child(
            el().key(format!("{key}-sw")).child(
                Switch::new(checked)
                    .label(label)
                    .hide_label()
                    .control_size(ControlSize::Mini)
                    .on_toggle(on_toggle)
                    .build(kit),
            ),
        )
}

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let prefs = &data.preferences;
    let launch_at_login = prefs.launch_at_login;
    let mic_shortcut = prefs.mic_mute_shortcut;

    let mut modes = row()
        .key("workspace-mode-options")
        .w_full()
        .flex_wrap()
        .gap(4.0);
    for mode in workspace::MODES {
        let selected = prefs.layout_density == mode.density;
        modes = modes.child(
            action_chip(mode.id, mode.label, selected, None, palette, move |s| {
                s.select_workspace_mode(mode.density);
            })
            .a11y_selected(selected),
        );
    }
    let mut workspace_card = card("set-workspace-card", palette)
        .child(section_head(
            "set-workspace-head",
            workspace::TITLE,
            None,
            palette,
        ))
        .child(modes);
    if prefs.layout_density == LayoutDensity::DynamicIsland {
        let mut displays = row()
            .key("workspace-display-options")
            .w_full()
            .flex_wrap()
            .gap(4.0);
        for (key, label, value) in [
            ("isl-pri", "Primary", DynamicIslandDisplayMode::Primary),
            (
                "isl-cur",
                "Follow Cursor",
                DynamicIslandDisplayMode::FollowCursor,
            ),
            (
                "isl-all",
                "All Displays",
                DynamicIslandDisplayMode::AllDisplays,
            ),
        ] {
            displays = displays.child(action_chip(
                key,
                label,
                prefs.dynamic_island_display == value,
                None,
                palette,
                move |s| {
                    s.apply_preference(ApplicationPreferenceChange::SetDynamicIslandDisplay {
                        value,
                    });
                },
            ));
        }
        workspace_card = workspace_card
            .child(
                text("Dynamic Island Display")
                    .font(text_style(11.0, 500.0, palette))
                    .color(palette.text_secondary),
            )
            .child(displays);
    }

    // 1. General & Shortcuts
    let mut cadence_btns = row().key("set-cadence-btns").gap(4.0);
    for &ms in &SUPPORTED_TELEMETRY_INTERVALS_MS {
        cadence_btns = cadence_btns.child(action_chip(
            format!("set-cad-{ms}"),
            format!("{:.1}s", ms as f64 / 1000.0),
            prefs.telemetry_interval_ms == ms,
            None,
            palette,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetTelemetryIntervalMs {
                    value: ms,
                });
            },
        ));
    }

    let general_card = card("set-general-card", palette)
        .child(section_head(
            "set-general-head",
            "General & Shortcuts",
            None,
            palette,
        ))
        .child(
            row()
                .key("set-cadence-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Telemetry Cadence")
                        .key("set-cadence-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(cadence_btns),
        )
        .child(switch_row(
            "set-autostart",
            "Launch StatPulse at login",
            launch_at_login,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetLaunchAtLogin {
                    value: !launch_at_login,
                });
            },
        ))
        .child(
            row()
                .key("set-hotkey-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Global Shortcut")
                        .key("set-hotkey-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    row()
                        .key("set-hotkey-btns")
                        .gap(4.0)
                        .child(action_chip(
                            "hk-off",
                            "Off",
                            prefs.global_shortcut == GlobalShortcutPreset::Disabled,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetGlobalShortcut {
                                        value: GlobalShortcutPreset::Disabled,
                                    },
                                );
                            },
                        ))
                        .child(action_chip(
                            "hk-cmds",
                            "⌘⇧S",
                            prefs.global_shortcut == GlobalShortcutPreset::CmdShiftS,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetGlobalShortcut {
                                        value: GlobalShortcutPreset::CmdShiftS,
                                    },
                                );
                            },
                        ))
                        .child(action_chip(
                            "hk-optsp",
                            "⌥Space",
                            prefs.global_shortcut == GlobalShortcutPreset::OptSpace,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetGlobalShortcut {
                                        value: GlobalShortcutPreset::OptSpace,
                                    },
                                );
                            },
                        )),
                ),
        )
        .child(switch_row(
            "set-mic-hk",
            "Global mic-mute shortcut (⌘⇧M)",
            mic_shortcut,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetMicMuteShortcut {
                    value: !mic_shortcut,
                });
            },
        ));

    // 2. Enabled Feature Tabs
    let ef = prefs.enabled_features;
    let tab_toggles = [
        ("Fans", ef.fans, "fans"),
        ("System", ef.system, "system"),
        ("Apps", ef.apps, "apps"),
        ("Network", ef.network, "network"),
        ("Devices", ef.devices, "devices"),
        ("Volume", ef.volume, "volume"),
        ("Ports", ef.ports, "ports"),
        ("Agents", ef.agents, "agents"),
        ("Awake", ef.awake, "awake"),
        ("Design", ef.design, "design"),
    ];
    let mut tabs_card = card("set-tabs-card", palette).child(section_head(
        "set-tabs-head",
        "Enabled Feature Tabs",
        None,
        palette,
    ));
    let mut tab_options = row().key("set-tab-options").w_full().flex_wrap().gap(4.0);
    for (label, on, key_id) in tab_toggles {
        let mut next = ef;
        match key_id {
            "fans" => next.fans = !next.fans,
            "system" => next.system = !next.system,
            "apps" => next.apps = !next.apps,
            "network" => next.network = !next.network,
            "devices" => next.devices = !next.devices,
            "volume" => next.volume = !next.volume,
            "ports" => next.ports = !next.ports,
            "agents" => next.agents = !next.agents,
            "awake" => next.awake = !next.awake,
            "design" => next.design = !next.design,
            _ => {}
        }
        tab_options = tab_options.child(action_chip(
            format!("set-tab-{key_id}"),
            label,
            on,
            Some(palette.accent),
            palette,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetEnabledFeatures { value: next });
            },
        ));
    }
    tabs_card = tabs_card.child(tab_options);

    // 3. Charge Limit Policy
    let cl = prefs.charge_limit;
    let mut cl_toggle = cl;
    cl_toggle.enabled = !cl_toggle.enabled;
    let mut cl_sail = cl;
    cl_sail.sailing_enabled = !cl_sail.sailing_enabled;
    let mut cl_heat = cl;
    cl_heat.heat_protection_enabled = !cl_heat.heat_protection_enabled;
    let mut cl_dn = cl;
    cl_dn.limit_percent = cl_dn.limit_percent.saturating_sub(5).max(50);
    let mut cl_up = cl;
    cl_up.limit_percent = (cl_up.limit_percent + 5).min(100);
    let mut cl_heat_dn = cl;
    cl_heat_dn.heat_protection_celsius =
        cl_heat_dn.heat_protection_celsius.saturating_sub(2).max(30);
    let mut cl_heat_up = cl;
    cl_heat_up.heat_protection_celsius = (cl_heat_up.heat_protection_celsius + 2).min(45);

    let charge_card = card("set-charge-card", palette)
        .child(section_head(
            "set-charge-head",
            "Battery Charge Limit",
            None,
            palette,
        ))
        .child(switch_row(
            "set-cl-en",
            "Enforce SMC battery charge limit",
            cl.enabled,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit { value: cl_toggle })
            },
        ))
        .child(
            row()
                .key("set-cl-pct-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text(format!("Max Charge Limit: {}%", cl.limit_percent))
                        .key("set-cl-pct-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text),
                )
                .child(
                    row()
                        .key("set-cl-pct-btns")
                        .gap(4.0)
                        .child(action_chip(
                            "set-cl-dn",
                            "-5%",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                    value: cl_dn,
                                });
                            },
                        ))
                        .child(action_chip(
                            "set-cl-up",
                            "+5%",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                    value: cl_up,
                                });
                            },
                        )),
                ),
        )
        .child(switch_row(
            "set-cl-sail",
            "Battery sailing hysteresis",
            cl.sailing_enabled,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit { value: cl_sail })
            },
        ))
        .child(
            row()
                .key("set-cl-heat-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text(format!("Heat Pause: {}°C", cl.heat_protection_celsius))
                        .key("set-cl-heat-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    row()
                        .key("set-cl-heat-btns")
                        .gap(4.0)
                        .child(action_chip(
                            "set-cl-h-tog",
                            if cl.heat_protection_enabled {
                                "On"
                            } else {
                                "Off"
                            },
                            cl.heat_protection_enabled,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                    value: cl_heat,
                                });
                            },
                        ))
                        .child(action_chip(
                            "set-cl-h-dn",
                            "-2°",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                    value: cl_heat_dn,
                                });
                            },
                        ))
                        .child(action_chip(
                            "set-cl-h-up",
                            "+2°",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                    value: cl_heat_up,
                                });
                            },
                        )),
                ),
        );

    // 4. Alerts & Auto-Thermal Triggers
    let al = prefs.alerts;
    let mut al_en = al;
    al_en.enabled = !al_en.enabled;
    let mut al_nat = al;
    al_nat.native_notifications = !al_nat.native_notifications;
    let mut al_runaway = al;
    al_runaway.notify_agent_runaway = !al_runaway.notify_agent_runaway;
    let mut al_cpu_dn = al;
    al_cpu_dn.high_cpu_celsius = al_cpu_dn.high_cpu_celsius.saturating_sub(5).max(65);
    let mut al_cpu_up = al;
    al_cpu_up.high_cpu_celsius = (al_cpu_up.high_cpu_celsius + 5).min(100);
    let mut al_disk_dn = al;
    al_disk_dn.low_disk_gb = al_disk_dn.low_disk_gb.saturating_sub(5).max(5);
    let mut al_disk_up = al;
    al_disk_up.low_disk_gb = (al_disk_up.low_disk_gb + 5).min(100);

    let at = prefs.auto_thermal.clone();
    let mut at_perf = at.clone();
    at_perf.performance_on_heavy_load = !at_perf.performance_on_heavy_load;
    let mut at_quiet = at;
    at_quiet.quiet_on_battery = !at_quiet.quiet_on_battery;

    let alerts_card = card("set-alerts-card", palette)
        .child(section_head(
            "set-alerts-head",
            "Alerts & Auto-Thermal",
            None,
            palette,
        ))
        .child(switch_row(
            "set-al-en",
            "Threshold alert evaluator",
            al.enabled,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetAlerts { value: al_en });
            },
        ))
        .child(switch_row(
            "set-al-nat",
            "macOS native notifications",
            al.native_notifications,
            palette,
            kit,
            move |s| s.apply_preference(ApplicationPreferenceChange::SetAlerts { value: al_nat }),
        ))
        .child(switch_row(
            "set-al-agent",
            "Notify on runaway AI agent / CPU",
            al.notify_agent_runaway,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetAlerts { value: al_runaway })
            },
        ))
        .child(
            row()
                .key("set-al-thresh-row")
                .w_full()
                .flex_wrap()
                .gap(4.0)
                .justify_between()
                .center_y()
                .child(
                    text(format!(
                        "CPU ≥ {}°C · Disk ≤ {} GB · Swap ≥ {} MB",
                        al.high_cpu_celsius, al.low_disk_gb, al.high_swap_mb
                    ))
                    .key("set-al-thresh-lbl")
                    .font(text_style(9.5, 500.0, palette))
                    .color(palette.text_secondary),
                )
                .child(
                    row()
                        .key("set-al-thresh-btns")
                        .gap(3.0)
                        .child(action_chip(
                            "set-al-c-dn",
                            "C-",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetAlerts {
                                    value: al_cpu_dn,
                                });
                            },
                        ))
                        .child(action_chip(
                            "set-al-c-up",
                            "C+",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetAlerts {
                                    value: al_cpu_up,
                                });
                            },
                        ))
                        .child(action_chip(
                            "set-al-d-dn",
                            "D-",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetAlerts {
                                    value: al_disk_dn,
                                });
                            },
                        ))
                        .child(action_chip(
                            "set-al-d-up",
                            "D+",
                            false,
                            None,
                            palette,
                            move |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetAlerts {
                                    value: al_disk_up,
                                });
                            },
                        )),
                ),
        )
        .child(switch_row(
            "set-at-perf",
            "Auto-switch to Performance on heavy load",
            prefs.auto_thermal.performance_on_heavy_load,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetAutoThermal {
                    value: at_perf.clone(),
                })
            },
        ))
        .child(switch_row(
            "set-at-quiet",
            "Auto-switch to Quiet on battery power",
            prefs.auto_thermal.quiet_on_battery,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetAutoThermal {
                    value: at_quiet.clone(),
                })
            },
        ));

    // 5. Prometheus Exporter & Updates
    let prom_on = prefs.prometheus_exporter_enabled;
    let prom_port = prefs.prometheus_exporter_port;
    let prom_card = card("set-prom-card", palette)
        .child(section_head(
            "set-prom-head",
            "Prometheus Exporter",
            None,
            palette,
        ))
        .child(switch_row(
            "set-prom-en",
            "Expose OpenMetrics endpoint on localhost",
            prom_on,
            palette,
            kit,
            move |s| {
                s.apply_preference(ApplicationPreferenceChange::SetPrometheusExporter {
                    enabled: !prom_on,
                    port: prom_port,
                });
            },
        ))
        .child(kv_row(
            "set-prom-url",
            "Endpoint",
            format!("http://127.0.0.1:{prom_port}/metrics"),
            if prom_on {
                palette.good
            } else {
                palette.text_tertiary
            },
            palette,
        ));

    let mut update_actions = row().key("set-upd-acts").gap(4.0).child(action_chip(
        "set-upd-check",
        if data.update_checking {
            "Checking..."
        } else {
            "Check Updates"
        },
        data.update_checking,
        Some(palette.accent),
        palette,
        |s| s.check_for_update(),
    ));
    if data.update_offer.is_some() {
        update_actions = update_actions.child(action_chip(
            "set-upd-open",
            "View Offer",
            true,
            Some(palette.good),
            palette,
            |s| s.update_modal_open = true,
        ));
    }

    let roots = &prefs.workspace_roots;
    let mut roots_card = card("set-roots-card", palette)
        .child(section_head(
            "set-roots-head",
            format!("Workspace Roots ({})", roots.len()),
            None,
            palette,
        ))
        .child(
            row()
                .key("set-roots-add-row")
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    el().key("set-roots-input-wrap").grow(1.0).min_w(0.0).child(
                        TextInput::new(&s.workspace_root_input)
                            .label("Workspace root path")
                            .placeholder("~/work or /path/to/repos...")
                            .width(None)
                            .on_edit(|s: &mut AppState| &mut s.workspace_root_input)
                            .build(kit),
                    ),
                )
                .child(action_chip(
                    "set-roots-add-btn",
                    "Add",
                    true,
                    Some(palette.accent),
                    palette,
                    |s| {
                        let raw = s.workspace_root_input.text.trim().to_string();
                        if !raw.is_empty() {
                            let mut next = s.live.preferences.workspace_roots.clone();
                            if !next.iter().any(|r| r == &raw) {
                                next.push(raw);
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetWorkspaceRoots { value: next },
                                );
                            }
                            s.workspace_root_input = TextEdit::default();
                        }
                    },
                )),
        );
    for (i, root_path) in roots.iter().enumerate() {
        let idx = i;
        let next_without: Vec<String> = roots
            .iter()
            .enumerate()
            .filter(|(ri, _)| *ri != idx)
            .map(|(_, p)| p.clone())
            .collect();
        roots_card = roots_card.child(identified(
            format!("set-root-row-{root_path}"),
            row()
                .key(format!("set-root-{i}"))
                .help(root_path.clone())
                .w_full()
                .justify_between()
                .center_y()
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(palette.surface)
                .child(
                    text(root_path)
                        .key(format!("set-root-{i}-lbl"))
                        .font(text_style(9.5, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(action_chip(
                    format!("set-root-{i}-rm"),
                    "Remove",
                    false,
                    Some(palette.bad),
                    palette,
                    move |s| {
                        s.apply_preference(ApplicationPreferenceChange::SetWorkspaceRoots {
                            value: next_without.clone(),
                        });
                    },
                )),
        ));
    }

    let about_card = card("set-about-card", palette)
        .child(section_head(
            "set-about-head",
            format!("StatPulse v{}", statpulse_core::APP_VERSION),
            Some(update_actions),
            palette,
        ))
        .child(kv_row(
            "set-about-engine",
            "UI Runtime",
            "Rune GPU (Metal / CoreText)",
            palette.text_secondary,
            palette,
        ))
        .child(
            row()
                .key("set-about-profiles")
                .w_full()
                .flex_wrap()
                .gap(6.0)
                .child(action_chip(
                    "set-prof-export",
                    "Export Profile JSON",
                    false,
                    Some(palette.accent),
                    palette,
                    |s| s.export_profile_json(),
                ))
                .child(action_chip(
                    "set-prof-import",
                    "Import Desktop JSON",
                    false,
                    None,
                    palette,
                    |s| s.import_profile_from_desktop(),
                )),
        );

    page("settings-root")
        .child(workspace_card)
        .child(general_card)
        .child(tabs_card)
        .child(charge_card)
        .child(alerts_card)
        .child(prom_card)
        .child(roots_card)
        .child(about_card)
}
