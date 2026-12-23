pub mod agents;
pub mod apps;
pub mod awake;
pub mod command_palette;
pub mod design;
pub mod devices;
pub mod fans;
pub mod home;
pub mod network;
pub mod ports;
pub mod settings;
mod source_status;
pub mod system;
pub mod volume;

use crate::shell::AppState;
use crate::theme::LookPalette;
use rune::{
    Color, El, Family, LineCap, Shadow, Shape, ShapeGradient, TextStyle, canvas_with, col, el, row,
    text,
};
use rune_motion::motion;

pub const LABEL_SIZE: f32 = 10.0;
pub const CONTROL_LABEL_SIZE: f32 = 11.0;
pub const DETAIL_SIZE: f32 = 12.0;
pub const SECTION_TITLE_SIZE: f32 = 13.0;
pub const TITLE_SIZE: f32 = 15.0;
pub const SPACE_SM: f32 = 4.0;
pub const SPACE_MD: f32 = 8.0;
pub const SPACE_LG: f32 = 12.0;
pub const WORKSPACE_INSET: f32 = 16.0;
pub const CONTROL_HEIGHT: f32 = 24.0;
pub const CONTROL_RADIUS: f32 = 8.0;
const CARD_RADIUS: f32 = 12.0;

pub fn page(key: &'static str) -> El {
    col().key(key).w_full().gap(SPACE_LG)
}

pub fn responsive_grid(key: &'static str, min_tile_width: f32) -> El {
    el().key(key)
        .w_full()
        .auto_fit_columns(min_tile_width)
        .gap(SPACE_MD)
}

pub fn text_style(size: f32, weight: f32, palette: &LookPalette) -> TextStyle {
    let mut style = TextStyle::new(size, weight);
    if palette.mono_font {
        style = style.family(Family::SystemMono);
    }
    style
}

/// Puts a list row under a key naming its item. Rune identifies an element by its key path, so
/// without this a press or focus held across a refresh moves to whatever takes the row's place.
pub fn identified(item: String, row: El) -> El {
    col().key(item).w_full().child(row)
}

pub fn card(key: impl Into<String>, palette: &LookPalette) -> El {
    col()
        .key(key.into())
        .w_full()
        .gap(SPACE_MD)
        .padding(SPACE_LG)
        .radius(CARD_RADIUS)
        .fill(palette.card)
        .gradient(palette.card.brightness(1.06), palette.card)
        .border(1.0, palette.card_border)
        .box_shadow(Shadow {
            x: 0.0,
            y: 2.0,
            blur: 10.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.28),
            inset: false,
        })
}

pub fn section_head(
    key: impl Into<String>,
    title: impl Into<String>,
    right: Option<El>,
    palette: &LookPalette,
) -> El {
    let key_s = key.into();
    let mut r = row()
        .key(key_s.clone())
        .w_full()
        .justify_between()
        .center_y()
        .gap(SPACE_MD)
        .child(
            text(title.into())
                .key(format!("{key_s}-title"))
                .min_w(0.0)
                .shrink()
                .wrap()
                .font(text_style(SECTION_TITLE_SIZE, 700.0, palette))
                .color(palette.text),
        );
    if let Some(accessory) = right {
        r = r.child(accessory);
    }
    r
}

pub fn kv_row(
    key: impl Into<String>,
    label: impl Into<String>,
    value: impl Into<String>,
    value_color: Color,
    palette: &LookPalette,
) -> El {
    let key_s = key.into();
    row()
        .key(key_s.clone())
        .w_full()
        .justify_between()
        .center_y()
        .gap(SPACE_MD)
        .child(
            text(label.into())
                .key(format!("{key_s}-lbl"))
                .min_w(0.0)
                .shrink()
                .wrap()
                .font(text_style(DETAIL_SIZE, 400.0, palette))
                .color(palette.text_secondary),
        )
        .child(
            text(value.into())
                .key(format!("{key_s}-val"))
                .min_w(0.0)
                .shrink()
                .wrap()
                .font(text_style(DETAIL_SIZE, 600.0, palette))
                .color(value_color),
        )
}

