use super::source_status::Status;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{action_chip, card, identified, page, section_head, text_style};
use rune::{Color, El, LineCap, Shape, ShapeGradient, canvas_with, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, ControlSize, Kit, LineChart, Slider, TextInput};
use statpulse_core::hardware_telemetry::contract::{FanActuationStatus, FanMode};
use statpulse_core::thermal_policy::contract::{ThermalPolicyMode, ThermalRule, ThermalTarget};
use statpulse_core::{clock, menu_bar};
use std::sync::atomic::{AtomicU64, Ordering};

#[allow(clippy::too_many_arguments)]
pub fn build_thermal_curve_shape(
    low_c: f64,
    high_c: f64,
    min_pct: u8,
    max_pct: u8,
    live_cpu_c: Option<f64>,
    accent: Color,
    grid_col: Color,
    warn_col: Color,
    w: f32,
    h: f32,
) -> Shape {
    let pad = 8.0;
    let plot_w = (w - pad * 2.0).max(20.0);
    let plot_h = (h - pad * 2.0).max(20.0);
    let x_for_temp = |t: f64| -> f32 {
        let frac = ((t - 25.0) / 80.0).clamp(0.0, 1.0) as f32;
        pad + frac * plot_w
    };
    let y_for_pct = |p: f64| -> f32 {
        let frac = (p / 100.0).clamp(0.0, 1.0) as f32;
        pad + (1.0 - frac) * plot_h
    };

    let mut shape = Shape::new();
    for pct in [0.0, 25.0, 50.0, 75.0, 100.0] {
        let y = y_for_pct(pct);
        shape = shape.line([pad, y], [pad + plot_w, y], 0.75, LineCap::Butt, grid_col);
    }
    for temp in [30.0, 50.0, 70.0, 90.0] {
        let x = x_for_temp(temp);
        shape = shape.line([x, pad], [x, pad + plot_h], 0.75, LineCap::Butt, grid_col);
    }

    let pts = vec![
        [x_for_temp(25.0), y_for_pct(f64::from(min_pct))],
        [x_for_temp(low_c), y_for_pct(f64::from(min_pct))],
        [x_for_temp(high_c), y_for_pct(f64::from(max_pct))],
        [x_for_temp(105.0), y_for_pct(f64::from(max_pct))],
    ];
    let mut area = pts.clone();
    area.push([x_for_temp(105.0), pad + plot_h]);
    area.push([x_for_temp(25.0), pad + plot_h]);

    shape = shape
        .fill_gradient(
            area,
            ShapeGradient::vertical(accent.alpha(0.28), accent.alpha(0.02)),
        )
        .stroke(pts.clone(), 2.0, accent)
        .rounded_rect([pts[1][0] - 3.0, pts[1][1] - 3.0, 6.0, 6.0], 3.0, accent)
        .rounded_rect([pts[2][0] - 3.0, pts[2][1] - 3.0, 6.0, 6.0], 3.0, accent);

    if let Some(cpu) = live_cpu_c {
        let cx = x_for_temp(cpu);
        shape = shape.line(
            [cx, pad],
            [cx, pad + plot_h],
            1.25,
            LineCap::Round,
            warn_col,
        );
    }
    shape
}

pub fn validate_rule_bounds(
    low_c: f64,
    high_c: f64,
    min_pct: u8,
    max_pct: u8,
) -> Result<(), &'static str> {
    if !(25.0..=95.0).contains(&low_c) || !(35.0..=105.0).contains(&high_c) || high_c <= low_c {
        return Err("High temp must exceed low temp (25–105°C)");
    }
    if min_pct > max_pct || max_pct > 100 {
        return Err("Max fan % must be >= min fan % (0–100%)");
    }
    Ok(())
}

/// Unique without looking at the saved rules: saves run in the background, so the list on screen
/// can still lack a rule that was just saved.
fn new_rule_id(name: &str) -> String {
    static SAVED: AtomicU64 = AtomicU64::new(0);
    format!(
        "rule-{}-{}-{}",
        name.to_lowercase().replace(' ', "-"),
        clock::now_unix_ms(),
        SAVED.fetch_add(1, Ordering::Relaxed)
    )
}

