use crate::icons;
use crate::navigation::AppTab;
use crate::runtime::LiveData;
use crate::shell::{self, AppState};
use crate::theme::{LookPalette, ThermalLoad, hex, palette_for, rgba};
use crate::views::format_rate_bps;
use rune::{
    Align, Color, ConfiguredOverlay, Cx, DisplayTarget, El, GridTrack, KeyPolicy, OverlayInput,
    OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec, Path, ScreenEdge, Shadow, Shape,
    ShapeGradient, Spring, TextStyle, Transition, Tx, canvas, col, el, row, text,
};
use rune_kit::Kit;
use rune_motion::{Curve, Easing, motion};
use statpulse_core::application_preferences::contract::{
    ChartPalette, DynamicIslandDisplayMode, PopoverLook,
};
use statpulse_core::clock;
use std::time::Duration;

pub const ISLAND_CANVAS_WIDTH: f32 = 584.0;
pub const ISLAND_CANVAS_HEIGHT: f32 = 688.0;
pub const ISLAND_EXPANDED_WIDTH: f32 = 560.0;
pub const ISLAND_EXPANDED_HEIGHT: f32 = 668.0;

pub const ISLAND_EXPAND_SPRING: Spring = Spring::new(0.32, 0.10);
pub const ISLAND_COLLAPSE_SPRING: Spring = Spring::new(0.24, 0.0);
pub const ISLAND_COLLAPSE_SHRINK_DELAY_MS: u64 = 460;
pub const ISLAND_EXPAND_REFRESH_DELAY_MS: u64 = 380;
pub const ISLAND_ANIMATING_QUIET_MS: u64 = 460;

#[derive(Clone, Debug)]
pub struct IslandAlert {
    pub id: u64,
    pub title: String,
    pub detail: Option<String>,
    pub tone: &'static str,
    pub tab: Option<AppTab>,
    pub expires_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollapsedPillKey {
    pub popover_look: PopoverLook,
    pub chart_palette: ChartPalette,
    pub display_mode: DynamicIslandDisplayMode,
    pub thermal_load: ThermalLoad,
    pub cpu_rounded: Option<i32>,
    pub gpu_rounded: Option<i32>,
    pub dust_blast_secs: u32,
    pub fan_rpm: Option<i32>,
    pub watts_tenths: i32,
    pub mem_tenths: Option<i32>,
    pub rx_bucket: Option<(u8, u64)>,
    pub agent_count: usize,
    pub mic_busy: bool,
    pub mic_muted: bool,
    pub cam_busy: bool,
    pub focus_remaining_secs: u32,
    pub awake_active: bool,
    pub awake_remaining_secs: Option<u64>,
    pub alert_id: u64,
    pub approval_len: usize,
    pub first_approval_hash: u64,
}

fn rx_rate_bucket(bps: f64) -> (u8, u64) {
    let abs = bps.max(0.0);
    if abs >= 1_000_000.0 {
        (2, (abs / 100_000.0).round() as u64)
    } else if abs >= 1_000.0 {
        (1, (abs / 1_000.0).round() as u64)
    } else {
        (0, abs.round() as u64)
    }
}

fn fnv1a_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    const FNV_PRIME: u64 = 0x100000001b3;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

pub fn collapsed_pill_key(live: &LiveData, alert: Option<&IslandAlert>) -> CollapsedPillKey {
    let cpu = live.cpu_celsius();
    let gpu = live.gpu_celsius();
    let watts = live
        .extras
        .as_ref()
        .map(|e| e.silicon_power.package_watts)
        .filter(|w| *w > 0.0)
        .or_else(|| live.battery().and_then(|b| b.power_watts))
        .unwrap_or(0.0);
    let first_approval_hash = live
        .agent_hooks
        .pending_approvals
        .first()
        .map(|req| {
            let mut h = 0xcbf29ce484222325_u64;
            h = fnv1a_bytes(h, req.id.as_bytes());
            h = fnv1a_bytes(h, b"\x00");
            h = fnv1a_bytes(h, req.source.as_bytes());
            h = fnv1a_bytes(h, b"\x00");
            h = fnv1a_bytes(h, req.tool_name.as_bytes());
            h = fnv1a_bytes(h, b"\x00");
            fnv1a_bytes(h, req.summary.as_bytes())
        })
        .unwrap_or(0);

    CollapsedPillKey {
        popover_look: live.preferences.popover_look,
        chart_palette: live.preferences.chart_palette,
        display_mode: live.preferences.dynamic_island_display,
        thermal_load: ThermalLoad::from_cpu_celsius(cpu),
        cpu_rounded: cpu.map(|c| c.round() as i32),
        gpu_rounded: gpu.map(|g| g.round() as i32),
        dust_blast_secs: live.dust_blast_secs,
        fan_rpm: live.fans().first().map(|f| f.speed_rpm.max(0)),
        watts_tenths: (watts * 10.0).round() as i32,
        mem_tenths: live
            .extras
            .as_ref()
            .map(|e| (e.memory.used_gb * 10.0).round() as i32),
        rx_bucket: live
            .extras
            .as_ref()
            .map(|e| rx_rate_bucket(e.network.rx_bytes_per_sec)),
        agent_count: live.agent_hooks.sessions.len(),
        mic_busy: live
            .extras
            .as_ref()
            .and_then(|e| e.audio.mic_in_use_by.as_ref())
            .is_some(),
        mic_muted: live.extras.as_ref().is_some_and(|e| e.audio.input_muted),
        cam_busy: live.extras.as_ref().is_some_and(|e| e.audio.camera_in_use),
        focus_remaining_secs: live.focus_remaining_secs,
        awake_active: live.awake.keep_awake_active,
        awake_remaining_secs: live
            .awake
            .keep_awake_active
            .then_some(live.awake.remaining_seconds)
            .flatten(),
        alert_id: alert.map(|a| a.id).unwrap_or(0),
        approval_len: live.agent_hooks.pending_approvals.len(),
        first_approval_hash,
    }
}

pub fn island_pill_dimensions(
    has_notch: bool,
    alert_active: bool,
    approval_active: bool,
) -> (f32, f32) {
    let w = if has_notch {
        488.0
    } else if approval_active {
        360.0
    } else {
        330.0
    };
    let h = 34.0 + if alert_active { 26.0 } else { 0.0 } + if approval_active { 30.0 } else { 0.0 };
    (w, h)
}

pub fn overlay_canvas_size(
    expanded: bool,
    has_notch: bool,
    alert_active: bool,
    approval_active: bool,
) -> (f32, f32) {
    if expanded {
        (ISLAND_CANVAS_WIDTH, ISLAND_CANVAS_HEIGHT)
    } else {
        let (w, h) = island_pill_dimensions(has_notch, alert_active, approval_active);
        (w + if has_notch { 24.0 } else { 12.0 }, h + 10.0)
    }
}

pub fn overlay_input_for_expanded(expanded: bool) -> OverlayInput {
    if expanded {
        OverlayInput::Regions
    } else {
        OverlayInput::All
    }
}

pub fn display_target_for_mode(mode: DynamicIslandDisplayMode) -> (DisplayTarget, bool) {
    match mode {
        DynamicIslandDisplayMode::Primary => (DisplayTarget::Primary, false),
        DynamicIslandDisplayMode::FollowCursor | DynamicIslandDisplayMode::AllDisplays => {
            (DisplayTarget::UnderPointer, true)
        }
    }
}

fn pill_text(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).features("'tnum' 1")
}

