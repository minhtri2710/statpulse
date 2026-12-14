use crate::navigation::AppTab;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{DETAIL_SIZE, LABEL_SIZE, action_chip, card, section_head, text_style};
use crate::workspace;
use rune::{El, Key, Shadow, TextEdit, col, row, text};
use rune_kit::{Kit, TextInput};
use rune_motion::motion;
use statpulse_core::application_preferences::contract::{
    ApplicationPreferenceChange, LayoutDensity, PopoverLook,
};
use statpulse_core::thermal_policy::contract::ThermalPolicyMode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    Tab(AppTab),
    Thermal(ThermalPolicyMode),
    DustBlast,
    Awake1h,
    AwakeStop,
    FlushDns,
    PurgeRam,
    CleanOrphans,
    Look(PopoverLook),
    Workspace(LayoutDensity),
    Refresh,
    CheckUpdate,
    ToggleHealthReport,
    ExportCsv,
    StartFocus(u32),
    StopFocus,
    ExportProfile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteCommand {
    pub id: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub action: PaletteAction,
}

pub fn all_commands() -> Vec<PaletteCommand> {
    vec![
        PaletteCommand {
            id: "tab-home",
            category: "Navigate",
            label: "Overview / Home",
            action: PaletteAction::Tab(AppTab::Home),
        },
        PaletteCommand {
            id: "tab-fans",
            category: "Navigate",
            label: "Fans & Thermal Curves",
            action: PaletteAction::Tab(AppTab::Fans),
        },
        PaletteCommand {
            id: "tab-system",
            category: "Navigate",
            label: "System, Storage & Caches",
            action: PaletteAction::Tab(AppTab::System),
        },
        PaletteCommand {
            id: "tab-apps",
            category: "Navigate",
            label: "Apps & Process Inspector",
            action: PaletteAction::Tab(AppTab::Apps),
        },
        PaletteCommand {
            id: "tab-network",
            category: "Navigate",
            label: "Network, Wi-Fi & Tunnels",
            action: PaletteAction::Tab(AppTab::Network),
        },
        PaletteCommand {
            id: "tab-ports",
            category: "Navigate",
            label: "Listening Ports & Probes",
            action: PaletteAction::Tab(AppTab::Ports),
        },
        PaletteCommand {
            id: "tab-devices",
            category: "Navigate",
            label: "Devices, Battery & USB",
            action: PaletteAction::Tab(AppTab::Devices),
        },
        PaletteCommand {
            id: "tab-volume",
            category: "Navigate",
            label: "Volume, Mixer & Now Playing",
            action: PaletteAction::Tab(AppTab::Volume),
        },
        PaletteCommand {
            id: "tab-agents",
            category: "Navigate",
            label: "AI Agents, Hooks & LLMs",
            action: PaletteAction::Tab(AppTab::Agents),
        },
        PaletteCommand {
            id: "tab-awake",
            category: "Navigate",
            label: "Keep Awake & Sleep Assertions",
            action: PaletteAction::Tab(AppTab::Awake),
        },
        PaletteCommand {
            id: "tab-design",
            category: "Navigate",
            label: "Design Studio (18 Looks)",
            action: PaletteAction::Tab(AppTab::Design),
        },
        PaletteCommand {
            id: "tab-settings",
            category: "Navigate",
            label: "Settings & Preferences",
            action: PaletteAction::Tab(AppTab::Settings),
        },
        PaletteCommand {
            id: "th-auto",
            category: "Thermal",
            label: "Thermal Policy: System Auto",
            action: PaletteAction::Thermal(ThermalPolicyMode::SystemAuto),
        },
        PaletteCommand {
            id: "th-quiet",
            category: "Thermal",
            label: "Thermal Policy: Quiet",
            action: PaletteAction::Thermal(ThermalPolicyMode::Quiet),
        },
        PaletteCommand {
            id: "th-perf",
            category: "Thermal",
            label: "Thermal Policy: Performance",
            action: PaletteAction::Thermal(ThermalPolicyMode::Performance),
        },
        PaletteCommand {
            id: "th-blast",
            category: "Thermal",
            label: "Run 15s Fan Dust Blast",
            action: PaletteAction::DustBlast,
        },
        PaletteCommand {
            id: "diag-health",
            category: "Diagnose",
            label: "Health Report: Why is my Mac acting like this?",
            action: PaletteAction::ToggleHealthReport,
        },
        PaletteCommand {
            id: "diag-csv",
            category: "Export",
            label: "Export Telemetry Window as CSV",
            action: PaletteAction::ExportCsv,
        },
        PaletteCommand {
            id: "diag-prof",
            category: "Export",
            label: "Export Profile JSON to Desktop",
            action: PaletteAction::ExportProfile,
        },
        PaletteCommand {
            id: "focus-25",
            category: "Focus",
            label: "Start 25m Focus Timer",
            action: PaletteAction::StartFocus(25),
        },
        PaletteCommand {
            id: "focus-stop",
            category: "Focus",
            label: "Stop Focus Timer",
            action: PaletteAction::StopFocus,
        },
        PaletteCommand {
            id: "aw-1h",
            category: "Power",
            label: "Keep Awake for 1 Hour",
            action: PaletteAction::Awake1h,
        },
        PaletteCommand {
            id: "aw-stop",
            category: "Power",
            label: "Stop Keep Awake",
            action: PaletteAction::AwakeStop,
        },
        PaletteCommand {
            id: "sys-dns",
            category: "System",
            label: "Flush macOS DNS Cache",
            action: PaletteAction::FlushDns,
        },
        PaletteCommand {
            id: "sys-ram",
            category: "System",
            label: "Purge Inactive RAM",
            action: PaletteAction::PurgeRam,
        },
        PaletteCommand {
            id: "sys-orphans",
            category: "System",
            label: "Clean Orphaned Dev Servers",
            action: PaletteAction::CleanOrphans,
        },
        PaletteCommand {
            id: "look-glass",
            category: "Look",
            label: "Switch Look: Liquid Glass",
            action: PaletteAction::Look(PopoverLook::LiquidGlass),
        },
        PaletteCommand {
            id: "look-cat",
            category: "Look",
            label: "Switch Look: Catppuccin Mocha",
            action: PaletteAction::Look(PopoverLook::Catppuccin),
        },
        PaletteCommand {
            id: "look-tokyo",
            category: "Look",
            label: "Switch Look: Tokyo Night",
            action: PaletteAction::Look(PopoverLook::TokyoNight),
        },
        PaletteCommand {
            id: "act-refresh",
            category: "App",
            label: "Refresh Telemetry Snapshot",
            action: PaletteAction::Refresh,
        },
        PaletteCommand {
            id: "act-update",
            category: "App",
            label: "Check for StatPulse Updates",
            action: PaletteAction::CheckUpdate,
        },
    ]
    .into_iter()
    .chain(workspace::MODES.iter().map(|mode| PaletteCommand {
        id: mode.id,
        category: workspace::TITLE,
        label: mode.label,
        action: PaletteAction::Workspace(mode.density),
    }))
    .collect()
}