/// The rule the editor saves. Editing keeps the rule's id and whether it is on; a new rule
/// gets an id of its own, so saving it cannot replace another.
fn editor_rule(
    rules: &[ThermalRule],
    editing: Option<String>,
    name: &str,
    target: ThermalTarget,
    (low_celsius, high_celsius): (f64, f64),
    (min_fan_percent, max_fan_percent): (u8, u8),
) -> ThermalRule {
    let active = editing
        .as_ref()
        .and_then(|id| rules.iter().find(|r| &r.id == id))
        .is_none_or(|r| r.active);
    let id = editing.unwrap_or_else(|| new_rule_id(name));
    ThermalRule {
        id,
        name: if name.is_empty() {
            "Custom Rule".into()
        } else {
            name.into()
        },
        target,
        low_celsius,
        high_celsius,
        min_fan_percent,
        max_fan_percent,
        active,
    }
}

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let unit = data.preferences.temperature_unit;
    let mode = &data.policy_settings.mode;
    let fans = data.fans();

    // 1. Policy preset selector + Dust Blast
    let blast_btn = if data.dust_blast_secs > 0 {
        action_chip(
            "fans-blast-stop",
            format!("Blast {}s · Stop", data.dust_blast_secs),
            true,
            Some(palette.bad),
            palette,
            |s| s.cancel_dust_blast(),
        )
    } else {
        action_chip(
            "fans-blast-start",
            "15s Dust Blast",
            false,
            Some(palette.accent),
            palette,
            |s| s.start_dust_blast(),
        )
    };

    let policy_card = card("fans-policy-card", palette)
        .child(section_head(
            "fans-policy-head",
            "Thermal Policy",
            Some(blast_btn),
            palette,
        ))
        .child(
            row()
                .key("fans-policy-row")
                .w_full()
                .gap(5.0)
                .child(action_chip(
                    "fans-mode-auto",
                    "Auto",
                    *mode == ThermalPolicyMode::SystemAuto,
                    None,
                    palette,
                    |s| s.select_thermal_mode(ThermalPolicyMode::SystemAuto),
                ))
                .child(action_chip(
                    "fans-mode-quiet",
                    "Quiet",
                    *mode == ThermalPolicyMode::Quiet,
                    None,
                    palette,
                    |s| s.select_thermal_mode(ThermalPolicyMode::Quiet),
                ))
                .child(action_chip(
                    "fans-mode-perf",
                    "Perf",
                    *mode == ThermalPolicyMode::Performance,
                    None,
                    palette,
                    |s| s.select_thermal_mode(ThermalPolicyMode::Performance),
                ))
                .child(action_chip(
                    "fans-mode-custom",
                    "Custom",
                    *mode == ThermalPolicyMode::Custom,
                    None,
                    palette,
                    |s| s.select_thermal_mode(ThermalPolicyMode::Custom),
                )),
        );

    // 2. Temperature history chart (LineChart) + window selector
    let win = data.history_window.as_str();
    let window_pills = row()
        .key("fans-win-pills")
        .w_full()
        .flex_wrap()
        .gap(4.0)
        .child(action_chip(
            "win-2m",
            "2m",
            win == "2m",
            None,
            palette,
            |s| s.set_history_window("2m"),
        ))
        .child(action_chip(
            "win-1h",
            "1h",
            win == "1h",
            None,
            palette,
            |s| s.set_history_window("1h"),
        ))
        .child(action_chip(
            "win-24h",
            "24h",
            win == "24h",
            None,
            palette,
            |s| s.set_history_window("24h"),
        ))
        .child(action_chip(
            "win-7d",
            "7d",
            win == "7d",
            None,
            palette,
            |s| s.set_history_window("7d"),
        ))
        .child(action_chip(
            "win-rec",
            if data.recording_active {
                format!("● Rec ({})", data.active_recording_samples)
            } else {
                "Record".into()
            },
            data.recording_active,
            Some(palette.bad),
            palette,
            |s| s.toggle_recording(),
        ));

    let samples = &data.history_samples;
    let x_labels = format_history_axis_labels(samples);
    let cpu_series: Vec<f32> = samples.iter().map(|p| p.temp as f32).collect();
    let gpu_series: Vec<f32> = samples.iter().map(|p| p.gpu_pct as f32).collect();

    let chart_el = if cpu_series.is_empty() {
        text("Waiting for history samples...")
            .key("fans-chart-empty")
            .font(text_style(10.5, 400.0, palette))
            .color(palette.text_secondary)
    } else {
        LineChart::new("fans-temp-chart")
            .label("CPU & GPU Temperature History")
            .labels(x_labels)
            .series_colored("CPU °C", cpu_series, palette.accent)
            .series_colored("GPU °C", gpu_series, palette.warn)
            .height(125.0)
            .format(|v| format!("{v:.0}°"))
            .hovered(s.chart_hover)
            .on_hover(|s: &mut AppState, idx| s.chart_hover = idx)
            .build(kit)
    };

    let chart_card = card("fans-chart-card", palette)
        .child(section_head(
            "fans-chart-head",
            "Thermal History",
            None,
            palette,
        ))
        .child(window_pills)
        .child(chart_el);

    // 3. Per-fan speed controls
    let mut fans_card = card("fans-controls-card", palette).child(section_head(
        "fans-controls-head",
        format!("Fans ({})", fans.len()),
        matches!(data.fan_actuation_status, FanActuationStatus::Ready).then(|| {
            el().key("fans-daemon-ok").child(
                Badge::new("Actuation Ready")
                    .variant(BadgeVariant::Success)
                    .build(kit),
            )
        }),
        palette,
    ));

    if !fans.is_empty() && !matches!(data.fan_actuation_status, FanActuationStatus::Ready) {
        fans_card = fans_card.child(Status::HelperNeeded.render("fans-helper-status", palette));
    }
    let no_fans = "No fans detected. This Mac may be fanless.";
    if let Some(status) = Status::telemetry(data, |s| &s.fans, no_fans)
        .or_else(|| fans.is_empty().then_some(Status::Absent(no_fans)))
    {
        fans_card = fans_card.child(status.render("fans-reading-status", palette));
    }
    if !fans.is_empty() {
        for fan in fans {
            let min_rpm = fan.min_speed_rpm.unwrap_or(1000) as f32;
            let max_rpm = fan.max_speed_rpm.unwrap_or(6000).max(min_rpm as i32 + 100) as f32;
            let target_rpm = s
                .fan_targets
                .get(&fan.id)
                .copied()
                .or(fan.target_speed_rpm)
                .unwrap_or(fan.speed_rpm) as f32;
            let clamped = target_rpm.clamp(min_rpm, max_rpm);
            let pct = ((fan.speed_rpm as f32 - min_rpm) / (max_rpm - min_rpm)).clamp(0.0, 1.0);
            let is_manual = matches!(fan.mode, Some(FanMode::Manual));
            let fan_id = fan.id;

            fans_card = fans_card.child(
                col()
                    .key(format!("fan-ctrl-{fan_id}"))
                    .w_full()
                    .gap(6.0)
                    .padding(8.0)
                    .radius(8.0)
                    .fill(palette.surface)
                    .border(1.0, palette.card_border)
                    .child(
                        row()
                            .key(format!("fan-ctrl-{fan_id}-top"))
                            .w_full()
                            .justify_between()
                            .center_y()
                            .child(
                                text(format!("{} · {} RPM", fan.label, fan.speed_rpm))
                                    .key(format!("fan-ctrl-{fan_id}-title"))
                                    .font(text_style(11.0, 600.0, palette))
                                    .color(palette.text),
                            )
                            .child(
                                row()
                                    .key(format!("fan-ctrl-{fan_id}-modes"))
                                    .gap(4.0)
                                    .child(action_chip(
                                        format!("fan-{fan_id}-auto"),
                                        "Auto",
                                        !is_manual,
                                        None,
                                        palette,
                                        move |s| s.set_fan_mode(fan_id, false, None),
                                    ))
                                    .child(action_chip(
                                        format!("fan-{fan_id}-manual"),
                                        "Manual",
                                        is_manual,
                                        Some(palette.warn),
                                        palette,
                                        move |s| {
                                            let rpm = s
                                                .fan_targets
                                                .get(&fan_id)
                                                .copied()
                                                .unwrap_or(clamped.round() as i32);
                                            s.set_fan_mode(fan_id, true, Some(rpm));
                                        },
                                    )),
                            ),
                    )
                    .child(crate::views::progress_bar(
                        format!("fan-ctrl-{fan_id}-prog"),
                        pct,
                        palette.accent,
                        palette,
                    ))
                    .child(
                        row()
                            .key(format!("fan-ctrl-{fan_id}-slider-row"))
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                el().key(format!("fan-ctrl-{fan_id}-slider-box"))
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .child(
                                        Slider::new(format!("fan-slider-{fan_id}"), clamped)
                                            .range(min_rpm..=max_rpm)
                                            .step(50.0)
                                            .control_size(ControlSize::Mini)
                                            .fill()
                                            .label(format!("{} target RPM", fan.label))
                                            .hide_label()
                                            .value_text(format!("{:.0} RPM", clamped))
                                            .on_change(move |s: &mut AppState, val, done| {
                                                let rpm = val.round() as i32;
                                                s.fan_targets.insert(fan_id, rpm);
                                                if done {
                                                    s.set_fan_speed(fan_id, rpm);
                                                }
                                            })
                                            .build(kit),
                                    ),
                            )
                            .child(
                                text(format!("{:.0} RPM", clamped))
                                    .key(format!("fan-ctrl-{fan_id}-target"))
                                    .font(text_style(10.0, 600.0, palette).features("'tnum' 1"))
                                    .color(palette.accent),
                            ),
                    ),
            );
        }
    }

    // 4. Custom thermal rules manager + 2D curve canvas
    let preview_rule = data.policy_settings.rules.iter().find(|r| r.active);
    let (curve_lo, curve_hi, curve_min_p, curve_max_p) = if s.rule_editor_open {
        (s.rule_low_c, s.rule_high_c, s.rule_min_pct, s.rule_max_pct)
    } else if let Some(r) = preview_rule {
        (
            r.low_celsius,
            r.high_celsius,
            r.min_fan_percent,
            r.max_fan_percent,
        )
    } else {
        (55.0, 85.0, 25, 100)
    };
    let live_cpu_c = data.cpu_celsius();
    let accent = palette.accent;
    let grid_col = palette.card_border;
    let warn_col = palette.warn;

    let mut rules_card = card("fans-rules-card", palette)
        .child(section_head(
            "fans-rules-head",
            format!("Custom Curves ({})", data.policy_settings.rules.len()),
            Some(action_chip(
                "fans-rule-new-btn",
                if s.rule_editor_open {
                    "Close"
                } else {
                    "+ New Rule"
                },
                s.rule_editor_open,
                None,
                palette,
                |s| {
                    if s.rule_editor_open {
                        s.rule_editor_open = false;
                        s.rule_editing_id = None;
                    } else {
                        s.rule_editing_id = None;
                        s.rule_name_edit = rune::TextEdit::default();
                        s.rule_low_c = 55.0;
                        s.rule_high_c = 85.0;
                        s.rule_min_pct = 25;
                        s.rule_max_pct = 100;
                        s.rule_editor_open = true;
                    }
                },
            )),
            palette,
        ))
        .child(
            el().key("fans-curve-plot-wrap")
                .w_full()
                .h(92.0)
                .radius(7.0)
                .fill(palette.surface)
                .border(1.0, palette.card_border)
                .child(
                    canvas_with(move |[w, h], _scale| {
                        build_thermal_curve_shape(
                            curve_lo,
                            curve_hi,
                            curve_min_p,
                            curve_max_p,
                            live_cpu_c,
                            accent,
                            grid_col,
                            warn_col,
                            w,
                            h,
                        )
                    })
                    .key("fans-curve-canvas")
                    .w_full()
                    .h_full(),
                ),
        )
        .child(
            row()
                .key("fans-curve-axis-hint")
                .w_full()
                .justify_between()
                .child(
                    text("25°C · 0% fan")
                        .key("fans-curve-min-lbl")
                        .font(text_style(8.5, 500.0, palette))
                        .color(palette.text_tertiary),
                )
                .child(
                    text(format!(
                        "Curve: {curve_lo:.0}–{curve_hi:.0}°C → {curve_min_p}–{curve_max_p}%"
                    ))
                    .key("fans-curve-mid-lbl")
                    .font(text_style(8.5, 600.0, palette))
                    .color(palette.accent),
                )
                .child(
                    text("105°C · 100%")
                        .key("fans-curve-max-lbl")
                        .font(text_style(8.5, 500.0, palette))
                        .color(palette.text_tertiary),
                ),
        );

    if s.rule_editor_open {
        let valid_err =
            validate_rule_bounds(s.rule_low_c, s.rule_high_c, s.rule_min_pct, s.rule_max_pct).err();
        rules_card = rules_card.child(
            col()
                .key("fans-rule-editor")
                .w_full()
                .gap(6.0)
                .padding(8.0)
                .radius(8.0)
                .fill(palette.surface)
                .border(1.0, palette.accent)
                .child(
                    TextInput::new(&s.rule_name_edit)
                        .label("Rule name")
                        .placeholder("Rule name (e.g. Cargo Boost)")
                        .width(None)
                        .on_edit(|s: &mut AppState| &mut s.rule_name_edit)
                        .build(kit),
                )
                .child(
                    row()
                        .key("fans-rule-targets")
                        .gap(4.0)
                        .child(action_chip(
                            "rule-tgt-hottest",
                            "Hottest",
                            s.rule_target == ThermalTarget::Hottest,
                            None,
                            palette,
                            |s| s.rule_target = ThermalTarget::Hottest,
                        ))
                        .child(action_chip(
                            "rule-tgt-cpu",
                            "CPU",
                            s.rule_target == ThermalTarget::Cpu,
                            None,
                            palette,
                            |s| s.rule_target = ThermalTarget::Cpu,
                        ))
                        .child(action_chip(
                            "rule-tgt-gpu",
                            "GPU",
                            s.rule_target == ThermalTarget::Gpu,
                            None,
                            palette,
                            |s| s.rule_target = ThermalTarget::Gpu,
                        )),
                )
                .child(
                    row()
                        .key("fans-rule-bounds")
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(format!("{:.0}–{:.0}°C", s.rule_low_c, s.rule_high_c))
                                .key("fans-rule-bounds-txt")
                                .font(text_style(10.0, 600.0, palette))
                                .color(palette.text),
                        )
                        .child(
                            row()
                                .key("fans-rule-steppers")
                                .gap(4.0)
                                .child(action_chip(
                                    "rule-lo-dn",
                                    "Lo-",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_low_c = (s.rule_low_c - 5.0).max(30.0);
                                    },
                                ))
                                .child(action_chip(
                                    "rule-lo-up",
                                    "Lo+",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_low_c =
                                            (s.rule_low_c + 5.0).min(s.rule_high_c - 5.0);
                                    },
                                ))
                                .child(action_chip(
                                    "rule-hi-dn",
                                    "Hi-",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_high_c =
                                            (s.rule_high_c - 5.0).max(s.rule_low_c + 5.0);
                                    },
                                ))
                                .child(action_chip(
                                    "rule-hi-up",
                                    "Hi+",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_high_c = (s.rule_high_c + 5.0).min(100.0);
                                    },
                                )),
                        ),
                )
                .child(
                    row()
                        .key("fans-rule-pct-bounds")
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(format!("{}–{}% fan", s.rule_min_pct, s.rule_max_pct))
                                .key("fans-rule-pct-txt")
                                .font(text_style(10.0, 600.0, palette))
                                .color(palette.text),
                        )
                        .child(
                            row()
                                .key("fans-rule-pct-steppers")
                                .gap(4.0)
                                .child(action_chip(
                                    "rule-min-dn",
                                    "Min-",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_min_pct = s.rule_min_pct.saturating_sub(10);
                                    },
                                ))
                                .child(action_chip(
                                    "rule-min-up",
                                    "Min+",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_min_pct = (s.rule_min_pct + 10).min(s.rule_max_pct);
                                    },
                                ))
                                .child(action_chip(
                                    "rule-max-dn",
                                    "Max-",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_max_pct =
                                            s.rule_max_pct.saturating_sub(10).max(s.rule_min_pct);
                                    },
                                ))
                                .child(action_chip(
                                    "rule-max-up",
                                    "Max+",
                                    false,
                                    None,
                                    palette,
                                    |s| {
                                        s.rule_max_pct = (s.rule_max_pct + 10).min(100);
                                    },
                                )),
                        ),
                )
                .child(
                    row()
                        .key("fans-rule-save-row")
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(valid_err.unwrap_or("Ready to save"))
                                .key("fans-rule-err")
                                .font(text_style(9.5, 500.0, palette))
                                .color(if valid_err.is_some() {
                                    palette.bad
                                } else {
                                    palette.text_secondary
                                }),
                        )
                        .child(action_chip(
                            "fans-rule-save",
                            if s.rule_editing_id.is_some() {
                                "Update Rule"
                            } else {
                                "Save Rule"
                            },
                            true,
                            Some(palette.accent),
                            palette,
                            |s| {
                                if validate_rule_bounds(
                                    s.rule_low_c,
                                    s.rule_high_c,
                                    s.rule_min_pct,
                                    s.rule_max_pct,
                                )
                                .is_ok()
                                {
                                    let editing = s.rule_editing_id.take();
                                    let rule = editor_rule(
                                        &s.live.policy_settings.rules,
                                        editing,
                                        s.rule_name_edit.text.trim(),
                                        s.rule_target.clone(),
                                        (s.rule_low_c, s.rule_high_c),
                                        (s.rule_min_pct, s.rule_max_pct),
                                    );
                                    s.upsert_thermal_rule(rule);
                                    s.rule_editor_open = false;
                                }
                            },
                        )),
                ),
        );
    }

    for (i, rule) in data.policy_settings.rules.iter().enumerate() {
        let rule_id = rule.id.clone();
        let mut toggled = rule.clone();
        toggled.active = !toggled.active;
        let edit_rule = rule.clone();
        rules_card = rules_card.child(identified(
            format!("fans-rule-row-{}", rule.id),
            row()
                .key(format!("fans-rule-{i}"))
                .w_full()
                .justify_between()
                .center_y()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(palette.surface)
                .child(
                    col()
                        .key(format!("fans-rule-{i}-info"))
                        .gap(2.0)
                        .child(
                            text(rule.name.clone())
                                .key(format!("fans-rule-{i}-name"))
                                .font(text_style(10.5, 600.0, palette))
                                .color(if rule.active {
                                    palette.text
                                } else {
                                    palette.text_tertiary
                                }),
                        )
                        .child(
                            text(format!(
                                "{:.0}–{:.0}°C · {}–{}%",
                                rule.low_celsius,
                                rule.high_celsius,
                                rule.min_fan_percent,
                                rule.max_fan_percent
                            ))
                            .key(format!("fans-rule-{i}-range"))
                            .font(text_style(9.5, 400.0, palette))
                            .color(palette.text_secondary),
                        ),
                )
                .child(
                    row()
                        .key(format!("fans-rule-{i}-acts"))
                        .gap(4.0)
                        .child(action_chip(
                            format!("fans-rule-{i}-tog"),
                            if rule.active { "On" } else { "Off" },
                            rule.active,
                            Some(palette.good),
                            palette,
                            move |s| s.upsert_thermal_rule(toggled.clone()),
                        ))
                        .child(action_chip(
                            format!("fans-rule-{i}-edit"),
                            "Edit",
                            s.rule_editing_id.as_deref() == Some(rule.id.as_str()),
                            None,
                            palette,
                            move |s| {
                                s.rule_editing_id = Some(edit_rule.id.clone());
                                s.rule_name_edit = rune::TextEdit::new(&edit_rule.name);
                                s.rule_target = edit_rule.target.clone();
                                s.rule_low_c = edit_rule.low_celsius;
                                s.rule_high_c = edit_rule.high_celsius;
                                s.rule_min_pct = edit_rule.min_fan_percent;
                                s.rule_max_pct = edit_rule.max_fan_percent;
                                s.rule_editor_open = true;
                            },
                        ))
                        .child(action_chip(
                            format!("fans-rule-{i}-del"),
                            "Delete",
                            false,
                            Some(palette.bad),
                            palette,
                            move |s| {
                                if s.rule_editing_id.as_deref() == Some(rule_id.as_str()) {
                                    s.rule_editing_id = None;
                                    s.rule_editor_open = false;
                                }
                                s.delete_thermal_rule(rule_id.clone());
                            },
                        )),
                ),
        ));
    }

    // 5. Core/sensor temperatures
    let mut sensors_card = card("fans-sensors-card", palette).child(section_head(
        "fans-sensors-head",
        format!("Sensors ({})", data.sensors().len()),
        None,
        palette,
    ));
    for (i, sensor) in data.sensors().iter().take(12).enumerate() {
        sensors_card = sensors_card.child(
            row()
                .key(format!("fans-sensor-{i}"))
                .w_full()
                .justify_between()
                .px(6.0)
                .py(3.0)
                .child(
                    text(sensor.label.clone())
                        .key(format!("fans-sensor-{i}-lbl"))
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    text(menu_bar::format_temperature(Some(sensor.celsius), unit))
                        .key(format!("fans-sensor-{i}-val"))
                        .font(text_style(10.0, 600.0, palette).features("'tnum' 1"))
                        .color(palette.text),
                ),
        );
    }

    page("fans-view")
        .child(policy_card)
        .child(chart_card)
        .child(fans_card)
        .child(rules_card)
        .child(sensors_card)
}