fn format_short_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h > 0 {
        format!("{h}h{m:02}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{secs}s")
    }
}

fn render_wave_bars(cpu: Option<f64>, accent: Color) -> El {
    let pct = cpu.unwrap_or(35.0).clamp(15.0, 100.0) as f32 / 100.0;
    let weights = [0.42f32, 0.85, 0.62, 1.0, 0.50];
    let mut wave = row()
        .key("di-wave")
        .gap(1.5)
        .h(10.0)
        .center_y()
        .motion(Spring::NONE);
    for (i, w) in weights.iter().enumerate() {
        let h = (3.5 + pct * w * 6.5).clamp(3.5, 10.0);
        wave = wave.child(
            el().key(format!("di-wave-{i}"))
                .w(2.0)
                .h(h)
                .radius(1.0)
                .fill(accent.alpha(0.78 + w * 0.22)),
        );
    }
    wave
}

fn render_notch_ear(key: &'static str, left: bool, fill: Color) -> El {
    let path = if left {
        Path::new()
            .move_to([10.0, 0.0])
            .line_to([0.0, 0.0])
            .quad_to([10.0, 0.0], [10.0, 10.0])
            .close()
    } else {
        Path::new()
            .move_to([0.0, 0.0])
            .line_to([10.0, 0.0])
            .quad_to([0.0, 0.0], [0.0, 10.0])
            .close()
    };
    canvas(Shape::new().fill_path(&path, fill))
        .key(key)
        .size(10.0, 10.0)
}

fn render_notch_glow(accent: Color) -> El {
    let grad = ShapeGradient::linear(
        [0.0, 0.0],
        [112.0, 0.0],
        [
            (0.0, Color::TRANSPARENT),
            (0.5, accent.alpha(0.75)),
            (1.0, Color::TRANSPARENT),
        ],
    );
    let shape = Shape::new().fill_gradient(
        vec![[0.0, 0.0], [112.0, 0.0], [112.0, 2.5], [0.0, 2.5]],
        grad,
    );
    canvas(shape).key("di-notch-glow").size(112.0, 2.5)
}