pub fn action_chip(
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    accent: Option<Color>,
    palette: &LookPalette,
    on_press: impl Fn(&mut AppState) + 'static,
) -> El {
    let key_s = key.into();
    let label = label.into();
    let tint = accent.unwrap_or(palette.accent);
    let bg = if active {
        tint.alpha(0.18)
    } else {
        palette.surface
    };
    let hover_bg = if active {
        tint.alpha(0.26)
    } else {
        palette.surface.brightness(1.25)
    };
    let border = if active {
        tint.alpha(0.55)
    } else {
        palette.border
    };
    let fg = if active { tint } else { palette.text_tertiary };

    row()
        .key(key_s.clone())
        .role("button")
        .label(label.clone())
        .focusable(true)
        .focus_ring(2.0, 1.0, palette.text)
        .px(SPACE_MD)
        .min_h(CONTROL_HEIGHT)
        .center()
        .radius(if palette.pill_buttons {
            999.0
        } else {
            CONTROL_RADIUS
        })
        .fill(bg)
        .hover(hover_bg)
        .border(1.0, border)
        .motion(motion::SNAPPY)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState| on_press(s))
        .child(
            text(label)
                .key(format!("{key_s}-txt"))
                .font(text_style(CONTROL_LABEL_SIZE, 600.0, palette))
                .color(fg),
        )
}

pub fn progress_bar(
    key: impl Into<String>,
    pct: f32,
    fill_color: Color,
    palette: &LookPalette,
) -> El {
    let key_s = key.into();
    let frac = pct.clamp(0.0, 1.0);
    row()
        .key(key_s.clone())
        .w_full()
        .h(5.0)
        .radius(999.0)
        .clip_rounded(999.0)
        .fill(palette.rail)
        .border(0.5, palette.card_border)
        .child(
            el().key(format!("{key_s}-fill"))
                .h_full()
                .w_frac(frac)
                .radius(999.0)
                .fill(fill_color),
        )
}

pub fn build_sparkline_shape(values: &[f32], accent: Color, w: f32, h: f32) -> Shape {
    let valid: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if values.len() < 2 || w <= 2.0 || h <= 2.0 {
        return Shape::new().line(
            [0.0, h * 0.5],
            [w, h * 0.5],
            1.5,
            LineCap::Round,
            accent.alpha(0.35),
        );
    }

    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for &v in &valid {
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let span = (max_v - min_v).max(1.0);
    let pad_x = 1.5;
    let pad_top = 2.0;
    let pad_bot = 2.0;
    let usable_w = (w - pad_x * 2.0).max(1.0);
    let usable_h = (h - pad_top - pad_bot).max(1.0);
    let points: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            v.is_finite().then(|| {
                let norm = ((v - min_v) / span).clamp(0.0, 1.0);
                let x = pad_x + (i as f32 / (values.len() - 1) as f32) * usable_w;
                [x, pad_top + (1.0 - norm) * usable_h]
            })
        })
        .collect();
    let mut shape = Shape::new();
    for run in points.split(Option::is_none).filter(|run| !run.is_empty()) {
        let pts: Vec<_> = run.iter().copied().flatten().collect();
        let last = pts[pts.len() - 1];
        if pts.len() >= 2 {
            let mut area = pts.clone();
            area.extend([[last[0], h], [pts[0][0], h]]);
            shape = shape
                .fill_gradient(
                    area,
                    ShapeGradient::vertical(accent.alpha(0.28), accent.alpha(0.0)),
                )
                .stroke(pts, 1.5, accent);
        }
        shape = shape.rounded_rect([last[0] - 2.0, last[1] - 2.0, 4.0, 4.0], 2.0, accent);
    }
    shape
}

