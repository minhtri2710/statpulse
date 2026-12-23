use super::source_status::Status;
use crate::navigation::AppTab;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::{LookPalette, ThermalLoad, hex, rgba};
use crate::views::{
    CONTROL_RADIUS, LABEL_SIZE, SPACE_MD, SPACE_SM, TITLE_SIZE, action_chip, card,
    format_memory_mb, format_rate_bps, identified, kv_row, mini_sparkline, page, progress_bar,
    responsive_grid, section_head, text_style,
};
use rune::{Color, El, Shadow, Tx, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit};
use rune_motion::motion;
use statpulse_core::application_preferences::contract::TemperatureUnit;
use statpulse_core::hardware_telemetry::contract::{FanActuationStatus, FanMode, FanReading};
use statpulse_core::menu_bar;
use statpulse_core::thermal_policy::contract::ThermalPolicyMode;

const METRIC_TILE_MIN_WIDTH: f32 = 144.0;
const COMPARISON_TILE_MIN_WIDTH: f32 = 72.0;

pub fn build_health_diagnosis(data: &LiveData) -> Vec<String> {
    let unit = data.preferences.temperature_unit;
    let cpu = data.cpu_celsius();
    let high_thresh = f64::from(data.preferences.alerts.high_cpu_celsius);
    let mut lines = Vec::new();

    if let Some(c) = cpu {
        if c >= high_thresh {
            lines.push(format!(
                "Hot thermal state: CPU die at {} (threshold {}°C) — consider Performance mode.",
                format_temp_value(Some(c), unit),
                data.preferences.alerts.high_cpu_celsius
            ));
        } else {
            lines.push(format!(
                "Cool & nominal: CPU is {} — no thermal throttling.",
                format_temp_value(Some(c), unit)
            ));
        }
    }
    if let Some(f) = data.fans().first() {
        lines.push(format!(
            "Cooling: {} spinning at {} RPM ({:.0}% capacity, policy: {:?}).",
            f.label,
            f.speed_rpm,
            fan_percent(f) * 100.0,
            data.policy_settings.mode
        ));
    }
    if let Some(proc) = data.processes().first() {
        lines.push(format!(
            "Top workload: {} using {:.1}% CPU & {} RAM.",
            proc.name,
            proc.cpu_percent,
            format_memory_mb(proc.memory_mb)
        ));
    }
    if let Some(extras) = &data.extras {
        lines.push(format!(
            "Memory: {:.1}/{:.0} GB (pressure: {}, swap {:.0} MB, {:.1} page-ins/s).",
            extras.memory.used_gb,
            extras.memory.total_gb,
            extras.memory.pressure_level,
            extras.memory.swap_used_mb,
            extras.memory.page_ins_per_sec
        ));
        if extras.disk.purgeable_gb >= 2.0 {
            lines.push(format!(
                "APFS storage: {:.0} GB usable free ({:.1} GB purgeable above strict {:.0} GB).",
                extras.disk.free_gb, extras.disk.purgeable_gb, extras.disk.strict_free_gb
            ));
        }
        if !extras.orphaned_servers.is_empty() {
            lines.push(format!(
                "Dev clutter: {} orphaned dev server(s) detached under launchd.",
                extras.orphaned_servers.len()
            ));
        }
    }
    let exposed_count = data
        .ports
        .iter()
        .filter(|p| p.is_exposed && !p.is_system)
        .count();
    if exposed_count > 0 {
        lines.push(format!(
            "Network exposure: {exposed_count} port(s) bound to 0.0.0.0 on LAN."
        ));
    }
    lines
}

fn fan_percent(fan: &FanReading) -> f32 {
    let min = fan.min_speed_rpm.unwrap_or(0) as f32;
    let max = fan.max_speed_rpm.unwrap_or(5500).max(min as i32 + 1) as f32;
    ((fan.speed_rpm as f32 - min) / (max - min)).clamp(0.0, 1.0)
}

fn format_temp_value(celsius: Option<f64>, unit: TemperatureUnit) -> String {
    menu_bar::format_temperature(celsius, unit)
}