fn format_history_axis_labels(
    samples: &[statpulse_core::telemetry_history::HistorySample],
) -> Vec<String> {
    let latest_ms = samples.last().map(|s| s.ts_ms).unwrap_or(0);
    samples
        .iter()
        .map(|sample| {
            let age_secs = latest_ms.saturating_sub(sample.ts_ms) / 1000;
            if age_secs == 0 {
                "Now".into()
            } else if age_secs < 60 {
                format!("-{age_secs}s")
            } else if age_secs < 3600 {
                format!("-{}m", (age_secs + 30) / 60)
            } else if age_secs < 86_400 {
                format!("-{}h", (age_secs + 1800) / 3600)
            } else {
                format!("-{}d", (age_secs + 43_200) / 86_400)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use statpulse_core::telemetry_history::HistorySample;

    fn sample_at(ts_ms: u64) -> HistorySample {
        HistorySample {
            ts_ms,
            temp: 55.0,
            cpu: 25.0,
            mem_pct: 50.0,
            fan_rpm: 1800.0,
            sys_power: 12.0,
            gpu_pct: 10.0,
            net_down_kbps: None,
            net_up_kbps: None,
        }
    }

    #[test]
    fn rule_bounds_rejects_inverted_temperatures_or_fan_percentages() {
        assert!(validate_rule_bounds(50.0, 80.0, 20, 90).is_ok());
        assert!(validate_rule_bounds(80.0, 80.0, 20, 90).is_err());
        assert!(validate_rule_bounds(50.0, 80.0, 80, 40).is_err());
    }

    #[test]
    fn saving_a_new_rule_never_replaces_an_existing_one() {
        let bounds = ((55.0, 85.0), (25, 100));
        let mut rules = Vec::new();
        for name in ["", "", "Build", "build"] {
            let rule = editor_rule(&rules, None, name, ThermalTarget::Cpu, bounds.0, bounds.1);
            assert!(rules.iter().all(|r: &ThermalRule| r.id != rule.id));
            rules.push(rule);
        }
    }

    #[test]
    fn two_new_rules_saved_before_a_refresh_get_different_ids() {
        let save = |low| {
            editor_rule(
                &[],
                None,
                "Build",
                ThermalTarget::Cpu,
                (low, 85.0),
                (25, 100),
            )
        };
        assert_ne!(save(55.0).id, save(65.0).id);
    }

    #[test]
    fn editing_a_disabled_rule_leaves_it_disabled() {
        let bounds = ((55.0, 85.0), (25, 100));
        let mut off = editor_rule(
            &[],
            None,
            "Quiet night",
            ThermalTarget::Cpu,
            bounds.0,
            bounds.1,
        );
        off.active = false;
        let saved = editor_rule(
            std::slice::from_ref(&off),
            Some(off.id.clone()),
            "Renamed",
            ThermalTarget::Gpu,
            bounds.0,
            bounds.1,
        );
        assert_eq!(saved.id, off.id);
        assert!(!saved.active);
    }

    #[test]
    fn formats_thermal_history_x_labels_as_relative_ages() {
        let latest = 1_000_000_000_u64;
        let samples = vec![
            sample_at(latest - 2 * 86_400 * 1000),
            sample_at(latest - 3 * 3600 * 1000),
            sample_at(latest - 120 * 1000),
            sample_at(latest - 15 * 1000),
            sample_at(latest),
        ];
        assert_eq!(
            format_history_axis_labels(&samples),
            vec!["-2d", "-3h", "-2m", "-15s", "Now"]
        );
    }
}