fn render_notch_strip(
    _s: &AppState,
    live: &LiveData,
    has_notch: bool,
    palette: &LookPalette,
) -> El {
    let cpu = live.cpu_celsius();
    let gpu = live.gpu_celsius();
    let load = ThermalLoad::from_cpu_celsius(cpu);
    let sev_color = match load {
        ThermalLoad::Cool => palette.good,
        ThermalLoad::Warm => palette.warn,
        ThermalLoad::Hot => palette.bad,
    };

    let cpu_short = cpu
        .map(|c| format!("{c:.0}"))
        .unwrap_or_else(|| "--".into());
    let gpu_short = gpu
        .map(|g| format!("{g:.0}°"))
        .unwrap_or_else(|| "--°".into());
    let fan_txt = if live.dust_blast_secs > 0 {
        format!("Blast {}s", live.dust_blast_secs)
    } else {
        live.fans()
            .first()
            .map(|f| {
                if f.speed_rpm <= 0 {
                    "Silent".into()
                } else {
                    format!("{}rpm", f.speed_rpm)
                }
            })
            .unwrap_or_else(|| "Auto".into())
    };

    let watts = live
        .extras
        .as_ref()
        .map(|e| e.silicon_power.package_watts)
        .filter(|w| *w > 0.0)
        .or_else(|| live.battery().and_then(|b| b.power_watts))
        .unwrap_or(0.0);
    let mem_txt = live
        .extras
        .as_ref()
        .map(|e| format!("{:.1}G", e.memory.used_gb))
        .unwrap_or_else(|| "--G".into());
    let rx_txt = live
        .extras
        .as_ref()
        .map(|e| format!("↓{}", format_rate_bps(e.network.rx_bytes_per_sec)))
        .unwrap_or_default();

    let agent_count = live.agent_hooks.sessions.len();
    let mic_busy = live
        .extras
        .as_ref()
        .and_then(|e| e.audio.mic_in_use_by.as_ref())
        .is_some();
    let mic_muted = live.extras.as_ref().is_some_and(|e| e.audio.input_muted);
    let cam_busy = live.extras.as_ref().is_some_and(|e| e.audio.camera_in_use);

    let mut left_wing = row()
        .key("island-left-wing")
        .gap(5.0)
        .center_y()
        .child(
            el().key("island-sev-dot")
                .size(6.5, 6.5)
                .radius(3.25)
                .fill(sev_color)
                .motion(Spring::NONE)
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 7.0,
                    spread: 0.0,
                    color: sev_color.alpha(0.85),
                    inset: false,
                }),
        )
        .child(render_wave_bars(cpu.map(|c| c.round()), palette.accent))
        .child(
            text(format!("{cpu_short}/{gpu_short} {fan_txt}"))
                .key("island-left-txt")
                .pt(1.0)
                .single_line()
                .truncate()
                .font(pill_text(9.5, 600.0))
                .color(palette.text),
        );
    if has_notch {
        left_wing = left_wing.w_full().min_w(0.0).justify_start();
    }

    let mut top_strip = row()
        .key("island-top-strip")
        .label("Toggle Dynamic Island")
        .w_full()
        .h(34.0)
        .px(12.0)
        .center_y()
        .fill(hex(0x000000))
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut AppState| {
            if s.island_expanded || s.is_island_expanding() {
                s.collapse_island();
            } else {
                s.expand_island();
            }
        });
    top_strip = if has_notch {
        top_strip.grid_columns(&[
            GridTrack::new(0.0, 1.0),
            GridTrack::new(176.0, 0.0),
            GridTrack::new(0.0, 1.0),
        ])
    } else {
        top_strip.justify_between()
    };
    top_strip = top_strip.child(left_wing);

    if has_notch {
        let mut bridge = col()
            .key("island-notch-gap")
            .w(176.0)
            .h(34.0)
            .justify_end()
            .items_center()
            .pb(4.0)
            .gap(3.0);
        if cam_busy {
            bridge = bridge.child(
                el().key("di-cam-dot")
                    .size(5.0, 5.0)
                    .radius(2.5)
                    .fill(palette.good),
            );
        } else if mic_busy {
            bridge = bridge.child(
                el().key("di-mic-dot")
                    .size(5.0, 5.0)
                    .radius(2.5)
                    .fill(palette.warn),
            );
        }
        bridge = bridge.child(render_notch_glow(palette.accent));
        top_strip = top_strip.child(bridge);
    }

    let mut right_wing = row().key("island-right-wing").gap(4.0).center_y().child(
        text(format!("{watts:.1}W {mem_txt} {rx_txt}"))
            .key("island-metrics")
            .pt(1.0)
            .single_line()
            .truncate()
            .font(pill_text(9.0, 500.0))
            .color(palette.text_secondary),
    );
    if has_notch {
        right_wing = right_wing.w_full().min_w(0.0).justify_end();
    }

    if agent_count > 0 {
        right_wing = right_wing.child(
            row()
                .key("island-agents-pill")
                .px(5.0)
                .py(1.5)
                .radius(999.0)
                .center()
                .fill(palette.accent.alpha(0.16))
                .child(
                    text(format!("{agent_count}AI"))
                        .key("island-agents-txt")
                        .font(pill_text(8.0, 700.0))
                        .color(palette.accent),
                ),
        );
    }
    if mic_muted {
        right_wing = right_wing.child(
            row()
                .key("island-mic-mute-pill")
                .px(4.5)
                .py(1.5)
                .radius(999.0)
                .fill(palette.bad.alpha(0.20))
                .border(0.75, palette.bad.alpha(0.35))
                .center()
                .child(
                    rune::icon(&icons::MIC_OFF, 9.0)
                        .key("island-mic-mute-ico")
                        .color(palette.bad),
                ),
        );
    }
    if live.focus_remaining_secs > 0 {
        right_wing = right_wing.child(
            row()
                .key("island-focus-pill")
                .gap(2.5)
                .px(5.0)
                .py(1.5)
                .radius(999.0)
                .fill(palette.accent.alpha(0.20))
                .border(0.75, palette.accent.alpha(0.35))
                .center_y()
                .child(
                    rune::icon(&icons::TIMER, 8.5)
                        .key("island-focus-ico")
                        .color(palette.accent),
                )
                .child(
                    text(format!(
                        "{}:{:02}",
                        live.focus_remaining_secs / 60,
                        live.focus_remaining_secs % 60
                    ))
                    .key("island-focus-txt")
                    .font(pill_text(8.0, 700.0))
                    .color(palette.accent),
                ),
        );
    }
    if live.awake.keep_awake_active {
        let awake_lbl = live
            .awake
            .remaining_seconds
            .map(format_short_duration)
            .unwrap_or_else(|| "∞".into());
        right_wing = right_wing.child(
            row()
                .key("island-awake-pill")
                .gap(2.5)
                .px(5.0)
                .py(1.5)
                .radius(999.0)
                .fill(palette.warn.alpha(0.20))
                .border(0.75, palette.warn.alpha(0.35))
                .center_y()
                .child(
                    rune::icon(&icons::COFFEE, 8.5)
                        .key("island-awake-ico")
                        .color(palette.warn),
                )
                .child(
                    text(awake_lbl)
                        .key("island-awake-txt")
                        .font(pill_text(8.0, 700.0))
                        .color(palette.warn),
                ),
        );
    }

    top_strip.child(right_wing)
}