fn policy_segment(
    key: &'static str,
    label: &'static str,
    mode: ThermalPolicyMode,
    active: bool,
    palette: &LookPalette,
) -> El {
    let fg = if active {
        hex(0x06090F)
    } else {
        palette.text_secondary
    };
    let radius = if palette.pill_buttons { 999.0 } else { 6.0 };

    let mut btn = row()
        .key(key)
        .role("button")
        .label(label)
        .grow(1.0)
        .h(24.0)
        .px(6.0)
        .center()
        .radius(radius)
        .fill(if active {
            palette.accent
        } else {
            Color::TRANSPARENT
        })
        .hover(if active {
            palette.accent
        } else {
            palette.surface.brightness(1.25)
        })
        .motion(motion::MORPH)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState| {
            s.select_thermal_mode(mode.clone());
        });

    if active {
        btn = btn.box_shadow(Shadow {
            x: 0.0,
            y: 1.0,
            blur: 8.0,
            spread: 0.0,
            color: palette.accent.alpha(0.35),
            inset: false,
        });
    }

    btn.child(
        text(label)
            .key(format!("{key}-txt"))
            .font(text_style(10.0, 600.0, palette))
            .color(fg),
    )
}

#[allow(clippy::too_many_arguments)]
fn bento_tile(
    key: &'static str,
    tag: &'static str,
    sub_right: String,
    value: String,
    accent: Color,
    spark: &[f32],
    target_tab: AppTab,
    palette: &LookPalette,
) -> El {
    col()
        .key(key)
        .role("button")
        .label(tag)
        .gap(SPACE_SM)
        .padding(SPACE_MD)
        .radius(CONTROL_RADIUS)
        .fill(palette.surface)
        .border(1.0, palette.card_border)
        .hover(palette.surface.brightness(1.18))
        .motion(motion::SNAPPY)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState| s.set_tab(target_tab))
        .child(
            row()
                .key(format!("{key}-top"))
                .w_full()
                .justify_between()
                .center_y()
                .gap(SPACE_SM)
                .child(
                    text(tag)
                        .key(format!("{key}-tag"))
                        .font(text_style(LABEL_SIZE, 700.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    text(sub_right)
                        .key(format!("{key}-sub"))
                        .min_w(0.0)
                        .shrink()
                        .truncate()
                        .font(text_style(LABEL_SIZE, 500.0, palette).features("'tnum' 1"))
                        .color(palette.text_tertiary),
                ),
        )
        .child(
            text(value)
                .key(format!("{key}-val"))
                .truncate()
                .font(text_style(TITLE_SIZE, 700.0, palette).features("'tnum' 1"))
                .color(accent),
        )
        .child(mini_sparkline(format!("{key}-spk"), spark, accent, palette))
}

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let unit = data.preferences.temperature_unit;
    let cpu = data.cpu_celsius();
    let gpu = data.gpu_celsius();
    let load = ThermalLoad::from_cpu_celsius(cpu);
    let temp_color = match load {
        ThermalLoad::Cool => palette.good,
        ThermalLoad::Warm => palette.warn,
        ThermalLoad::Hot => palette.bad,
    };

    let fans = data.fans();
    let first_fan = fans.first();
    let fan_val = match first_fan {
        None => "--".into(),
        Some(f) if f.speed_rpm <= 0 => "Silent".into(),
        Some(f) => format!("{} rpm", f.speed_rpm),
    };
    let fan_sub = first_fan
        .map(|f| format!("{:.0}%", fan_percent(f) * 100.0))
        .unwrap_or_else(|| "None".into());

    let peak_sensor = data
        .sensors()
        .iter()
        .max_by(|a, b| a.celsius.total_cmp(&b.celsius));
    let peak_txt = peak_sensor
        .map(|s| format!("Peak {}", format_temp_value(Some(s.celsius), unit)))
        .unwrap_or_else(|| "SoC sensors".into());

    let extras = data.extras.as_ref();
    let battery = data.battery();

    // History series for live sparklines
    let samples = &data.history_samples;
    let cpu_hist: Vec<f32> = samples.iter().map(|h| h.cpu as f32).collect();
    let gpu_hist: Vec<f32> = samples.iter().map(|h| h.gpu_pct as f32).collect();
    let mem_hist: Vec<f32> = samples.iter().map(|h| h.mem_pct as f32).collect();
    let fan_hist: Vec<f32> = samples.iter().map(|h| h.fan_rpm as f32).collect();
    let net_hist: Vec<f32> = samples
        .iter()
        .map(|h| h.net_down_kbps.map_or(f32::NAN, |v| v as f32))
        .collect();
    let pwr_hist: Vec<f32> = samples.iter().map(|h| h.sys_power as f32).collect();

    // 1. History window strip + Record
    let win = data.history_window.as_str();
    let utility_strip = row()
        .key("home-util-strip")
        .w_full()
        .flex_wrap()
        .gap(SPACE_SM)
        .justify_between()
        .center_y()
        .child(
            row()
                .key("home-win-pills")
                .gap(4.0)
                .child(action_chip(
                    "home-w-2m",
                    "2m",
                    win == "2m",
                    None,
                    palette,
                    |s| s.set_history_window("2m"),
                ))
                .child(action_chip(
                    "home-w-1h",
                    "1h",
                    win == "1h",
                    None,
                    palette,
                    |s| s.set_history_window("1h"),
                ))
                .child(action_chip(
                    "home-w-24h",
                    "24h",
                    win == "24h",
                    None,
                    palette,
                    |s| s.set_history_window("24h"),
                ))
                .child(action_chip(
                    "home-w-7d",
                    "7d",
                    win == "7d",
                    None,
                    palette,
                    |s| s.set_history_window("7d"),
                )),
        )
        .child(
            row()
                .key("home-util-right")
                .gap(4.0)
                .child(
                    action_chip(
                        "home-rec-btn",
                        if data.recording_active {
                            format!("● Rec ({})", data.active_recording_samples)
                        } else {
                            "● Rec".into()
                        },
                        data.recording_active,
                        Some(palette.bad),
                        palette,
                        |s| s.toggle_recording(),
                    )
                    .help(if data.recording_active {
                        "Stop telemetry recording"
                    } else {
                        "Record telemetry samples"
                    }),
                )
                .child(
                    action_chip("home-csv-btn", "CSV", false, None, palette, |s| {
                        s.export_history_csv()
                    })
                    .help("Export telemetry history as CSV"),
                )
                .child(
                    action_chip(
                        "home-health-btn",
                        "Health",
                        s.show_health_report,
                        Some(palette.accent),
                        palette,
                        |s| s.show_health_report = !s.show_health_report,
                    )
                    .help("Show or hide the system health report"),
                ),
        );

    // 2. Hero Thermal & Segmented Policy Card
    let thermal_status = Status::telemetry(
        data,
        |s| &s.temperatures,
        "No temperature sensors reported.",
    );
    let mut hero_card = card("home-thermals", palette)
        .child(
            row()
                .key("home-hero-top")
                .w_full()
                .flex_wrap()
                .gap(SPACE_SM)
                .justify_between()
                .center_y()
                .child(
                    row()
                        .key("home-hero-metric")
                        .gap(10.0)
                        .center_y()
                        .child(
                            text(format_temp_value(cpu, unit))
                                .key("home-hero-cpu")
                                .font(text_style(22.0, 700.0, palette).features("'tnum' 1"))
                                .color(temp_color),
                        )
                        .child(
                            col()
                                .key("home-hero-sub")
                                .gap(1.0)
                                .child(
                                    text("CPU Die · Thermals & Policy")
                                        .key("home-hero-lbl")
                                        .font(text_style(10.5, 600.0, palette))
                                        .color(palette.text),
                                )
                                .child(
                                    text(format!(
                                        "{peak_txt} · Package {:.1}W",
                                        extras
                                            .map(|e| e.silicon_power.package_watts)
                                            .filter(|w| *w > 0.0)
                                            .or_else(|| battery.and_then(|b| b.power_watts))
                                            .unwrap_or(0.0)
                                    ))
                                    .key("home-hero-peak")
                                    .font(text_style(9.5, 500.0, palette).features("'tnum' 1"))
                                    .color(palette.text_secondary),
                                ),
                        ),
                )
                .child(if thermal_status.is_none() {
                    el().key("home-thermals-badge").child(
                        Badge::new(match load {
                            ThermalLoad::Cool => "Nominal",
                            ThermalLoad::Warm => "Warm",
                            ThermalLoad::Hot => "Hot",
                        })
                        .variant(match load {
                            ThermalLoad::Cool => BadgeVariant::Success,
                            ThermalLoad::Warm => BadgeVariant::Warning,
                            ThermalLoad::Hot => BadgeVariant::Danger,
                        })
                        .build(kit),
                    )
                } else {
                    el()
                }),
        )
        .child(
            row()
                .key("home-policy-segmented")
                .w_full()
                .padding(3.0)
                .gap(3.0)
                .radius(if palette.pill_buttons { 999.0 } else { 8.0 })
                .fill(palette.rail)
                .border(1.0, palette.card_border)
                .child(policy_segment(
                    "mode-auto",
                    "Auto",
                    ThermalPolicyMode::SystemAuto,
                    data.policy_settings.mode == ThermalPolicyMode::SystemAuto,
                    palette,
                ))
                .child(policy_segment(
                    "mode-quiet",
                    "Quiet",
                    ThermalPolicyMode::Quiet,
                    data.policy_settings.mode == ThermalPolicyMode::Quiet,
                    palette,
                ))
                .child(policy_segment(
                    "mode-perf",
                    "Perf",
                    ThermalPolicyMode::Performance,
                    data.policy_settings.mode == ThermalPolicyMode::Performance,
                    palette,
                ))
                .child(policy_segment(
                    "mode-custom",
                    "Custom",
                    ThermalPolicyMode::Custom,
                    data.policy_settings.mode == ThermalPolicyMode::Custom,
                    palette,
                )),
        );

    if let Some(status) = thermal_status {
        hero_card = hero_card.child(status.render("home-temperature-status", palette));
    }

    // 3. 2x3 Bento Grid with Sparklines
    let total_cpu_pct = data.processes().iter().map(|p| p.cpu_percent).sum::<f64>();
    let mem_val = extras
        .map(|e| format!("{:.1}G", e.memory.used_gb))
        .unwrap_or_else(|| "--".into());
    let mem_sub = extras
        .map(|e| format!("of {:.0}G", e.memory.total_gb))
        .unwrap_or_else(|| "RAM".into());
    let net_rx = extras
        .map(|e| format!("↓{}", format_rate_bps(e.network.rx_bytes_per_sec)))
        .unwrap_or_else(|| "--".into());
    let net_tx = extras
        .map(|e| format!("↑{}", format_rate_bps(e.network.tx_bytes_per_sec)))
        .unwrap_or_else(|| "Link".into());
    let bat_val = battery
        .and_then(|b| b.charge_percent)
        .map(|p| format!("{p}%"))
        .unwrap_or_else(|| "--".into());
    let bat_pwr = battery
        .and_then(|b| b.power_watts)
        .map(|w| format!("{w:.1}W"))
        .unwrap_or_else(|| "Power".into());

    let metrics = responsive_grid("home-metrics", METRIC_TILE_MIN_WIDTH)
        .child(bento_tile(
            "bento-cpu",
            "CPU",
            format!("{total_cpu_pct:.0}% load"),
            format_temp_value(cpu, unit),
            temp_color,
            &cpu_hist,
            AppTab::Fans,
            palette,
        ))
        .child(bento_tile(
            "bento-gpu",
            "GPU",
            "Cluster".into(),
            format_temp_value(gpu, unit),
            palette.accent,
            &gpu_hist,
            AppTab::System,
            palette,
        ))
        .child(bento_tile(
            "bento-mem",
            "MEM",
            mem_sub,
            mem_val,
            palette.accent,
            &mem_hist,
            AppTab::System,
            palette,
        ))
        .child(bento_tile(
            "bento-fan",
            "FANS",
            fan_sub,
            fan_val,
            palette.text,
            &fan_hist,
            AppTab::Fans,
            palette,
        ))
        .child(bento_tile(
            "bento-net",
            "NET",
            net_tx,
            net_rx,
            palette.good,
            &net_hist,
            AppTab::Network,
            palette,
        ))
        .child(bento_tile(
            "bento-bat",
            "BAT",
            bat_pwr,
            bat_val,
            palette.warn,
            &pwr_hist,
            AppTab::Devices,
            palette,
        ));

    // 4. Needs Attention (actionable alerts)
    let hot_culprit = data
        .processes()
        .iter()
        .find(|p| p.cpu_percent >= 50.0 && p.primary_pid > 1);
    let high_thermal = cpu
        .is_some_and(|c| c >= f64::from(data.preferences.alerts.high_cpu_celsius))
        && data.policy_settings.mode != ThermalPolicyMode::Performance;
    let exposed_count = data
        .ports
        .iter()
        .filter(|p| p.is_exposed && !p.is_system)
        .count();
    let orphan_count = extras.map(|e| e.orphaned_servers.len()).unwrap_or(0);
    let attention_count = usize::from(hot_culprit.is_some())
        + usize::from(high_thermal)
        + usize::from(exposed_count > 0)
        + usize::from(orphan_count > 0);

    let attention_card = if attention_count > 0 {
        let mut attn = card("home-attention", palette)
            .border(1.0, palette.warn.alpha(0.45))
            .child(
                row()
                    .key("home-attn-head")
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text("Needs Attention")
                            .key("home-attn-title")
                            .font(text_style(11.0, 600.0, palette))
                            .color(palette.warn),
                    )
                    .child(
                        el().key("home-attn-cnt").child(
                            Badge::new(attention_count.to_string())
                                .variant(BadgeVariant::Warning)
                                .build(kit),
                        ),
                    ),
            );

        if let Some(p) = hot_culprit {
            let pid = p.primary_pid;
            let name = p.name.clone();
            attn = attn.child(identified(
                format!("attn-hot-row-{pid}"),
                row()
                    .key("attn-hot-proc")
                    .w_full()
                    .justify_between()
                    .center_y()
                    .px(7.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        text(format!("{} · {:.0}% CPU", p.name, p.cpu_percent))
                            .key("attn-hot-txt")
                            .font(text_style(10.0, 500.0, palette))
                            .color(palette.text),
                    )
                    .child(action_chip(
                        "attn-hot-quit",
                        "Quit",
                        false,
                        Some(palette.bad),
                        palette,
                        move |s| s.terminate_process(pid, &name),
                    )),
            ));
        }
        if high_thermal {
            attn = attn.child(
                row()
                    .key("attn-thermal")
                    .w_full()
                    .justify_between()
                    .center_y()
                    .px(7.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        text(format!(
                            "CPU at {} · boost cooling",
                            format_temp_value(cpu, unit)
                        ))
                        .key("attn-th-txt")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text),
                    )
                    .child(action_chip(
                        "attn-th-perf",
                        "Perf Mode",
                        true,
                        Some(palette.accent),
                        palette,
                        |s| s.select_thermal_mode(ThermalPolicyMode::Performance),
                    )),
            );
        }
        if orphan_count > 0 {
            attn = attn.child(
                row()
                    .key("attn-orphans")
                    .w_full()
                    .justify_between()
                    .center_y()
                    .px(7.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        text(format!("{orphan_count} orphaned dev server(s)"))
                            .key("attn-orp-txt")
                            .font(text_style(10.0, 500.0, palette))
                            .color(palette.text),
                    )
                    .child(action_chip(
                        "attn-orp-clean",
                        "Clean",
                        false,
                        Some(palette.warn),
                        palette,
                        |s| s.cleanup_orphaned_dev_servers(),
                    )),
            );
        }
        if exposed_count > 0 {
            attn = attn.child(
                row()
                    .key("attn-exposed")
                    .w_full()
                    .justify_between()
                    .center_y()
                    .px(7.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        text(format!("{exposed_count} port(s) bound to 0.0.0.0"))
                            .key("attn-exp-txt")
                            .font(text_style(10.0, 500.0, palette))
                            .color(palette.text),
                    )
                    .child(action_chip(
                        "attn-exp-open",
                        "Inspect",
                        false,
                        None,
                        palette,
                        |s| {
                            s.set_tab(AppTab::Ports);
                            s.ports_filter = crate::views::ports::PortsFilter::Exposed;
                            s.hide_system_ports = true;
                            s.ports_search = rune::TextEdit::default();
                        },
                    )),
            );
        }
        Some(attn)
    } else {
        None
    };

    // 5. Fan Speeds compact card
    let mut fans_card = card("home-fans", palette).child(
        row()
            .key("home-fans-head")
            .w_full()
            .justify_between()
            .center_y()
            .child(
                text("Fan Speeds")
                    .key("home-fans-title")
                    .font(text_style(11.0, 600.0, palette))
                    .color(palette.text),
            )
            .child(
                text(match data.fan_actuation_status {
                    FanActuationStatus::Ready => "Daemon Ready",
                    FanActuationStatus::NotRegistered => "Read-only",
                    FanActuationStatus::Unavailable => "Unavailable",
                })
                .key("home-fans-daemon")
                .font(text_style(9.5, 500.0, palette))
                .color(palette.text_secondary),
            ),
    );
    if fans.is_empty() {
        fans_card = fans_card.child(
            text("Fanless / no SMC fan sensors reported.")
                .key("home-fans-empty")
                .font(text_style(10.5, 400.0, palette))
                .color(palette.text_secondary),
        );
    } else {
        for (i, fan) in fans.iter().enumerate() {
            let pct = fan_percent(fan);
            let mode_label = match fan.mode {
                Some(FanMode::Manual) => "Manual",
                Some(FanMode::SystemAuto) | None => "Auto",
            };
            fans_card = fans_card.child(
                col()
                    .key(format!("home-fan-{i}"))
                    .w_full()
                    .gap(3.0)
                    .child(
                        row()
                            .key(format!("home-fan-{i}-row"))
                            .w_full()
                            .justify_between()
                            .center_y()
                            .child(
                                text(format!("{} ({mode_label})", fan.label))
                                    .key(format!("home-fan-{i}-lbl"))
                                    .font(text_style(10.0, 500.0, palette))
                                    .color(palette.text_tertiary),
                            )
                            .child(
                                text(match fan.max_speed_rpm {
                                    Some(max) => format!("{} / {max} RPM", fan.speed_rpm),
                                    None => format!("{} RPM", fan.speed_rpm),
                                })
                                .key(format!("home-fan-{i}-rpm"))
                                .font(text_style(10.0, 600.0, palette).features("'tnum' 1"))
                                .color(palette.text),
                            ),
                    )
                    .child(progress_bar(
                        format!("home-fan-{i}-prog"),
                        pct,
                        palette.accent,
                        palette,
                    )),
            );
        }
    }

    // 6. Top Processes compact card
    let mut procs_card = card("home-procs", palette).child(
        row()
            .key("home-procs-head")
            .w_full()
            .justify_between()
            .center_y()
            .child(
                text("Top Processes")
                    .key("home-procs-title")
                    .font(text_style(11.0, 600.0, palette))
                    .color(palette.text),
            )
            .child(action_chip(
                "home-procs-more",
                "All Apps →",
                false,
                Some(palette.accent),
                palette,
                |s| s.set_tab(AppTab::Apps),
            )),
    );
    let procs = data.processes();
    if procs.is_empty() {
        procs_card = procs_card.child(
            text("Process list loads when visible.")
                .key("home-procs-empty")
                .font(text_style(10.5, 400.0, palette))
                .color(palette.text_secondary),
        );
    } else {
        for (i, proc) in procs.iter().take(4).enumerate() {
            procs_card = procs_card.child(
                row()
                    .key(format!("home-proc-{i}"))
                    .w_full()
                    .flex_wrap()
                    .gap(SPACE_SM)
                    .justify_between()
                    .center_y()
                    .px(7.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .hover(palette.card)
                    .motion(motion::SNAPPY)
                    .child(
                        text(proc.name.clone())
                            .key(format!("home-proc-{i}-name"))
                            .shrink()
                            .wrap_anywhere()
                            .font(text_style(10.5, 500.0, palette))
                            .color(palette.text),
                    )
                    .child(
                        row()
                            .key(format!("home-proc-{i}-stats"))
                            .gap(10.0)
                            .center_y()
                            .child(
                                text(format!("{:.1}%", proc.cpu_percent))
                                    .key(format!("home-proc-{i}-cpu"))
                                    .font(text_style(10.5, 600.0, palette).features("'tnum' 1"))
                                    .color(if proc.cpu_percent >= 50.0 {
                                        palette.bad
                                    } else {
                                        palette.accent
                                    }),
                            )
                            .child(
                                text(format_memory_mb(proc.memory_mb))
                                    .key(format!("home-proc-{i}-mem"))
                                    .font(text_style(10.0, 500.0, palette).features("'tnum' 1"))
                                    .color(palette.text_secondary),
                            ),
                    ),
            );
        }
    }

    let comparison_card = data.history_comparison.as_ref().map(|cmp| {
        let delta_tile = |key: &'static str, lbl: &'static str, val: f64, suffix: &'static str| {
            let sign = if val >= 0.0 { "+" } else { "" };
            let col_tint = if val > 0.5 {
                palette.warn
            } else {
                palette.good
            };
            col()
                .key(key)
                .gap(1.0)
                .child(
                    text(lbl)
                        .key(format!("{key}-lbl"))
                        .font(text_style(8.5, 500.0, palette))
                        .color(palette.text_tertiary),
                )
                .child(
                    text(format!("{sign}{val:.1}{suffix}"))
                        .key(format!("{key}-val"))
                        .font(text_style(10.0, 700.0, palette).features("'tnum' 1"))
                        .color(col_tint),
                )
        };
        card("home-ab-cmp", palette)
            .child(section_head(
                "home-ab-head",
                format!("{} vs {}", cmp.current.label, cmp.baseline.label),
                Some(
                    text(format!("{}s", cmp.current.duration_secs))
                        .key("home-ab-dur")
                        .font(text_style(9.5, 600.0, palette).features("'tnum' 1"))
                        .color(palette.text_secondary),
                ),
                palette,
            ))
            .child(
                responsive_grid("home-ab-grid", COMPARISON_TILE_MIN_WIDTH)
                    .child(delta_tile("ab-avg-t", "Avg °C", cmp.delta_avg_temp, "°"))
                    .child(delta_tile("ab-pk-t", "Peak °C", cmp.delta_peak_temp, "°"))
                    .child(delta_tile("ab-cpu", "CPU", cmp.delta_avg_cpu, "%"))
                    .child(delta_tile("ab-pwr", "Power", cmp.delta_avg_power_w, "W")),
            )
    });

    let health_card = if s.show_health_report {
        let diagnosis = build_health_diagnosis(data);
        let md_text = format!(
            "# StatPulse Mac Health Report\n{}",
            diagnosis
                .iter()
                .map(|l| format!("- {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let copy_btn = el()
            .key("home-health-copy")
            .label("Copy Health Report Markdown")
            .px(8.0)
            .py(4.0)
            .radius(if palette.pill_buttons { 999.0 } else { 6.0 })
            .fill(palette.accent.alpha(0.18))
            .border(1.0, palette.accent)
            .cursor(rune::Cursor::Pointer)
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                tx.copy(md_text.clone());
                s.live.status_message = Some("Copied Health Report Markdown".into());
            })
            .child(
                text("Copy MD")
                    .key("home-health-copy-t")
                    .font(text_style(9.5, 600.0, palette))
                    .color(palette.accent),
            );

        let mut hc = card("home-health-card", palette)
            .border(1.0, palette.accent.alpha(0.5))
            .child(section_head(
                "home-health-head",
                "Why is my Mac acting like this?",
                Some(copy_btn),
                palette,
            ));
        for (i, line) in diagnosis.into_iter().enumerate() {
            hc = hc.child(
                text(format!("• {line}"))
                    .key(format!("home-health-ln-{i}"))
                    .wrap()
                    .font(text_style(9.5, 400.0, palette))
                    .color(palette.text_secondary),
            );
        }
        Some(hc)
    } else {
        None
    };

    let sensors = data.sensors();
    let spectrum_card = (!sensors.is_empty()).then(|| {
        let mut bars = row()
            .key("home-cores-bars")
            .w_full()
            .h(28.0)
            .px(5.0)
            .py(4.0)
            .radius(6.0)
            .fill(palette.surface)
            .gap(3.0)
            .items_end();
        for (i, sensor) in sensors.iter().take(16).enumerate() {
            let norm = ((sensor.celsius - 25.0) / 70.0).clamp(0.15, 1.0) as f32;
            let bar_col = if sensor.celsius >= 80.0 {
                palette.bad
            } else if sensor.celsius >= 65.0 {
                palette.warn
            } else {
                palette.accent
            };
            bars = bars.child(
                col()
                    .key(format!("home-core-slot-{i}"))
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .justify_end()
                    .radius(2.0)
                    .fill(rgba(255, 255, 255, 0.04))
                    .help(format!("{}: {:.0}°C", sensor.label, sensor.celsius))
                    .child(
                        el().key(format!("home-core-b-{i}"))
                            .w_full()
                            .h_frac(norm)
                            .radius(2.0)
                            .fill(bar_col.alpha(0.90)),
                    ),
            );
        }
        let disk_free_txt = extras
            .map(|e| format!("{:.0} GB", e.disk.free_gb))
            .unwrap_or_else(|| "--".into());
        card("home-cores-card", palette)
            .child(section_head(
                "home-cores-head",
                format!("CPU Cores & Sensors ({})", sensors.len()),
                Some(
                    text(peak_txt.clone())
                        .key("home-cores-peak")
                        .font(text_style(9.5, 500.0, palette).features("'tnum' 1"))
                        .color(palette.text_secondary),
                ),
                palette,
            ))
            .child(bars)
            .child(
                row()
                    .key("home-cores-grid")
                    .w_full()
                    .gap(12.0)
                    .child(
                        col()
                            .key("home-cores-col-l")
                            .grow(1.0)
                            .gap(2.0)
                            .child(kv_row(
                                "cores-cpu-die",
                                "CPU die",
                                format_temp_value(cpu, unit),
                                palette.text,
                                palette,
                            ))
                            .child(kv_row(
                                "cores-peak",
                                "Peak core",
                                format_temp_value(peak_sensor.map(|s| s.celsius), unit),
                                palette.text,
                                palette,
                            )),
                    )
                    .child(
                        col()
                            .key("home-cores-col-r")
                            .grow(1.0)
                            .gap(2.0)
                            .child(kv_row(
                                "cores-gpu",
                                "GPU",
                                format_temp_value(gpu, unit),
                                palette.text,
                                palette,
                            ))
                            .child(kv_row(
                                "cores-disk",
                                "Disk free",
                                disk_free_txt,
                                palette.text,
                                palette,
                            )),
                    ),
            )
    });

    let mut root = page("home-view").child(utility_strip).child(hero_card);
    if let Some(attn) = attention_card {
        root = root.child(attn);
    }
    if let Some(cmp_card) = comparison_card {
        root = root.child(cmp_card);
    }
    if let Some(hc) = health_card {
        root = root.child(hc);
    }
    root = root.child(metrics);
    root = root.child(fans_card).child(procs_card);
    if let Some(spec) = spectrum_card {
        root = root.child(spec);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::headless_fixture;

    #[test]
    fn health_diagnosis_produces_actionable_lines() {
        let data = headless_fixture();
        let lines = build_health_diagnosis(&data);
        assert!(lines.len() >= 4);
        assert!(lines.iter().any(|l| l.contains("CPU")));
        assert!(lines.iter().any(|l| l.contains("Memory:")));
    }
}
