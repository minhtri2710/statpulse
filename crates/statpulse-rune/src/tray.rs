use crate::navigation::AppTab;
use crate::runtime::{LiveData, StatPulseRuntime};
use crate::shell::AppState;
use crate::workspace;
use rune::{AppHandle, Display, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use statpulse_core::application_preferences::contract::{
    ApplicationPreferenceChange, LayoutDensity, MenuBarStyle, QuickSwitchId,
};
use statpulse_core::hardware_telemetry::contract::Availability;
use statpulse_core::menu_bar;
use statpulse_core::thermal_policy::contract::ThermalPolicyMode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const MENU_BAR_STYLES: &[(&str, &str, MenuBarStyle)] = &[
    (
        "style_compact_text",
        "Compact Temp",
        MenuBarStyle::CompactText,
    ),
    (
        "style_combined_temp_fan",
        "Temp + Fan RPM",
        MenuBarStyle::CombinedTempFan,
    ),
    (
        "style_combined_temp_power",
        "Temp + Power (W)",
        MenuBarStyle::CombinedTempPower,
    ),
    (
        "style_stacked_readout",
        "Stacked 2-Line",
        MenuBarStyle::StackedReadout,
    ),
    (
        "style_tachometer_gauge",
        "Tachometer",
        MenuBarStyle::TachometerGauge,
    ),
    (
        "style_sparkline_mini",
        "Live Sparkline",
        MenuBarStyle::SparklineMini,
    ),
    (
        "style_per_core_bars",
        "Per-Core Bars",
        MenuBarStyle::PerCoreBars,
    ),
    ("style_bar_chart", "Bar Chart", MenuBarStyle::BarChart),
    ("style_pie", "Pie Gauge", MenuBarStyle::Pie),
    ("style_ring", "Ring Progress", MenuBarStyle::Ring),
    ("style_meter", "Segmented Meter", MenuBarStyle::Meter),
    (
        "style_up_down_graph",
        "Up / Down Graph",
        MenuBarStyle::UpDownGraph,
    ),
    (
        "style_battery_icon",
        "Battery + Temp",
        MenuBarStyle::BatteryIcon,
    ),
];

pub fn menu_on_primary_click(layout: LayoutDensity) -> bool {
    layout == LayoutDensity::DynamicIsland
}

pub fn format_tray_status_line(data: &LiveData) -> String {
    let unit = data.preferences.temperature_unit;
    let fmt_t = |c: Option<f64>| menu_bar::format_temperature(c, unit);
    let cpu = fmt_t(data.cpu_celsius());
    let gpu = fmt_t(data.gpu_celsius());
    let fans = data.fans();
    let fan_part = if !fans.is_empty() {
        let max_rpm = fans.iter().map(|f| f.speed_rpm).max().unwrap_or(0);
        if max_rpm == 0 {
            "Fan Silent".to_string()
        } else {
            format!("Fan {max_rpm} RPM")
        }
    } else {
        "Fan --".to_string()
    };
    let power_part = data
        .battery()
        .and_then(|b| b.power_watts)
        .map(|w| format!(" · {w:.0}W"))
        .unwrap_or_default();
    let awake_part = if data.awake.keep_awake_active {
        " · ☕ Awake"
    } else {
        ""
    };
    format!("CPU {cpu} · GPU {gpu} · {fan_part}{power_part}{awake_part}")
}

pub fn build_tray_menu(data: &LiveData, window_visible: bool) -> Vec<TrayItem> {
    let prefs = &data.preferences;
    let mode = data.policy_settings.mode.clone();
    let awake = &data.awake;
    let is_indefinite = awake.keep_awake_active
        && awake.duration_seconds.is_none()
        && awake.auto_rule_reason.is_none();

    let style_items: Vec<TrayItem> = MENU_BAR_STYLES
        .iter()
        .map(|(id, label, style)| TrayItem::check(*id, *label, prefs.menu_bar_style == *style))
        .collect();

    let thermal_submenu = TrayItem::submenu(
        "Thermal Policy",
        [
            TrayItem::check(
                "policy_system_auto",
                "System Auto (macOS Default)",
                mode == ThermalPolicyMode::SystemAuto,
            ),
            TrayItem::check("policy_quiet", "Quiet", mode == ThermalPolicyMode::Quiet),
            TrayItem::check(
                "policy_performance",
                "Performance",
                mode == ThermalPolicyMode::Performance,
            ),
            TrayItem::check(
                "policy_custom",
                "Custom Curve",
                mode == ThermalPolicyMode::Custom,
            ),
            TrayItem::Separator,
            if data.dust_blast_secs > 0 {
                TrayItem::action("fan_dust_blast_stop", "Stop Dust Blast")
            } else {
                TrayItem::action("fan_dust_blast", "Dust Blast (Max Fans 15s)…")
            },
        ],
    )
    .enabled(prefs.enabled_features.fans);

    let layout_submenu = TrayItem::submenu(
        workspace::TITLE,
        workspace::MODES
            .iter()
            .map(|mode| TrayItem::check(mode.id, mode.label, prefs.layout_density == mode.density)),
    );

    let style_submenu = TrayItem::submenu("Menu Bar Style", style_items);

    let awake_submenu = TrayItem::submenu(
        "Keep Awake",
        [
            TrayItem::check("awake_indefinite", "Indefinitely", is_indefinite),
            TrayItem::check(
                "awake_30m",
                "For 30 Minutes",
                awake.keep_awake_active && awake.duration_seconds == Some(1800),
            ),
            TrayItem::check(
                "awake_1h",
                "For 1 Hour",
                awake.keep_awake_active && awake.duration_seconds == Some(3600),
            ),
            TrayItem::check(
                "awake_2h",
                "For 2 Hours",
                awake.keep_awake_active && awake.duration_seconds == Some(7200),
            ),
            TrayItem::action("awake_off", "Turn Off"),
            TrayItem::Separator,
            TrayItem::check(
                "awake_rule_ac",
                "Auto: While on AC Power",
                awake.rules.while_on_ac,
            ),
            TrayItem::check(
                "awake_rule_ports",
                "Auto: While Dev Ports Active",
                awake.rules.while_ports_active,
            ),
            TrayItem::check(
                "awake_rule_ai",
                "Auto: While AI Agents Working",
                awake.rules.while_ai_agents_active,
            ),
        ],
    )
    .enabled(prefs.enabled_features.awake);

    let switches_submenu = TrayItem::submenu(
        "Quick Switches",
        [
            TrayItem::action("toggle_dark_mode", "Toggle Dark Mode"),
            TrayItem::action("toggle_hidden_files", "Toggle Hidden Files"),
            TrayItem::action("toggle_desktop_icons", "Toggle Desktop Icons"),
            TrayItem::Separator,
            TrayItem::action("clear_clipboard", "Clear Clipboard"),
            TrayItem::action("empty_trash", "Empty Trash"),
        ],
    )
    .enabled(prefs.enabled_features.system);

    let maint_submenu = TrayItem::submenu(
        "Maintenance",
        [
            TrayItem::action("maint_cleanup_orphans", "Clean Orphaned Dev Servers…"),
            TrayItem::action("maint_flush_dns", "Flush DNS Cache"),
            TrayItem::action("maint_purge_ram", "Purge Inactive RAM"),
        ],
    )
    .enabled(prefs.enabled_features.system || prefs.enabled_features.apps);

    vec![
        TrayItem::action("status_line", format_tray_status_line(data)).enabled(false),
        TrayItem::Separator,
        if menu_on_primary_click(prefs.layout_density) {
            TrayItem::action("settings", "Settings…")
        } else {
            TrayItem::action(
                "show",
                if window_visible {
                    "Hide StatPulse"
                } else {
                    "Show StatPulse"
                },
            )
        },
        TrayItem::Separator,
        thermal_submenu,
        layout_submenu,
        style_submenu,
        TrayItem::check(
            "toggle_traffic_light",
            "Traffic Light Menu Bar",
            prefs.traffic_light_menu_bar,
        ),
        TrayItem::Separator,
        awake_submenu,
        switches_submenu,
        maint_submenu,
        TrayItem::Separator,
        TrayItem::action("quit", "Quit StatPulse"),
    ]
}

pub fn default_tray_icon() -> TrayIcon {
    const SIZE: u32 = 36;
    let center = (SIZE as f32 - 1.0) * 0.5;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let ring = (1.5 - (dist - 10.5).abs()).clamp(0.0, 1.0);
            let dot = (3.5 - dist).clamp(0.0, 1.0);
            let alpha = (ring.max(dot) * 255.0).round() as u8;
            let idx = ((y * SIZE + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&[255, 255, 255, alpha]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels)
        .point_size(18.0, 18.0)
        .template(true)
}

pub fn presentation_tray_icon(data: &LiveData) -> TrayIcon {
    let Some(snapshot) = &data.telemetry else {
        return default_tray_icon();
    };
    let presentation = menu_bar::render_menu_bar(snapshot, &data.preferences, &data.temp_history);
    if let Some((rgba, w, h)) = presentation.icon_rgba {
        if w > 0 && h > 0 && rgba.len() == (w * h * 4) as usize {
            return TrayIcon::rgba(w, h, rgba)
                .point_size(w as f32 / 2.0, h as f32 / 2.0)
                .template(presentation.icon_is_template);
        }
    }
    default_tray_icon()
}

fn fnv1a_icon(rgba: &[u8], w: u32, h: u32, template: bool) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in w
        .to_le_bytes()
        .into_iter()
        .chain(h.to_le_bytes())
        .chain([u8::from(template)])
    {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for &b in rgba {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    if hash == 0 || hash == u64::MAX {
        1
    } else {
        hash
    }
}

pub fn sync_tray_presentation(
    tray: &Tray,
    data: &LiveData,
    window_visible: bool,
    last_icon_hash: &AtomicU64,
    last_title: &Mutex<Option<String>>,
) {
    let Some(snapshot) = &data.telemetry else {
        return;
    };
    let presentation = menu_bar::render_menu_bar(snapshot, &data.preferences, &data.temp_history);
    let tray_title = if data.awake.keep_awake_active {
        if presentation.title.is_empty() {
            "☕".to_string()
        } else {
            format!("{} ☕", presentation.title)
        }
    } else {
        presentation.title
    };

    let title_changed = {
        let mut prev = last_title.lock().unwrap();
        if prev.as_deref() == Some(tray_title.as_str()) {
            false
        } else {
            *prev = Some(tray_title.clone());
            true
        }
    };
    if title_changed {
        tray.set_title(tray_title);
    }

    if let Some((rgba, width, height)) = presentation.icon_rgba {
        if width > 0 && height > 0 && rgba.len() == (width * height * 4) as usize {
            let hash = fnv1a_icon(&rgba, width, height, presentation.icon_is_template);
            if last_icon_hash.swap(hash, Ordering::SeqCst) != hash {
                let icon = TrayIcon::rgba(width, height, rgba)
                    .point_size(width as f32 / 2.0, height as f32 / 2.0)
                    .template(presentation.icon_is_template);
                let _ = tray.set_icon(icon);
            }
        }
    } else {
        let hash = fnv1a_icon(&[], 0, 0, true);
        if last_icon_hash.swap(hash, Ordering::SeqCst) != hash {
            let _ = tray.set_icon(default_tray_icon());
        }
    }

    tray.set_menu(build_tray_menu(data, window_visible));
}

pub fn build_tray(
    runtime: &Arc<StatPulseRuntime>,
    app_handle: AppHandle<AppState>,
    tray_slot: &Arc<Mutex<Option<Tray>>>,
) -> Result<Tray, rune::TrayError> {
    let mut initial = runtime.snapshot_live();
    initial.preferences.layout_density = runtime.layout_density();
    let spec = TraySpec::new(
        statpulse_core::BUNDLE_ID,
        menu_bar::format_temperature(initial.cpu_celsius(), initial.preferences.temperature_unit),
        presentation_tray_icon(&initial),
    )
    .tooltip("StatPulse — macOS System, Developer & Thermal Monitor")
    .menu_on_primary_click(menu_on_primary_click(initial.preferences.layout_density))
    .menu(build_tray_menu(&initial, app_handle.is_visible()));

    let rt = runtime.clone();
    let app = app_handle.clone();
    let slot = tray_slot.clone();
    Tray::new(spec, move |event| {
        handle_tray_event(event, &rt, &app, &slot);
    })
}

pub fn handle_tray_event(
    event: TrayEvent,
    runtime: &Arc<StatPulseRuntime>,
    app_handle: &AppHandle<AppState>,
    tray_slot: &Arc<Mutex<Option<Tray>>>,
) {
    match event {
        TrayEvent::Activate { .. } if !menu_on_primary_click(runtime.layout_density()) => {
            toggle_popover_window(runtime, app_handle, tray_slot);
        }
        TrayEvent::MenuOpened => {
            let mut data = runtime.snapshot_live();
            data.preferences.layout_density = runtime.layout_density();
            let visible = runtime.window_visible.load(Ordering::Relaxed);
            if let Ok(guard) = tray_slot.lock() {
                if let Some(tray) = guard.as_ref() {
                    tray.set_menu(build_tray_menu(&data, visible));
                }
            }
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "quit" => {
                runtime.shutdown();
                app_handle.quit();
            }
            "show" => {
                toggle_popover_window(runtime, app_handle, tray_slot);
            }
            "settings" => {
                app_handle.update(|state, _| state.active_tab = AppTab::Settings);
                if app_handle.is_visible() {
                    runtime.collapse_island();
                    app_handle.open();
                } else {
                    toggle_popover_window(runtime, app_handle, tray_slot);
                }
            }
            "policy_system_auto" | "policy_quiet" | "policy_performance" | "policy_custom" => {
                let mode = match id.as_str() {
                    "policy_system_auto" => ThermalPolicyMode::SystemAuto,
                    "policy_quiet" => ThermalPolicyMode::Quiet,
                    "policy_performance" => ThermalPolicyMode::Performance,
                    _ => ThermalPolicyMode::Custom,
                };
                let rt = runtime.clone();
                std::thread::spawn(move || {
                    let _ = rt.select_thermal_mode(mode);
                });
            }
            "fan_dust_blast" | "maint_cleanup_orphans" => {
                if !app_handle.is_visible() {
                    toggle_popover_window(runtime, app_handle, tray_slot);
                }
                app_handle.update(move |s, _| {
                    if id == "fan_dust_blast" {
                        s.start_dust_blast();
                    } else {
                        s.cleanup_orphaned_dev_servers();
                    }
                });
            }
            "fan_dust_blast_stop" => {
                let rt = runtime.clone();
                std::thread::spawn(move || {
                    rt.cancel_dust_blast();
                });
            }
            "awake_indefinite" | "awake_30m" | "awake_1h" | "awake_2h" | "awake_off" => {
                let rt = runtime.clone();
                let id_owned = id.clone();
                std::thread::spawn(move || {
                    let live = rt.snapshot_live();
                    let is_indef = live.awake.keep_awake_active
                        && live.awake.duration_seconds.is_none()
                        && live.awake.auto_rule_reason.is_none();
                    let (enabled, secs) = match id_owned.as_str() {
                        "awake_indefinite" => (!is_indef, None),
                        "awake_30m" => (true, Some(1800)),
                        "awake_1h" => (true, Some(3600)),
                        "awake_2h" => (true, Some(7200)),
                        _ => (false, None),
                    };
                    rt.set_keep_awake(enabled, secs);
                });
            }
            "awake_rule_ac" | "awake_rule_ports" | "awake_rule_ai" => {
                let rt = runtime.clone();
                std::thread::spawn(move || {
                    rt.toggle_keep_awake_rule(&id);
                });
            }
            "toggle_dark_mode"
            | "toggle_hidden_files"
            | "toggle_desktop_icons"
            | "clear_clipboard"
            | "empty_trash" => {
                if let Some(switch_id) = QuickSwitchId::from_id(&id) {
                    let rt = runtime.clone();
                    std::thread::spawn(move || {
                        rt.execute_quick_switch(switch_id);
                    });
                }
            }
            "maint_flush_dns" | "maint_purge_ram" => {
                let rt = runtime.clone();
                std::thread::spawn(move || {
                    rt.run_maintenance(&id);
                });
            }
            id if let Some(mode) = workspace::MODES.iter().find(|mode| mode.id == id) => {
                let rt = runtime.clone();
                std::thread::spawn(move || {
                    let _ = rt.apply_preference(ApplicationPreferenceChange::SetLayoutDensity {
                        value: mode.density,
                    });
                });
            }
            "toggle_traffic_light" => {
                let rt = runtime.clone();
                std::thread::spawn(move || {
                    let current = rt.snapshot_live().preferences.traffic_light_menu_bar;
                    let _ =
                        rt.apply_preference(ApplicationPreferenceChange::SetTrafficLightMenuBar {
                            value: !current,
                        });
                });
            }
            _ => {
                if let Some((_, _, style)) = MENU_BAR_STYLES.iter().find(|(k, _, _)| *k == id) {
                    let style = *style;
                    let rt = runtime.clone();
                    std::thread::spawn(move || {
                        let _ = rt.apply_preference(ApplicationPreferenceChange::SetMenuBarStyle {
                            value: style,
                        });
                    });
                }
            }
        },
        _ => {}
    }
}

fn toggle_popover_window(
    runtime: &Arc<StatPulseRuntime>,
    app_handle: &AppHandle<AppState>,
    tray_slot: &Arc<Mutex<Option<Tray>>>,
) {
    let currently_visible = app_handle.is_visible();
    if currently_visible {
        runtime.window_visible.store(false, Ordering::SeqCst);
        if let Ok(guard) = tray_slot.lock() {
            if let Some(tray) = guard.as_ref() {
                tray.set_highlighted(false);
            }
        }
        app_handle.hide();
    } else {
        runtime.window_visible.store(true, Ordering::SeqCst);
        runtime.collapse_island();
        let tray_rect = tray_slot.lock().ok().and_then(|guard| {
            guard.as_ref().and_then(|tray| {
                tray.set_highlighted(true);
                tray.rect()
            })
        });
        let displays = rune::displays();
        if let Some(display) = tray_display(&displays, tray_rect) {
            let size = runtime.popover_size();
            *runtime.tray_open_frame.lock().unwrap() =
                Some(popover_frame(display, tray_rect, size));
        }
        app_handle.open();
        let rt = runtime.clone();
        std::thread::spawn(move || {
            rt.refresh_now();
        });
    }
}

fn tray_display(displays: &[Display], tray: Option<[i32; 4]>) -> Option<&Display> {
    let primary = displays.iter().find(|d| d.primary).or(displays.first())?;
    #[cfg(target_os = "macos")]
    {
        let pointer = objc2_app_kit::NSEvent::mouseLocation();
        let [_, top, _, height] = primary.native_bounds();
        let pointer_y = top + height - pointer.y;
        if let Some(display) = displays
            .iter()
            .find(|d| contains_point(d.native_bounds(), pointer.x, pointer_y))
        {
            return Some(display);
        }
    }
    tray.and_then(|rect| displays.iter().find(|d| tray_anchor(d, rect).is_some()))
        .or(Some(primary))
}

fn contains_point([x, y, w, h]: [f64; 4], px: f64, py: f64) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

fn tray_anchor(display: &Display, [x, y, w, h]: [i32; 4]) -> Option<(f64, f64)> {
    let center_x = (f64::from(x) + f64::from(w) / 2.0) / display.scale;
    let center_y = (f64::from(y) + f64::from(h) / 2.0) / display.scale;
    contains_point(display_bounds_in_points(display), center_x, center_y)
        .then_some((center_x, (f64::from(y) + f64::from(h)) / display.scale))
}

fn display_bounds_in_points(display: &Display) -> [f64; 4] {
    #[cfg(target_os = "macos")]
    if display.id.is_some() {
        return display.native_bounds();
    }
    let (x, y) = display.position;
    let (w, h) = display.size;
    [f64::from(x), f64::from(y), f64::from(w), f64::from(h)].map(|value| value / display.scale)
}

#[derive(Debug, PartialEq)]
pub struct PopoverFrame {
    pub position: (f64, f64),
    pub size: (f32, f32),
}

fn popover_frame(display: &Display, tray: Option<[i32; 4]>, size: (f32, f32)) -> PopoverFrame {
    let ((x, y), (w, h)) = display.work_area();
    let to_points = |value| value / display.scale;
    let area = [
        to_points(f64::from(x)),
        to_points(f64::from(y)),
        to_points(f64::from(w)),
        to_points(f64::from(h)),
    ];
    let anchor = tray.and_then(|rect| tray_anchor(display, rect));
    fit_popover(area, anchor, size)
}

fn fit_popover(
    [left, top, usable_w, usable_h]: [f64; 4],
    anchor: Option<(f64, f64)>,
    size: (f32, f32),
) -> PopoverFrame {
    let width = f64::from(size.0).min(usable_w);
    let height = f64::from(size.1).min(usable_h);
    let (anchor_x, anchor_y) = anchor.unwrap_or((left + usable_w / 2.0, top));
    let x = (anchor_x - width / 2.0 - left).clamp(0.0, usable_w - width) + left;
    let y = (anchor_y + 6.0 - top).clamp(0.0, usable_h - height) + top;
    PopoverFrame {
        position: (x, y),
        size: (width as f32, height as f32),
    }
}

/// Ensures `Availability` stays cleanly used across builds without dead warnings.
pub fn _has_telemetry(data: &LiveData) -> bool {
    matches!(
        &data.telemetry,
        Some(snap) if matches!(snap.temperatures, Availability::Available { .. })
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::headless_fixture;

    #[test]
    fn popover_clamps_at_right_and_bottom_in_display_points() {
        let frame = fit_popover(
            [0.0, 38.0, 980.0, 720.0],
            Some((950.0, 350.0)),
            (560.0, 680.0),
        );
        assert_eq!(
            frame,
            PopoverFrame {
                position: (420.0, 78.0),
                size: (560.0, 680.0),
            }
        );
    }

    #[test]
    fn popover_shrinks_to_fit_the_usable_display() {
        assert_eq!(
            fit_popover([72.0, 28.0, 540.0, 600.0], None, (560.0, 680.0)),
            PopoverFrame {
                position: (72.0, 28.0),
                size: (540.0, 600.0),
            }
        );
    }

    #[test]
    fn popover_keeps_negative_desktop_coordinates_on_secondary_display() {
        assert_eq!(
            fit_popover(
                [-1440.0, -272.0, 1440.0, 860.0],
                Some((-100.0, -272.0)),
                (560.0, 680.0)
            ),
            PopoverFrame {
                position: (-560.0, -266.0),
                size: (560.0, 680.0),
            }
        );
    }

    fn collect_ids(items: &[TrayItem], out: &mut Vec<String>) {
        for item in items {
            match item {
                TrayItem::Action { id, .. } | TrayItem::Check { id, .. } => out.push(id.clone()),
                TrayItem::Submenu { items, .. } => collect_ids(items, out),
                TrayItem::KeyEquivalent { item, .. } => {
                    collect_ids(std::slice::from_ref(item.as_ref()), out);
                }
                TrayItem::Separator | _ => {}
            }
        }
    }

    #[test]
    fn island_primary_click_uses_the_menu_with_explicit_settings_access() {
        let mut data = headless_fixture();
        for layout in [
            LayoutDensity::Comfortable,
            LayoutDensity::Compact,
            LayoutDensity::DynamicIsland,
        ] {
            data.preferences.layout_density = layout;
            let island = layout == LayoutDensity::DynamicIsland;
            assert_eq!(menu_on_primary_click(layout), island);
            for visible in [false, true] {
                let mut ids = Vec::new();
                collect_ids(&build_tray_menu(&data, visible), &mut ids);
                let has = |id: &str| ids.iter().any(|item| item == id);
                assert_eq!(has("settings"), island);
                assert_eq!(has("show"), !island);
                assert!(has("layout_comfortable") && has("layout_compact") && has("quit"));
            }
        }
    }

    #[test]
    fn tray_menu_contains_all_13_styles_and_core_submenus() {
        let data = headless_fixture();
        let menu = build_tray_menu(&data, true);
        let mut ids = Vec::new();
        collect_ids(&menu, &mut ids);

        assert!(ids.contains(&"show".to_string()));
        assert!(ids.contains(&"quit".to_string()));
        assert!(ids.contains(&"policy_system_auto".to_string()));
        assert!(ids.contains(&"policy_quiet".to_string()));
        assert!(ids.contains(&"policy_performance".to_string()));
        assert!(ids.contains(&"policy_custom".to_string()));
        assert!(ids.contains(&"fan_dust_blast".to_string()));
        assert!(ids.contains(&"layout_comfortable".to_string()));
        assert!(ids.contains(&"layout_compact".to_string()));
        assert!(ids.contains(&"layout_dynamic_island".to_string()));
        assert!(ids.contains(&"toggle_traffic_light".to_string()));
        assert!(ids.contains(&"awake_indefinite".to_string()));
        assert!(ids.contains(&"toggle_dark_mode".to_string()));
        assert!(ids.contains(&"maint_flush_dns".to_string()));

        assert_eq!(MENU_BAR_STYLES.len(), 13);
        for (id, _, _) in MENU_BAR_STYLES {
            assert!(ids.contains(&(*id).to_string()), "missing style {id}");
        }
    }
}