fn render_collapsed_extras(
    live: &LiveData,
    alert: Option<&IslandAlert>,
    palette: &LookPalette,
) -> Vec<El> {
    let mut rows = Vec::new();
    if let Some(al) = alert {
        let tone_col = match al.tone {
            "bad" => palette.bad,
            "warn" => palette.warn,
            "good" => palette.good,
            _ => palette.accent,
        };
        let al_tab = al.tab;
        rows.push(
            row()
                .key(format!("island-alert-strip-{}", al.id))
                .w_full()
                .h(26.0)
                .px(12.0)
                .justify_between()
                .center_y()
                .fill(hex(0x000000))
                .border_sides([1.0, 0.0, 0.0, 0.0], rgba(255, 255, 255, 0.09))
                .transition(Transition::opacity().combined(Transition::offset(0.0, -4.0)))
                .child(
                    row()
                        .key("island-alert-msg")
                        .gap(5.0)
                        .center_y()
                        .cursor(rune::Cursor::Pointer)
                        .on_press(move |s: &mut AppState| {
                            if let Some(t) = al_tab {
                                s.set_tab(t);
                            }
                            s.expand_island();
                        })
                        .child(
                            el().key("island-alert-dot")
                                .size(6.0, 6.0)
                                .radius(3.0)
                                .fill(tone_col),
                        )
                        .child(
                            text(match &al.detail {
                                Some(d) => format!("{} — {d}", al.title),
                                None => al.title.clone(),
                            })
                            .key("island-alert-txt")
                            .font(pill_text(9.5, 600.0))
                            .color(tone_col),
                        ),
                )
                .child(
                    el().key("island-alert-dismiss")
                        .px(5.0)
                        .py(2.0)
                        .radius(4.0)
                        .cursor(rune::Cursor::Pointer)
                        .on_press(|s: &mut AppState| {
                            s.island_alert = None;
                            if let Some(rt) = &s.runtime {
                                rt.clear_island_alert();
                            }
                        })
                        .child(
                            text("×")
                                .key("island-alert-x")
                                .font(pill_text(10.0, 700.0))
                                .color(palette.text_secondary),
                        ),
                ),
        );
    }

    if let Some(req) = live.agent_hooks.pending_approvals.first() {
        let req_id_allow = req.id.clone();
        let req_id_deny = req.id.clone();
        rows.push(
            row()
                .key("island-approval-strip")
                .w_full()
                .h(30.0)
                .px(12.0)
                .justify_between()
                .center_y()
                .fill(hex(0x000000))
                .border_sides([1.0, 0.0, 0.0, 0.0], rgba(255, 255, 255, 0.12))
                .transition(Transition::opacity().combined(Transition::offset(0.0, -4.0)))
                .child(
                    text(format!(
                        "{} · {}: {}",
                        req.source, req.tool_name, req.summary
                    ))
                    .key("island-approval-txt")
                    .font(pill_text(9.0, 600.0))
                    .color(palette.warn),
                )
                .child(
                    row()
                        .key("island-approval-btns")
                        .gap(4.0)
                        .child(
                            el().key("island-appr-allow")
                                .px(6.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(palette.good.alpha(0.22))
                                .border(1.0, palette.good.alpha(0.65))
                                .cursor(rune::Cursor::Pointer)
                                .on_press(move |s: &mut AppState| {
                                    s.resolve_agent_approval(&req_id_allow, "allow");
                                })
                                .child(
                                    text("Allow")
                                        .key("island-appr-allow-t")
                                        .font(pill_text(9.0, 700.0))
                                        .color(palette.good),
                                ),
                        )
                        .child(
                            el().key("island-appr-deny")
                                .px(6.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(palette.bad.alpha(0.22))
                                .border(1.0, palette.bad.alpha(0.65))
                                .cursor(rune::Cursor::Pointer)
                                .on_press(move |s: &mut AppState| {
                                    s.resolve_agent_approval(&req_id_deny, "deny");
                                })
                                .child(
                                    text("Deny")
                                        .key("island-appr-deny-t")
                                        .font(pill_text(9.0, 700.0))
                                        .color(palette.bad),
                                ),
                        ),
                ),
        );
    }

    rows
}

fn render_morph_shell(s: &AppState, palette: &LookPalette, interactive: bool) -> El {
    let expanded = s.island_expanded;
    let approval_active = !s.live.agent_hooks.pending_approvals.is_empty();
    let (base_w, pill_h) = island_pill_dimensions(
        s.island_has_notch,
        s.island_alert.is_some(),
        approval_active,
    );

    let (target_w, target_h, corners) = if expanded {
        (
            ISLAND_EXPANDED_WIDTH,
            ISLAND_EXPANDED_HEIGHT,
            [0.0, 0.0, 38.0, 38.0],
        )
    } else {
        (
            base_w,
            pill_h,
            [
                0.0,
                0.0,
                if s.island_alert.is_some() { 18.0 } else { 14.0 },
                if s.island_alert.is_some() { 18.0 } else { 14.0 },
            ],
        )
    };

    let mut shell = col()
        .key("island-morph-shell")
        .w(target_w)
        .h(target_h)
        .min_h(0.0)
        .corners(corners)
        .continuous_corners()
        .clip_corners(corners)
        .fill(hex(0x000000))
        .border_sides(
            [0.0, 0.75, 0.75, 0.75],
            rgba(255, 255, 255, if expanded { 0.14 } else { 0.10 }),
        )
        .box_shadow(Shadow {
            x: 0.0,
            y: if expanded { 14.0 } else { 2.0 },
            blur: if expanded { 30.0 } else { 8.0 },
            spread: 0.0,
            color: Color::BLACK.alpha(if expanded { 0.65 } else { 0.35 }),
            inset: false,
        })
        .child(render_notch_strip(s, &s.live, s.island_has_notch, palette));

    if interactive {
        shell = shell
            .hit()
            .hover_delays(Duration::from_millis(100), Duration::from_millis(340))
            .on_hover_change(|s: &mut AppState, inside: bool, _tx: &mut Tx| {
                if inside {
                    if !s.island_expanded
                        && !s.is_island_expanding()
                        && s.live.agent_hooks.pending_approvals.is_empty()
                    {
                        s.expand_island();
                    }
                } else if s.island_expanded
                    && !s.cmd_palette_open
                    && !s.has_pending_action()
                    && !s.rule_editor_open
                    && !s.update_modal_open
                    && s.live.container_logs_target.is_none()
                {
                    s.collapse_island();
                }
            });
    }

    if expanded {
        shell = shell.child(
            el().key("island-workspace-wrap")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .motion(motion::SETTLE)
                .transition(Transition::opacity().combined(Transition::offset(0.0, -6.0)))
                .transition_motion(
                    Curve::Tween {
                        duration: 0.22,
                        easing: Easing::ENTER,
                    },
                    motion::CSS_EXIT,
                )
                .child(shell::render_island_workspace_host(s)),
        );
    } else {
        for extra in render_collapsed_extras(&s.live, s.island_alert.as_ref(), palette) {
            shell = shell.child(extra);
        }
    }

    shell
}

pub fn render_expanded_frame(s: &AppState, palette: &LookPalette) -> El {
    let oled = palette.island_oled();
    col()
        .key("island-expanded-shell")
        .w_full()
        .h_full()
        .min_h(0.0)
        .corners([0.0, 0.0, 38.0, 38.0])
        .continuous_corners()
        .clip_corners([0.0, 0.0, 38.0, 38.0])
        .fill(hex(0x000000))
        .border_sides([0.0, 0.75, 0.75, 0.75], oled.border)
        .child(render_notch_strip(s, &s.live, s.island_has_notch, &oled))
        .child(shell::render_island_workspace_host(s))
}

pub fn view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let prefs = &s.live.preferences;
    let load = ThermalLoad::from_cpu_celsius(s.live.cpu_celsius());
    let oled = palette_for(prefs.popover_look, prefs.chart_palette, load).island_oled();
    let ear_color = hex(0x000000);

    let shell_spring = if s.island_expanded {
        ISLAND_EXPAND_SPRING
    } else {
        ISLAND_COLLAPSE_SPRING
    };

    let mut ear_row = row()
        .key("island-ear-row")
        .items_start()
        .motion(shell_spring);
    if s.island_has_notch {
        ear_row = ear_row.child(render_notch_ear("island-ear-left", true, ear_color));
    }
    ear_row = ear_row.child(render_morph_shell(s, &oled, true));
    if s.island_has_notch {
        ear_row = ear_row.child(render_notch_ear("island-ear-right", false, ear_color));
    }

    col()
        .key("island-overlay-root")
        .w_full()
        .h_full()
        .items_center()
        .child(ear_row)
}

pub fn render_preview(live: &LiveData, palette: &LookPalette, _kit: &Kit) -> El {
    let oled = palette.island_oled();
    let sample_alert = IslandAlert {
        id: 1,
        title: "CPU Thermal Warm".into(),
        detail: Some("81°C under Cargo build".into()),
        tone: "warn",
        tab: Some(AppTab::Fans),
        expires_at_ms: clock::now_unix_ms() + 4_200,
    };
    let preview_state = AppState::new(None, live.clone(), true);

    let mut pill = col()
        .key("island-preview-pill")
        .w(340.0)
        .h(60.0)
        .corners([0.0, 0.0, 18.0, 18.0])
        .continuous_corners()
        .clip_corners([0.0, 0.0, 18.0, 18.0])
        .fill(hex(0x000000))
        .border_sides([0.0, 0.75, 0.75, 0.75], rgba(255, 255, 255, 0.14))
        .child(render_notch_strip(&preview_state, live, false, &oled));
    for extra in render_collapsed_extras(live, Some(&sample_alert), &oled)
        .into_iter()
        .take(1)
    {
        pill = pill.child(extra);
    }

    col()
        .key("island-preview-wrap")
        .w_full()
        .gap(10.0)
        .padding(10.0)
        .radius(10.0)
        .fill(palette.card)
        .border(1.0, palette.card_border)
        .child(
            text("Dynamic Island Overlay Preview")
                .key("island-preview-hdr")
                .font(pill_text(10.5, 600.0))
                .color(palette.text),
        )
        .child(pill)
}

pub(crate) fn on_focus(s: &mut AppState, focused: bool, tx: &mut Tx) {
    if !focused && s.cmd_palette_open {
        tx.animated();
        s.collapse_island();
    }
}

pub fn build_overlay_spec() -> ConfiguredOverlay<AppState> {
    OverlaySpec::new(
        "StatPulseIsland",
        overlay_canvas_size(false, true, false, false),
        view,
    )
    .options(OverlayOptions {
        placement: Some(OverlayPlacement::Edge {
            edge: ScreenEdge::Top,
            margin: 0.0,
            align: Align::Center,
            inset: 0.0,
        }),
        display: DisplayTarget::Primary,
        follow_pointer: false,
        level: OverlayLevel::AboveStatus,
        input: overlay_input_for_expanded(false),
        keys: KeyPolicy::OnDemand,
        prewarm: false,
        ..Default::default()
    })
    .release_gpu_when_hidden()
    .wheel_glide(true)
    .trackpad_momentum(true)
    .on_focus(on_focus)
    .on_key(shell::on_key)
    .animate_reveal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_pill_dimensions_matching_notch_and_state() {
        assert_eq!(island_pill_dimensions(true, false, false), (488.0, 34.0));
        assert_eq!(island_pill_dimensions(true, true, false), (488.0, 60.0));
        assert_eq!(island_pill_dimensions(true, false, true), (488.0, 64.0));
        assert_eq!(island_pill_dimensions(true, true, true), (488.0, 90.0));
        assert_eq!(island_pill_dimensions(false, false, false), (330.0, 34.0));
        assert_eq!(island_pill_dimensions(false, true, false), (330.0, 60.0));
        assert_eq!(island_pill_dimensions(false, false, true), (360.0, 64.0));
    }

    #[test]
    fn computes_tight_collapsed_and_full_expanded_canvas_sizes() {
        assert_eq!(
            overlay_canvas_size(false, true, false, false),
            (512.0, 44.0)
        );
        assert_eq!(overlay_canvas_size(false, true, true, false), (512.0, 70.0));
        assert_eq!(
            overlay_canvas_size(false, false, false, false),
            (342.0, 44.0)
        );
        assert_eq!(
            overlay_canvas_size(true, true, false, false),
            (ISLAND_CANVAS_WIDTH, ISLAND_CANVAS_HEIGHT)
        );
    }

    #[test]
    fn selects_all_input_when_collapsed_and_regions_when_expanded() {
        assert_eq!(overlay_input_for_expanded(false), OverlayInput::All);
        assert_eq!(overlay_input_for_expanded(true), OverlayInput::Regions);
    }

    #[test]
    fn maps_display_modes_to_overlay_targets() {
        assert_eq!(
            display_target_for_mode(DynamicIslandDisplayMode::Primary),
            (DisplayTarget::Primary, false)
        );
        assert_eq!(
            display_target_for_mode(DynamicIslandDisplayMode::FollowCursor),
            (DisplayTarget::UnderPointer, true)
        );
        assert_eq!(
            display_target_for_mode(DynamicIslandDisplayMode::AllDisplays),
            (DisplayTarget::UnderPointer, true)
        );
    }

    #[test]
    fn island_expand_and_collapse_animate_smoothly_without_snapping_or_ear_seams() {
        use rune::{App, AppSpec, Env};

        let size = (ISLAND_CANVAS_WIDTH, ISLAND_CANVAS_HEIGHT);
        let app = App::new(AppSpec::new(
            "StatPulseIsland",
            size,
            || {
                let mut live = crate::runtime::headless_fixture();
                live.agent_hooks.pending_approvals.clear();
                AppState::new(None, live, true)
            },
            view,
        ));
        let mut rt = app.headless_runtime(size, Env::default());
        rt.frame(0.0);

        let rect = |rt: &rune::Runtime<AppState>, key: &str| -> [f32; 4] {
            rt.presented(key)
                .unwrap_or_else(|| panic!("missing presented element {key}"))
                .0
        };

        let initial_shell = rect(&rt, "island-morph-shell");
        assert!((initial_shell[2] - 488.0).abs() < 0.05, "{initial_shell:?}");
        assert!((initial_shell[3] - 34.0).abs() < 0.05, "{initial_shell:?}");

        // Expand via user press on the notch strip, then sample mid-spring (16.7ms + 80ms).
        rt.click("island-top-strip");
        assert!(rt.state.island_expanded);
        rt.frame(0.08);

        let mid_expand_shell = rect(&rt, "island-morph-shell");
        assert!(
            mid_expand_shell[2] > 495.0 && mid_expand_shell[2] < ISLAND_EXPANDED_WIDTH - 2.0,
            "expand width must animate instead of snapping: {mid_expand_shell:?}"
        );
        assert!(
            mid_expand_shell[3] > 60.0 && mid_expand_shell[3] < ISLAND_EXPANDED_HEIGHT - 10.0,
            "expand height must animate instead of snapping: {mid_expand_shell:?}"
        );

        let ear_left = rect(&rt, "island-ear-left");
        let ear_right = rect(&rt, "island-ear-right");
        assert!(
            ((ear_left[0] + ear_left[2]) - mid_expand_shell[0]).abs() < 0.1,
            "left ear seam mid-expand: left={ear_left:?} shell={mid_expand_shell:?}"
        );
        assert!(
            (ear_right[0] - (mid_expand_shell[0] + mid_expand_shell[2])).abs() < 0.1,
            "right ear seam mid-expand: right={ear_right:?} shell={mid_expand_shell:?}"
        );

        let bridge = rect(&rt, "island-notch-gap");
        let bridge_center_x = bridge[0] + bridge[2] * 0.5;
        assert!(
            (bridge_center_x - ISLAND_CANVAS_WIDTH * 0.5).abs() < 0.25,
            "notch bridge drifted off-center mid-expand: {bridge:?}"
        );

        // Settle expanded, then collapse via user press on the notch strip.
        rt.frame(0.6);
        let expanded_shell = rect(&rt, "island-morph-shell");
        assert!(
            (expanded_shell[2] - ISLAND_EXPANDED_WIDTH).abs() < 0.5
                && (expanded_shell[3] - ISLAND_EXPANDED_HEIGHT).abs() < 0.5,
            "expanded shell did not settle: {expanded_shell:?}"
        );

        rt.click("island-top-strip");
        assert!(!rt.state.island_expanded);
        rt.frame(0.08);

        let mid_collapse_shell = rect(&rt, "island-morph-shell");
        assert!(
            mid_collapse_shell[2] > 488.5 && mid_collapse_shell[2] < ISLAND_EXPANDED_WIDTH - 5.0,
            "collapse width must animate smoothly: {mid_collapse_shell:?}"
        );
        assert!(
            mid_collapse_shell[3] > 40.0 && mid_collapse_shell[3] < ISLAND_EXPANDED_HEIGHT - 10.0,
            "collapse height must animate smoothly: {mid_collapse_shell:?}"
        );

        let ear_left = rect(&rt, "island-ear-left");
        let ear_right = rect(&rt, "island-ear-right");
        assert!(
            ((ear_left[0] + ear_left[2]) - mid_collapse_shell[0]).abs() < 0.1,
            "left ear seam mid-collapse: left={ear_left:?} shell={mid_collapse_shell:?}"
        );
        assert!(
            (ear_right[0] - (mid_collapse_shell[0] + mid_collapse_shell[2])).abs() < 0.1,
            "right ear seam mid-collapse: right={ear_right:?} shell={mid_collapse_shell:?}"
        );

        let bridge = rect(&rt, "island-notch-gap");
        let bridge_center_x = bridge[0] + bridge[2] * 0.5;
        assert!(
            (bridge_center_x - ISLAND_CANVAS_WIDTH * 0.5).abs() < 0.25,
            "notch bridge drifted off-center mid-collapse: {bridge:?}"
        );

        // Advance to the window-shrink deadline (460ms total after collapse click) and ensure
        // the collapse spring has settled before the overlay window shrinks.
        rt.frame(0.37);
        let settled_collapse = rect(&rt, "island-morph-shell");
        assert!(
            (settled_collapse[2] - 488.0).abs() < 0.5 && (settled_collapse[3] - 34.0).abs() < 0.5,
            "collapse shell not settled by shrink deadline ({ISLAND_COLLAPSE_SHRINK_DELAY_MS}ms): {settled_collapse:?}"
        );

        // Routine 1s collapsed telemetry updates use `tx.instant()`, so changing wing metrics
        // must land immediately without starting any idle 120 Hz animation.
        rt.settle_all();
        rt.update(|s, tx| {
            tx.instant();
            if let Some(extras) = s.live.extras.as_mut() {
                extras.silicon_power.package_watts += 19.4;
                extras.network.rx_bytes_per_sec += 1_250_000.0;
            }
            if let Some(telemetry) = s.live.telemetry.as_mut()
                && let statpulse_core::hardware_telemetry::contract::Availability::Available {
                    value: fans,
                } = &mut telemetry.fans
                && let Some(fan) = fans.first_mut()
            {
                fan.speed_rpm = 2400;
            }
        });
        rt.frame(1.0 / 120.0);
        for key in ["island-morph-shell", "island-metrics"] {
            let pose = rt
                .presented_pose(key)
                .unwrap_or_else(|| panic!("missing pose for {key}"));
            assert!(
                !pose.moving(),
                "{key} started idle animation on tx.instant() telemetry push"
            );
        }
    }

    #[test]
    fn collapsed_pill_key_ignores_subdisplay_noise_and_tracks_visible_changes() {
        use statpulse_core::hardware_telemetry::contract::Availability;

        let mut base = crate::runtime::headless_fixture();
        base.agent_hooks.pending_approvals.clear();
        if let Some(telemetry) = base.telemetry.as_mut()
            && let Availability::Available { value } = &mut telemetry.temperatures
        {
            value.cpu_celsius = Some(52.1);
        }
        if let Some(extras) = base.extras.as_mut() {
            extras.silicon_power.package_watts = 12.61;
            extras.network.rx_bytes_per_sec = 2_040.0;
        }
        let k0 = collapsed_pill_key(&base, None);

        // Sub-display fluctuations that format to the exact same pill text & bars keep the key equal.
        let mut noisy = base.clone();
        if let Some(telemetry) = noisy.telemetry.as_mut()
            && let Availability::Available { value } = &mut telemetry.temperatures
        {
            value.cpu_celsius = Some(52.4);
        }
        if let Some(extras) = noisy.extras.as_mut() {
            extras.silicon_power.package_watts = 12.64;
            extras.network.rx_bytes_per_sec = 2_049.0;
        }
        assert_eq!(collapsed_pill_key(&noisy, None), k0);

        // Visible display changes must invalidate the key immediately.
        let mut cpu_changed = base.clone();
        if let Some(telemetry) = cpu_changed.telemetry.as_mut()
            && let Availability::Available { value } = &mut telemetry.temperatures
        {
            value.cpu_celsius = Some(52.6);
        }
        assert_ne!(collapsed_pill_key(&cpu_changed, None), k0);

        let mut watts_changed = base.clone();
        watts_changed
            .extras
            .as_mut()
            .unwrap()
            .silicon_power
            .package_watts = 12.7;
        assert_ne!(collapsed_pill_key(&watts_changed, None), k0);

        let mut mic_changed = base.clone();
        mic_changed.extras.as_mut().unwrap().audio.input_muted = true;
        assert_ne!(collapsed_pill_key(&mic_changed, None), k0);

        let mut look_changed = base.clone();
        look_changed.preferences.popover_look = PopoverLook::Neon;
        assert_ne!(collapsed_pill_key(&look_changed, None), k0);

        let mut awake_changed = base.clone();
        awake_changed.awake.keep_awake_active = !awake_changed.awake.keep_awake_active;
        assert_ne!(collapsed_pill_key(&awake_changed, None), k0);

        let alert = IslandAlert {
            id: 99,
            title: "Warm".into(),
            detail: None,
            tone: "warn",
            tab: None,
            expires_at_ms: 0,
        };
        assert_ne!(collapsed_pill_key(&base, Some(&alert)), k0);
    }

    #[test]
    fn island_modals_keep_overlay_hit_regions_and_remain_interactive() {
        use rune::{App, AppSpec, Env, Key, KeyEvent, Mods};
        use statpulse_core::application_preferences::contract::LayoutDensity;

        let size = (ISLAND_CANVAS_WIDTH, ISLAND_CANVAS_HEIGHT);
        let app = App::new(AppSpec {
            on_key: Some(shell::on_key),
            ..AppSpec::new(
                "StatPulseIsland",
                size,
                || {
                    let mut live = crate::runtime::headless_fixture();
                    live.preferences.layout_density = LayoutDensity::DynamicIsland;
                    let mut state = AppState::new(None, live, true);
                    state.island_expanded = true;
                    state
                },
                view,
            )
        });
        let mut rt = app.headless_runtime(size, Env::default());
        rt.frame(0.0);

        let rect = |rt: &rune::Runtime<AppState>, key: &str| -> [f32; 4] {
            rt.presented(key)
                .unwrap_or_else(|| panic!("missing presented element {key}"))
                .0
        };
        let contains_rect = |outer: [f32; 4], inner: [f32; 4]| -> bool {
            outer[0] <= inner[0] + 0.5
                && outer[1] <= inner[1] + 0.5
                && outer[2] >= inner[2] - 0.5
                && outer[3] >= inner[3] - 0.5
        };
        let assert_shell_hit_covered = |rt: &rune::Runtime<AppState>, label: &str| {
            let shell_r = rect(rt, "island-morph-shell");
            let shell_bounds = [
                shell_r[0],
                shell_r[1],
                shell_r[0] + shell_r[2],
                shell_r[1] + shell_r[3],
            ];
            let regions = rt.hit_regions();
            assert!(
                !regions.is_empty(),
                "{label}: overlay hit_regions unexpectedly empty (would set ignoresMouseEvents=true)"
            );
            assert!(
                regions.iter().any(|&r| contains_rect(r, shell_bounds)),
                "{label}: no hit_region covers full shell {shell_bounds:?}, got {regions:?}"
            );
        };
        let click_point = |rt: &mut rune::Runtime<AppState>, x: f32, y: f32| {
            rt.pointer_down(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            rt.frame(0.05);
        };
        let cmd = Mods {
            cmd: true,
            ..Mods::default()
        };
        let plain = Mods::default();

        assert_shell_hit_covered(&rt, "expanded idle");

        // 1. Open Command Palette via header icon button and verify overlay hit regions remain intact.
        rt.click("di-btn-cmd");
        rt.frame(1.0 / 60.0);
        rt.frame(0.05);
        assert!(rt.state.cmd_palette_open);
        assert_shell_hit_covered(&rt, "command palette open");

        // 2. Type query into autofocused search field and press Enter.
        rt.key(KeyEvent {
            key: Key::Text("volume".into()),
            mods: plain,
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.cmd_query.text, "volume");
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: plain,
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.active_tab, AppTab::Volume);
        assert!(!rt.state.cmd_palette_open);

        // 3. Re-open with Cmd+K and dismiss by clicking the modal backdrop outside the card.
        rt.key(KeyEvent {
            key: Key::Command('k'),
            mods: cmd,
        });
        rt.frame(1.0 / 60.0);
        rt.frame(0.05);
        assert!(rt.state.cmd_palette_open);
        assert_shell_hit_covered(&rt, "command palette reopened");
        let backdrop_r = rect(&rt, "di-modal-backdrop");
        click_point(&mut rt, backdrop_r[0] + 10.0, backdrop_r[1] + 10.0);
        assert!(
            !rt.state.cmd_palette_open,
            "clicking backdrop outside cmd-palette-card must dismiss Command Palette"
        );

        // 4. Re-open with Cmd+K and dismiss via Escape.
        rt.key(KeyEvent {
            key: Key::Command('k'),
            mods: cmd,
        });
        rt.frame(1.0 / 60.0);
        rt.frame(0.05);
        assert!(rt.state.cmd_palette_open);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: plain,
        });
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.cmd_palette_open);

        // 5. Open non-outside-dismissible Action Confirmation modal, verify hit regions and outside click / cancel.
        rt.update(|s, _| s.start_dust_blast());
        rt.frame(1.0 / 60.0);
        rt.frame(0.05);
        assert!(rt.state.has_pending_action());
        assert_shell_hit_covered(&rt, "action confirmation open");
        let backdrop_r = rect(&rt, "di-modal-backdrop");
        click_point(&mut rt, backdrop_r[0] + 10.0, backdrop_r[1] + 10.0);
        assert!(
            rt.state.has_pending_action(),
            "outside backdrop click must not dismiss modal(false, ...) action confirmation"
        );
        rt.click("action-cancel");
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.has_pending_action());

        // 6. Collapsing the island clears any open modal cleanly.
        rt.key(KeyEvent {
            key: Key::Command('k'),
            mods: cmd,
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.cmd_palette_open);
        rt.update(|s, _| s.collapse_island());
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.island_expanded);
        assert!(!rt.state.cmd_palette_open);
        assert!(!rt.state.has_pending_action());
    }

    #[test]
    fn island_command_palette_stays_open_after_button_click_and_closes_on_blur() {
        use rune::{App, AppSpec, Env, Key, KeyEvent, Mods};
        use statpulse_core::application_preferences::contract::LayoutDensity;

        let size = (ISLAND_CANVAS_WIDTH, ISLAND_CANVAS_HEIGHT);
        let app = App::new(AppSpec {
            on_key: Some(shell::on_key),
            ..AppSpec::new(
                "StatPulseIsland",
                size,
                || {
                    let mut live = crate::runtime::headless_fixture();
                    live.preferences.layout_density = LayoutDensity::DynamicIsland;
                    let mut state = AppState::new(None, live, true);
                    state.island_expanded = true;
                    state
                },
                view,
            )
        })
        .on_focus(on_focus);
        let mut rt = app.headless_runtime(size, Env::default());
        rt.frame(0.0);

        // 1. Clicking `di-btn-cmd` leaves the pointer over `di-modal-backdrop`; even past the
        // 340ms hover-leave delay, Command Palette and the expanded island must stay open.
        let btn_r = rt.presented("di-btn-cmd").expect("missing di-btn-cmd").0;
        let btn_x = btn_r[0] + btn_r[2] * 0.5;
        let btn_y = btn_r[1] + btn_r[3] * 0.5;
        rt.pointer_move(btn_x, btn_y);
        rt.frame(0.15);
        rt.click("di-btn-cmd");
        rt.frame(0.5);
        assert!(
            rt.state.cmd_palette_open && rt.state.island_expanded,
            "Command Palette opening via button must not trigger hover-leave collapse"
        );

        // 2. Typing still works while Command Palette is open.
        rt.key(KeyEvent {
            key: Key::Text("fans".into()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.cmd_query.text, "fans");

        // 3. Window focus blur (clicking outside StatPulse) closes Command Palette, clears query,
        // and collapses the island.
        rt.window_focus(false);
        rt.frame(1.0 / 60.0);
        assert!(
            !rt.state.cmd_palette_open && !rt.state.island_expanded,
            "focus blur must close Command Palette and collapse"
        );
        assert!(rt.state.cmd_query.text.is_empty());
    }
}