pub fn mini_sparkline(
    key: impl Into<String>,
    values: &[f32],
    accent: Color,
    palette: &LookPalette,
) -> El {
    let key_s = key.into();
    let tail: Vec<f32> = if values.len() > 28 {
        values[values.len() - 28..].to_vec()
    } else {
        values.to_vec()
    };

    if tail.len() < 2 {
        return row()
            .key(key_s)
            .w_full()
            .h(18.0)
            .items_end()
            .child(el().w_full().h(1.5).radius(1.0).fill(palette.card_border));
    }

    canvas_with(move |[w, h], _scale| build_sparkline_shape(&tail, accent, w, h))
        .key(key_s)
        .w_full()
        .h(18.0)
}

pub fn format_memory_mb(mb: f64) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.0} MB", mb)
    }
}

pub fn format_rate_bps(bps: f64) -> String {
    let abs = bps.max(0.0);
    if abs >= 1_000_000.0 {
        format!("{:.1} MB/s", abs / 1_000_000.0)
    } else if abs >= 1_000.0 {
        format!("{:.0} KB/s", abs / 1_000.0)
    } else {
        format!("{:.0} B/s", abs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparkline_shape_handles_flat_empty_and_series_data() {
        let accent = Color::WHITE;
        let flat = build_sparkline_shape(&[50.0, 50.0, 50.0], accent, 100.0, 18.0);
        assert!(!flat.is_empty());

        let short = build_sparkline_shape(&[50.0], accent, 100.0, 18.0);
        assert!(!short.is_empty());

        let normal = build_sparkline_shape(&[40.0, 48.0, 44.0, 62.0], accent, 100.0, 18.0);
        assert!(normal.ops.len() >= 3);
    }

    #[test]
    fn sparkline_keeps_an_empty_span_between_readings() {
        let gapped = build_sparkline_shape(
            &[10.0, 12.0, f32::NAN, 11.0, 13.0],
            Color::WHITE,
            100.0,
            18.0,
        );
        assert_eq!(gapped.ops.len(), 6, "two independently drawn runs");
        assert!(build_sparkline_shape(&[f32::NAN; 3], Color::WHITE, 100.0, 18.0).is_empty());
    }
}

#[cfg(test)]
mod row_identity_tests {
    use crate::navigation::AppTab;
    use crate::runtime::headless_fixture;
    use crate::shell::{self, AppState};
    use rune::{App, AppSpec, Env, Runtime};

    const SIZE: (f32, f32) = (460.0, 4000.0);

    fn runtime(tab: AppTab) -> Runtime<AppState> {
        fn base() -> AppState {
            AppState::new(None, headless_fixture(), true)
        }
        let init = move || {
            let mut state = base();
            state.active_tab = tab;
            state.show_launch_agents = true;
            state.live.preferences.workspace_roots = vec!["/a".into(), "/b".into()];
            state
        };
        let app = App::new(AppSpec::new("StatPulse", SIZE, base, shell::view)).init(init);
        let mut rt = app.headless_runtime(SIZE, Env::default());
        rt.frame(0.0);
        rt
    }

    #[test]
    fn a_press_held_while_the_list_shifts_does_not_act_on_the_next_item() {
        let mut rt = runtime(AppTab::Settings);
        let (x, y) = rt.find("set-root-0-rm").expect("remove button");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.02);
        rt.update(|s, _| {
            s.live.preferences.workspace_roots.remove(0);
        });
        rt.frame(0.04);
        rt.pointer_up(x, y);
        rt.frame(0.06);
        assert_eq!(rt.state.live.preferences.workspace_roots, ["/b"]);
    }

    #[test]
    fn rows_with_actions_are_identified_by_their_item() {
        let data = headless_fixture();
        let extras = data.extras.as_ref().unwrap();
        let mut expected = vec![(AppTab::Settings, "set-root-row-/a".to_string())];
        expected.extend(
            extras
                .caches
                .iter()
                .map(|c| (AppTab::System, format!("sys-cache-row-{}", c.id))),
        );
        expected.extend(
            extras
                .containers
                .iter()
                .map(|c| (AppTab::System, format!("sys-cont-row-{}", c.id))),
        );
        expected.extend(
            extras
                .launch_agents
                .iter()
                .map(|a| (AppTab::System, format!("sys-la-row-{}", a.plist_path))),
        );
        expected.extend(
            data.policy_settings
                .rules
                .iter()
                .map(|r| (AppTab::Fans, format!("fans-rule-row-{}", r.id))),
        );
        expected.extend(extras.ollama_models.iter().map(|m| {
            (
                AppTab::Agents,
                format!("agents-llm-row-{}-{}", m.runtime, m.id),
            )
        }));
        expected.extend(
            extras
                .worktrees
                .iter()
                .map(|w| (AppTab::Agents, format!("agents-wt-row-{}", w.path))),
        );
        assert!(expected.len() >= 7, "fixture must cover the lists");

        for (tab, key) in expected {
            let rt = runtime(tab);
            assert!(rt.find(&key).is_some(), "{tab:?} has no row keyed {key}");
        }
    }
}

#[cfg(test)]
mod rule_editor_tests {
    use crate::navigation::AppTab;
    use crate::runtime::headless_fixture;
    use crate::shell::{self, AppState};
    use rune::{App, AppSpec, Env};

    #[test]
    fn deleting_the_rule_being_edited_closes_the_editor() {
        const SIZE: (f32, f32) = (460.0, 4000.0);
        fn init() -> AppState {
            let mut state = AppState::new(None, headless_fixture(), true);
            state.active_tab = AppTab::Fans;
            state.rule_editing_id = Some(state.live.policy_settings.rules[0].id.clone());
            state.rule_editor_open = true;
            state
        }
        let app = App::new(AppSpec::new("StatPulse", SIZE, init, shell::view)).init(init);
        let mut rt = app.headless_runtime(SIZE, Env::default());
        rt.frame(0.0);
        rt.click("fans-rule-0-del");
        assert!(!rt.state.rule_editor_open);
        assert!(rt.state.rule_editing_id.is_none());
    }
}

#[cfg(test)]
mod value_display_tests {
    use crate::navigation::AppTab;
    use crate::runtime::headless_fixture;
    use crate::shell::{self, AppState};
    use rune::{App, AppSpec, Env, Runtime};
    use statpulse_core::hardware_telemetry::contract::Availability;

    const SIZE: (f32, f32) = (460.0, 4000.0);

    fn runtime(init: fn() -> AppState) -> Runtime<AppState> {
        let app = App::new(AppSpec::new("StatPulse", SIZE, init, shell::view)).init(init);
        let mut rt = app.headless_runtime(SIZE, Env::default());
        rt.frame(0.0);
        rt
    }

    #[test]
    fn unreported_values_are_not_shown_as_zero() {
        let home = runtime(|| {
            let mut state = AppState::new(None, headless_fixture(), true);
            let snapshot = state.live.telemetry.as_mut().unwrap();
            let Availability::Available { value } = &mut snapshot.fans else {
                panic!("fixture has fans");
            };
            for fan in value {
                fan.max_speed_rpm = None;
            }
            state
        });
        assert!(!home.a11y_json().contains("/ 0 RPM"));

        let system = runtime(|| {
            let mut state = AppState::new(None, headless_fixture(), true);
            state.active_tab = AppTab::System;
            state
                .live
                .extras
                .as_mut()
                .unwrap()
                .ssd_health
                .data_written_tb = None;
            state
        });
        assert!(system.a11y_json().contains("-- TBW"));
    }

    #[test]
    fn lowering_a_50_percent_charge_limit_does_not_raise_it() {
        let mut rt = runtime(|| {
            let mut state = AppState::new(None, headless_fixture(), true);
            state.active_tab = AppTab::Settings;
            state.live.preferences.charge_limit.limit_percent = 50;
            state
        });
        let (x, y) = rt.find("set-cl-dn").expect("lower charge limit button");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        assert_eq!(rt.state.live.preferences.charge_limit.limit_percent, 50);
    }
}
