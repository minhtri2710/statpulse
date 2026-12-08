use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{action_chip, card, page, section_head, text_style};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, ControlSize, Kit, Switch};

pub fn format_remaining_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

pub fn render(_s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let awake = &data.awake;
    let rules = awake.rules;

    let status_text = if awake.keep_awake_active {
        if let Some(rem) = awake.remaining_seconds {
            format!("Active · {}", format_remaining_duration(rem))
        } else if let Some(reason) = &awake.auto_rule_reason {
            format!("Active · Auto ({reason})")
        } else {
            "Active · Indefinite".into()
        }
    } else {
        "Inactive · Normal Sleep".into()
    };

    // 1. Keep-Awake Timer & Presets
    let presets_card = card("awake-main-card", palette)
        .child(section_head(
            "awake-main-head",
            "Keep Awake",
            Some(
                el().key("awake-status-badge").child(
                    Badge::new(status_text)
                        .variant(if awake.keep_awake_active {
                            BadgeVariant::Success
                        } else {
                            BadgeVariant::Neutral
                        })
                        .build(kit),
                ),
            ),
            palette,
        ))
        .child(
            row()
                .key("awake-presets-1")
                .w_full()
                .flex_wrap()
                .gap(5.0)
                .child(action_chip(
                    "awake-15m",
                    "15m",
                    awake.duration_seconds == Some(900),
                    None,
                    palette,
                    |s| s.set_keep_awake(true, Some(900)),
                ))
                .child(action_chip(
                    "awake-30m",
                    "30m",
                    awake.duration_seconds == Some(1800),
                    None,
                    palette,
                    |s| s.set_keep_awake(true, Some(1800)),
                ))
                .child(action_chip(
                    "awake-1h",
                    "1h",
                    awake.duration_seconds == Some(3600),
                    None,
                    palette,
                    |s| s.set_keep_awake(true, Some(3600)),
                ))
                .child(action_chip(
                    "awake-2h",
                    "2h",
                    awake.duration_seconds == Some(7200),
                    None,
                    palette,
                    |s| s.set_keep_awake(true, Some(7200)),
                ))
                .child(action_chip(
                    "awake-indef",
                    "Indefinite",
                    awake.is_indefinite(),
                    Some(palette.accent),
                    palette,
                    |s| s.set_keep_awake(true, None),
                ))
                .child(action_chip(
                    "awake-stop",
                    "Stop",
                    !awake.keep_awake_active,
                    Some(palette.bad),
                    palette,
                    |s| s.set_keep_awake(false, None),
                )),
        );

    // 2. Automatic Keep-Awake Rules
    let rules_card = card("awake-rules-card", palette)
        .child(section_head(
            "awake-rules-head",
            "Automatic Rules",
            None,
            palette,
        ))
        .child(
            row()
                .key("awake-rule-ac-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Stay awake while on AC power")
                        .key("awake-rule-ac-lbl")
                        .font(text_style(10.5, 500.0, palette))
                        .color(palette.text),
                )
                .child(
                    el().key("awake-rule-ac-sw").child(
                        Switch::new(rules.while_on_ac)
                            .label("While on AC")
                            .hide_label()
                            .control_size(ControlSize::Mini)
                            .on_toggle(|s: &mut AppState| s.toggle_keep_awake_rule("awake_rule_ac"))
                            .build(kit),
                    ),
                ),
        )
        .child(
            row()
                .key("awake-rule-ports-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Stay awake while dev ports active")
                        .key("awake-rule-ports-lbl")
                        .font(text_style(10.5, 500.0, palette))
                        .color(palette.text),
                )
                .child(
                    el().key("awake-rule-ports-sw").child(
                        Switch::new(rules.while_ports_active)
                            .label("While dev ports active")
                            .hide_label()
                            .control_size(ControlSize::Mini)
                            .on_toggle(|s: &mut AppState| {
                                s.toggle_keep_awake_rule("awake_rule_ports")
                            })
                            .build(kit),
                    ),
                ),
        )
        .child(
            row()
                .key("awake-rule-ai-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Stay awake while AI agents running")
                        .key("awake-rule-ai-lbl")
                        .font(text_style(10.5, 500.0, palette))
                        .color(palette.text),
                )
                .child(
                    el().key("awake-rule-ai-sw").child(
                        Switch::new(rules.while_ai_agents_active)
                            .label("While AI agents running")
                            .hide_label()
                            .control_size(ControlSize::Mini)
                            .on_toggle(|s: &mut AppState| s.toggle_keep_awake_rule("awake_rule_ai"))
                            .build(kit),
                    ),
                ),
        );

    // 3. macOS Sleep Assertions
    let mut assertions_card = card("awake-assertions-card", palette).child(section_head(
        "awake-assertions-head",
        format!("macOS Sleep Assertions ({})", awake.assertions.len()),
        None,
        palette,
    ));
    if awake.assertions.is_empty() {
        assertions_card = assertions_card.child(
            text("No active system sleep-preventing assertions")
                .key("awake-assertions-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (i, a) in awake.assertions.iter().take(12).enumerate() {
            assertions_card = assertions_card.child(
                col()
                    .key(format!("awake-assert-{i}-{}", a.pid))
                    .w_full()
                    .gap(2.0)
                    .padding(7.0)
                    .radius(7.0)
                    .fill(palette.surface)
                    .border(1.0, palette.card_border)
                    .child(
                        row()
                            .key(format!("awake-assert-{i}-top"))
                            .w_full()
                            .flex_wrap()
                            .gap(4.0)
                            .justify_between()
                            .center_y()
                            .child(
                                text(format!("{} (PID {})", a.process_name, a.pid))
                                    .key(format!("awake-assert-{i}-proc"))
                                    .font(text_style(10.5, 600.0, palette))
                                    .color(palette.text),
                            )
                            .child(
                                el().key(format!("awake-assert-{i}-type")).child(
                                    Badge::new(&a.assertion_type)
                                        .variant(BadgeVariant::Neutral)
                                        .build(kit),
                                ),
                            ),
                    )
                    .child(
                        text(&a.reason)
                            .key(format!("awake-assert-{i}-reason"))
                            .wrap()
                            .font(text_style(9.5, 400.0, palette))
                            .color(palette.text_secondary),
                    ),
            );
        }
    }

    let focus_card = card("awake-focus-card", palette)
        .child(section_head(
            "awake-focus-head",
            "Focus Timer",
            Some(
                el().key("awake-focus-badge").child(
                    Badge::new(if data.focus_remaining_secs > 0 {
                        format!(
                            "Active · {}:{:02}",
                            data.focus_remaining_secs / 60,
                            data.focus_remaining_secs % 60
                        )
                    } else {
                        "Idle".into()
                    })
                    .variant(if data.focus_remaining_secs > 0 {
                        BadgeVariant::Accent
                    } else {
                        BadgeVariant::Neutral
                    })
                    .build(kit),
                ),
            ),
            palette,
        ))
        .child(
            row()
                .key("awake-focus-presets")
                .w_full()
                .flex_wrap()
                .gap(5.0)
                .child(action_chip(
                    "focus-25m",
                    "25m Deep",
                    false,
                    Some(palette.accent),
                    palette,
                    |s| s.start_focus_timer(25),
                ))
                .child(action_chip(
                    "focus-45m",
                    "45m Sprint",
                    false,
                    None,
                    palette,
                    |s| s.start_focus_timer(45),
                ))
                .child(action_chip(
                    "focus-60m",
                    "60m Flow",
                    false,
                    None,
                    palette,
                    |s| s.start_focus_timer(60),
                ))
                .child(action_chip(
                    "focus-stop",
                    "Stop",
                    false,
                    Some(palette.bad),
                    palette,
                    |s| s.stop_focus_timer(),
                )),
        );

    page("awake-root")
        .child(presets_card)
        .child(focus_card)
        .child(rules_card)
        .child(assertions_card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_awake_countdowns() {
        assert_eq!(format_remaining_duration(45), "45s");
        assert_eq!(format_remaining_duration(125), "2m 05s");
        assert_eq!(format_remaining_duration(3665), "1h 01m 05s");
    }
}