pub fn filter_commands(query: &str) -> Vec<PaletteCommand> {
    let q = query.trim().to_ascii_lowercase();
    all_commands()
        .into_iter()
        .filter(|c| {
            q.is_empty()
                || c.label.to_ascii_lowercase().contains(&q)
                || c.category.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

fn visible_matches(query: &str) -> Vec<PaletteCommand> {
    filter_commands(query).into_iter().take(8).collect()
}

pub fn close(s: &mut AppState) {
    s.cmd_palette_open = false;
    s.cmd_selected_idx = 0;
    s.cmd_query = TextEdit::default();
}

fn on_key(s: &mut AppState, key: &Key) -> bool {
    let matches = visible_matches(&s.cmd_query.text);
    match key {
        Key::Down if !matches.is_empty() => {
            s.cmd_selected_idx = (s.cmd_selected_idx + 1) % matches.len();
        }
        Key::Up if !matches.is_empty() => {
            s.cmd_selected_idx = if s.cmd_selected_idx == 0 {
                matches.len() - 1
            } else {
                s.cmd_selected_idx - 1
            };
        }
        Key::Enter => {
            let idx = s.cmd_selected_idx.min(matches.len().saturating_sub(1));
            if let Some(cmd) = matches.into_iter().nth(idx) {
                run_action(s, cmd.action);
            }
        }
        Key::Down | Key::Up => {}
        _ => return false,
    }
    true
}

fn run_action(s: &mut AppState, action: PaletteAction) {
    match action {
        PaletteAction::Tab(tab) => s.set_tab(tab),
        PaletteAction::Thermal(mode) => s.select_thermal_mode(mode),
        PaletteAction::DustBlast => s.start_dust_blast(),
        PaletteAction::Awake1h => s.set_keep_awake(true, Some(3600)),
        PaletteAction::AwakeStop => s.set_keep_awake(false, None),
        PaletteAction::FlushDns => s.run_maintenance("maint_flush_dns"),
        PaletteAction::PurgeRam => s.run_maintenance("maint_purge_ram"),
        PaletteAction::CleanOrphans => s.cleanup_orphaned_dev_servers(),
        PaletteAction::Look(value) => {
            s.apply_preference(ApplicationPreferenceChange::SetPopoverLook { value });
        }
        PaletteAction::Workspace(value) => s.select_workspace_mode(value),
        PaletteAction::Refresh => s.trigger_refresh(),
        PaletteAction::CheckUpdate => s.check_for_update(),
        PaletteAction::ToggleHealthReport => {
            s.set_tab(AppTab::Home);
            s.show_health_report = true;
        }
        PaletteAction::ExportCsv => s.export_history_csv(),
        PaletteAction::StartFocus(mins) => s.start_focus_timer(mins),
        PaletteAction::StopFocus => s.stop_focus_timer(),
        PaletteAction::ExportProfile => s.export_profile_json(),
    }
    close(s);
}

pub fn render(s: &AppState, _data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let all_hits = filter_commands(&s.cmd_query.text);
    let total_hits = all_hits.len();
    let shown: Vec<PaletteCommand> = all_hits.into_iter().take(8).collect();
    let sel_idx = if shown.is_empty() {
        0
    } else {
        s.cmd_selected_idx.min(shown.len() - 1)
    };

    let mut box_card = card("cmd-palette-card", palette)
        .fill(palette.bg.alpha(0.98))
        .gradient(palette.bg.brightness(1.08), palette.bg.alpha(0.98))
        .border(1.5, palette.accent)
        .box_shadow(Shadow {
            x: 0.0,
            y: 14.0,
            blur: 32.0,
            spread: 0.0,
            color: rune::Color::BLACK.alpha(0.60),
            inset: false,
        })
        .on_press(|_: &mut AppState| {})
        .modal(true, close)
        .on_key_preview(|s: &mut AppState, ev, _| on_key(s, &ev.key))
        .child(section_head(
            "cmd-palette-head",
            format!("Command Palette ({total_hits})"),
            Some(
                action_chip("cmd-close", "Esc", false, None, palette, close)
                    .label("Close Command Palette")
                    .focusable(false),
            ),
            palette,
        ))
        .child(
            TextInput::new(&s.cmd_query)
                .autofocus()
                .label("Command palette query")
                .placeholder("Jump to tab, preset, look, or action...")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.cmd_query)
                .on_change(|s: &mut AppState, _| s.cmd_selected_idx = 0)
                .build(kit),
        );

    let mut list = col().key("cmd-palette-list").w_full().gap(4.0);
    if shown.is_empty() {
        list = list.child(
            text("No matching commands")
                .key("cmd-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (i, cmd) in shown.into_iter().enumerate() {
            let action = cmd.action;
            let selected = i == sel_idx;
            list = list.child(
                row()
                    .key(format!("cmd-item-{}", cmd.id))
                    .label(format!("{}: {}", cmd.category, cmd.label))
                    .w_full()
                    .justify_between()
                    .center_y()
                    .px(8.0)
                    .py(5.5)
                    .radius(6.0)
                    .fill(if selected {
                        palette.accent.alpha(0.22)
                    } else {
                        palette.surface
                    })
                    .hover(palette.accent.alpha(0.18))
                    .border(
                        1.0,
                        if selected {
                            palette.accent
                        } else {
                            palette.card_border
                        },
                    )
                    .motion(motion::SNAPPY)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut AppState| run_action(s, action.clone()))
                    .child(
                        text(cmd.label)
                            .key(format!("cmd-item-{}-lbl", cmd.id))
                            .font(text_style(
                                DETAIL_SIZE,
                                if selected { 600.0 } else { 500.0 },
                                palette,
                            ))
                            .color(palette.text),
                    )
                    .child(
                        row()
                            .key(format!("cmd-item-{}-right", cmd.id))
                            .gap(5.0)
                            .center_y()
                            .child(
                                text(cmd.category)
                                    .key(format!("cmd-item-{}-cat", cmd.id))
                                    .font(text_style(LABEL_SIZE, 600.0, palette))
                                    .color(palette.accent),
                            )
                            .child(
                                text(if selected { "↵" } else { "" })
                                    .key(format!("cmd-item-{}-ret", cmd.id))
                                    .font(text_style(LABEL_SIZE, 700.0, palette))
                                    .color(palette.text_secondary),
                            ),
                    ),
            );
        }
    }
    box_card = box_card.child(list);
    if total_hits > 8 {
        box_card = box_card.child(
            text(format!("Showing 8 of {total_hits} · Type to filter"))
                .key("cmd-more-hint")
                .font(text_style(LABEL_SIZE, 500.0, palette))
                .color(palette.text_tertiary),
        );
    }
    box_card
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::headless_fixture;
    use crate::shell;
    use rune::{App, AppSpec, Env, KeyEvent, Mods};
    use statpulse_core::application_preferences::contract::LayoutDensity;

    #[test]
    fn filters_commands_by_query_and_category() {
        assert!(all_commands().len() >= 25);
        let fan_hits = filter_commands("thermal");
        assert!(fan_hits.len() >= 3);
        let port_hits = filter_commands("ports");
        assert!(port_hits.iter().any(|c| c.id == "tab-ports"));
        assert!(filter_commands("nonexistent_xyz").is_empty());
        assert!(visible_matches("").len() <= 8);
    }

    #[test]
    fn keyboard_open_focuses_search_and_enter_runs_the_match() {
        for island_expanded in [false, true] {
            let size = (460.0, 720.0);
            let app = App::new(AppSpec {
                on_key: Some(shell::on_key),
                ..AppSpec::new(
                    "StatPulse",
                    size,
                    || AppState::new(None, headless_fixture(), true),
                    shell::view,
                )
            })
            .init(move || {
                let mut state = AppState::new(None, headless_fixture(), true);
                state.island_expanded = island_expanded;
                if island_expanded {
                    state.live.preferences.layout_density = LayoutDensity::DynamicIsland;
                }
                state
            });
            let mut rt = app.headless_runtime(size, Env::default());
            rt.frame(0.0);

            let press = |rt: &mut rune::Runtime<AppState>, key, mods| {
                rt.key(KeyEvent { key, mods });
                rt.frame(1.0 / 60.0);
            };
            let cmd = Mods {
                cmd: true,
                ..Mods::default()
            };
            let plain = Mods::default();
            press(&mut rt, Key::Command('k'), cmd);
            assert!(rt.state.cmd_palette_open);

            press(&mut rt, Key::Down, plain);
            assert_eq!(rt.state.cmd_selected_idx, 1);
            press(&mut rt, Key::Enter, plain);
            assert_eq!(rt.state.active_tab, AppTab::Fans);
            assert!(!rt.state.cmd_palette_open);

            press(&mut rt, Key::Command('k'), cmd);
            press(&mut rt, Key::Down, plain);
            press(&mut rt, Key::Text("volume".into()), plain);
            assert_eq!(rt.state.cmd_query.text, "volume");
            assert_eq!(rt.state.cmd_selected_idx, 0);

            press(&mut rt, Key::Enter, plain);
            assert_eq!(rt.state.active_tab, AppTab::Volume);
            assert!(!rt.state.cmd_palette_open);
        }
    }

    #[test]
    fn palette_uses_the_shared_workspace_options_and_can_leave_island() {
        let modes = filter_commands(workspace::TITLE);
        assert_eq!(modes.len(), workspace::MODES.len());
        let mut state = AppState::new(None, headless_fixture(), true);
        for (cmd, mode) in modes.into_iter().zip(workspace::MODES) {
            assert_eq!(cmd.label, mode.label);
            state.live.preferences.layout_density = LayoutDensity::DynamicIsland;
            state.island_expanded = true;
            state.window_visible = false;
            run_action(&mut state, cmd.action);
            assert_eq!(state.live.preferences.layout_density, mode.density);
            if mode.density != LayoutDensity::DynamicIsland {
                assert!(!state.island_expanded && state.window_visible);
            }
        }
    }
}
