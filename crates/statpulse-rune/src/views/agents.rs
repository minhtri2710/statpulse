use super::source_status::Status;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{
    DETAIL_SIZE, SPACE_MD, action_chip, card, kv_row, page, section_head, text_style,
};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit};

pub fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// A cost next to the tokens it leaves out because their price is not known.
fn format_cost(usd: Option<f64>, unpriced_tokens: u64) -> String {
    match usd {
        None => "unknown".into(),
        Some(usd) if unpriced_tokens > 0 => format!("≥ ${usd:.2}"),
        Some(usd) => format!("${usd:.2}"),
    }
}

pub fn render(_s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let mut root = page("agents-root");
    let hooks = &data.agent_hooks;

    // 1. Pending Approvals (high priority)
    if !hooks.pending_approvals.is_empty() {
        let mut appr_card = card("agents-approvals-card", palette).child(section_head(
            "agents-approvals-head",
            format!("Pending Approvals ({})", hooks.pending_approvals.len()),
            None,
            palette,
        ));
        for req in &hooks.pending_approvals {
            let id_allow = req.id.clone();
            let id_deny = req.id.clone();
            let id_defer = req.id.clone();
            appr_card = appr_card.child(
                col()
                    .key(format!("appr-{}", req.id))
                    .w_full()
                    .gap(5.0)
                    .padding(8.0)
                    .radius(7.0)
                    .fill(palette.surface)
                    .border(1.0, palette.warn)
                    .child(
                        row()
                            .key(format!("appr-{}-top", req.id))
                            .w_full()
                            .flex_wrap()
                            .gap(4.0)
                            .justify_between()
                            .center_y()
                            .child(
                                text(format!("{} · {}", req.source, req.tool_name))
                                    .key(format!("appr-{}-src", req.id))
                                    .font(text_style(10.5, 700.0, palette))
                                    .color(palette.warn),
                            )
                            .child(
                                row()
                                    .key(format!("appr-{}-acts", req.id))
                                    .gap(4.0)
                                    .child(action_chip(
                                        format!("appr-{}-allow", req.id),
                                        "Allow",
                                        true,
                                        Some(palette.good),
                                        palette,
                                        move |s| s.resolve_agent_approval(&id_allow, "allow"),
                                    ))
                                    .child(action_chip(
                                        format!("appr-{}-defer", req.id),
                                        "Defer",
                                        false,
                                        None,
                                        palette,
                                        move |s| s.resolve_agent_approval(&id_defer, "defer"),
                                    ))
                                    .child(action_chip(
                                        format!("appr-{}-deny", req.id),
                                        "Deny",
                                        false,
                                        Some(palette.bad),
                                        palette,
                                        move |s| s.resolve_agent_approval(&id_deny, "deny"),
                                    )),
                            ),
                    )
                    .child(
                        text(&req.summary)
                            .key(format!("appr-{}-sum", req.id))
                            .font(text_style(10.0, 500.0, palette))
                            .color(palette.text),
                    ),
            );
        }
        root = root.child(appr_card);
    }

    // 2. Hook Bridge Status
    let claude_installed = hooks.claude_hooks_installed;
    let bridge_card = card("agents-bridge-card", palette)
        .child(section_head(
            "agents-bridge-head",
            "Agent Hook Bridge",
            Some(action_chip(
                "agents-claude-hooks",
                if claude_installed {
                    "Remove Claude Hooks"
                } else {
                    "Install Claude Hooks"
                },
                claude_installed,
                Some(palette.accent),
                palette,
                move |s| s.install_claude_hooks(!claude_installed),
            )),
            palette,
        ))
        .child(
            row()
                .key("agents-bridge-srv")
                .w_full()
                .justify_between()
                .items_start()
                .gap(SPACE_MD)
                .child(
                    text("Unix Socket")
                        .key("agents-bridge-srv-lbl")
                        .font(text_style(DETAIL_SIZE, 400.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    text(if hooks.server_running {
                        format!("Listening · {}", hooks.socket_path)
                    } else {
                        "Stopped".into()
                    })
                    .key("agents-bridge-srv-val")
                    .shrink()
                    .wrap_anywhere()
                    .font(text_style(DETAIL_SIZE, 600.0, palette))
                    .color(if hooks.server_running {
                        palette.good
                    } else {
                        palette.text_secondary
                    }),
                ),
        );
    root = root.child(bridge_card);

    let Some(extras) = &data.extras else {
        return root.child(
            card("agents-sessions-card", palette)
                .child(Status::Waiting.render("agents-source-status", palette)),
        );
    };

    // 3. AI Token Usage & Cost
    let usage = &extras.ai_token_usage;
    let mut usage_card = card("agents-usage-card", palette)
        .child(section_head(
            "agents-usage-head",
            "AI Token Usage & Cost",
            usage.latest_model.as_deref().map(|m| {
                el().key("agents-latest-model")
                    .child(Badge::new(m).variant(BadgeVariant::Accent).build(kit))
            }),
            palette,
        ))
        .child(kv_row(
            "agents-usage-windows",
            "1h / 5h / 24h / 7d",
            format!(
                "{} / {} / {} / {}",
                format_tokens(usage.window_1h_tokens),
                format_tokens(usage.window_5h_tokens),
                format_tokens(usage.window_24h_tokens),
                format_tokens(usage.window_7d_tokens)
            ),
            palette.text,
            palette,
        ))
        .child(kv_row(
            "agents-usage-cost",
            "Est. Spend (1h / 24h / 7d)",
            format!(
                "{} / {} / {}",
                format_cost(usage.estimated_cost_usd_1h, usage.unpriced_tokens_1h),
                format_cost(usage.estimated_cost_usd_24h, usage.unpriced_tokens_24h),
                format_cost(usage.estimated_cost_usd_7d, usage.unpriced_tokens_7d)
            ),
            palette.good,
            palette,
        ));
    if usage.unpriced_tokens_7d > 0 {
        usage_card = usage_card.child(kv_row(
            "agents-usage-unpriced",
            "Not in spend: no known price",
            format!(
                "{} / {} / {}",
                format_tokens(usage.unpriced_tokens_1h),
                format_tokens(usage.unpriced_tokens_24h),
                format_tokens(usage.unpriced_tokens_7d)
            ),
            palette.text_secondary,
            palette,
        ));
    }
    for (i, m) in usage.by_model.iter().take(3).enumerate() {
        usage_card = usage_card.child(kv_row(
            format!("agents-model-{i}"),
            &m.model,
            format!(
                "{} · {}",
                format_tokens(m.tokens_24h),
                format_cost(m.cost_usd_24h, m.unpriced_tokens_24h)
            ),
            palette.text_secondary,
            palette,
        ));
    }
    root = root.child(usage_card);

    // 4. Active Agent Sessions
    let mut sessions_card = card("agents-sessions-card", palette).child(section_head(
        "agents-sessions-head",
        format!("Active Agent Sessions ({})", extras.agents.len()),
        None,
        palette,
    ));
    let status = Status::sampled(
        extras.agent_sample,
        "Could not inspect running processes for AI coding agents.",
    );
    let has_status = status.is_some();
    if let Some(status) = status {
        sessions_card = sessions_card.child(status.render("agents-source-status", palette));
    }
    if extras.agents.is_empty() && !has_status {
        sessions_card = sessions_card.child(
            text("No running AI coding agents detected")
                .key("agents-sessions-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (i, ag) in extras.agents.iter().enumerate() {
            let branch = ag.git_branch.as_deref().unwrap_or("—");
            let tool = ag.last_tool.as_deref().unwrap_or("—");
            sessions_card = sessions_card.child(
                col()
                    .key(format!("agents-sess-{i}-{}", ag.primary_pid))
                    .w_full()
                    .gap(2.0)
                    .padding(7.0)
                    .radius(7.0)
                    .fill(palette.surface)
                    .border(1.0, palette.card_border)
                    .child(
                        row()
                            .key(format!("agents-sess-{i}-top"))
                            .w_full()
                            .justify_between()
                            .center_y()
                            .child(
                                text(format!("{} · PID {}", ag.agent_name, ag.primary_pid))
                                    .key(format!("agents-sess-{i}-name"))
                                    .font(text_style(10.5, 600.0, palette))
                                    .color(palette.text),
                            )
                            .child(
                                el().key(format!("agents-sess-{i}-st")).child(
                                    Badge::new(&ag.status)
                                        .variant(if ag.status == "working" {
                                            BadgeVariant::Accent
                                        } else {
                                            BadgeVariant::Neutral
                                        })
                                        .build(kit),
                                ),
                            ),
                    )
                    .child(
                        text(format!(
                            "{:.1}% CPU · {:.0} MB · {branch} · tool {tool}",
                            ag.cpu_percent, ag.memory_mb
                        ))
                        .key(format!("agents-sess-{i}-meta"))
                        .font(text_style(9.5, 400.0, palette))
                        .color(palette.text_secondary),
                    ),
            );
        }
    }
    root = root.child(sessions_card);

    // 5. Local LLMs
    let mut llm_card = card("agents-llm-card", palette).child(section_head(
        "agents-llm-head",
        format!("Local LLMs ({})", extras.ollama_models.len()),
        None,
        palette,
    ));
    if extras.ollama_models.is_empty() {
        llm_card = llm_card.child(
            text("No loaded Ollama / llama.cpp / LM Studio models")
                .key("agents-llm-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (i, m) in extras.ollama_models.iter().enumerate() {
            let id_bench = m.id.clone();
            let name_bench = m.name.clone();
            let rt_bench = m.runtime.clone();
            let id_stop = m.id.clone();
            let name_stop = m.name.clone();
            let rt_stop = m.runtime.clone();
            let is_ollama = m.runtime.eq_ignore_ascii_case("Ollama");
            llm_card = llm_card.child(
                row()
                    .key(format!("agents-llm-{i}"))
                    .w_full()
                    .flex_wrap()
                    .gap(4.0)
                    .justify_between()
                    .center_y()
                    .padding(7.0)
                    .radius(7.0)
                    .fill(palette.surface)
                    .child(
                        col()
                            .key(format!("agents-llm-{i}-meta"))
                            .gap(1.0)
                            .child(
                                text(format!("{} ({})", m.name, m.runtime))
                                    .key(format!("agents-llm-{i}-name"))
                                    .font(text_style(10.5, 600.0, palette))
                                    .color(palette.text),
                            )
                            .child(
                                text(format!("{:.1} GB · {}", m.size_gb, m.processor))
                                    .key(format!("agents-llm-{i}-sub"))
                                    .font(text_style(9.5, 400.0, palette))
                                    .color(palette.text_secondary),
                            ),
                    )
                    .child(
                        row()
                            .key(format!("agents-llm-acts-{}-{}", m.runtime, m.id))
                            .gap(4.0)
                            .child(action_chip(
                                format!("agents-llm-{i}-bench"),
                                if data.llm_benchmark_running {
                                    "..."
                                } else {
                                    "Bench"
                                },
                                data.llm_benchmark_running,
                                Some(palette.accent),
                                palette,
                                move |s| s.benchmark_local_llm(&id_bench, &name_bench, &rt_bench),
                            ))
                            .child(action_chip(
                                format!("agents-llm-{i}-stop"),
                                if is_ollama { "Unload" } else { "Stop" },
                                false,
                                Some(palette.bad),
                                palette,
                                move |s| {
                                    if is_ollama {
                                        s.unload_ollama_model(&name_stop);
                                    } else {
                                        s.stop_local_llm(&id_stop, &name_stop, &rt_stop);
                                    }
                                },
                            )),
                    ),
            );
        }
    }
    if let Some(bench) = &data.llm_benchmark {
        llm_card = llm_card.child(kv_row(
            "agents-llm-bench-res",
            format!("Benchmark · {}", bench.model),
            format!(
                "{:.1} tok/s ({} tok in {} ms)",
                bench.tokens_per_sec, bench.tokens, bench.elapsed_ms
            ),
            palette.good,
            palette,
        ));
    }
    root = root.child(llm_card);

    // 6. Git Worktrees
    if !extras.worktrees.is_empty() {
        let mut wt_card = card("agents-wt-card", palette).child(section_head(
            "agents-wt-head",
            format!("Git Worktrees ({})", extras.worktrees.len()),
            None,
            palette,
        ));
        for (i, w) in extras.worktrees.iter().take(8).enumerate() {
            let p_open = w.path.clone();
            let p_finder = w.path.clone();
            wt_card = wt_card.child(
                row()
                    .key(format!("agents-wt-row-{}", w.path))
                    .w_full()
                    .justify_between()
                    .center_y()
                    .padding(6.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        col()
                            .key(format!("agents-wt-{i}-meta"))
                            .gap(1.0)
                            .child(
                                text(format!("{} @ {}", w.repo_name, w.branch))
                                    .key(format!("agents-wt-{i}-name"))
                                    .font(text_style(10.0, 600.0, palette))
                                    .color(if w.dirty { palette.warn } else { palette.text }),
                            )
                            .child(
                                text(format!(
                                    "{} · {}",
                                    w.head_short,
                                    if w.dirty { "dirty" } else { "clean" }
                                ))
                                .key(format!("agents-wt-{i}-sub"))
                                .font(text_style(9.5, 400.0, palette))
                                .color(palette.text_secondary),
                            ),
                    )
                    .child(
                        row()
                            .key(format!("agents-wt-{i}-acts"))
                            .gap(4.0)
                            .child(action_chip(
                                format!("agents-wt-{i}-ed"),
                                "Editor",
                                false,
                                None,
                                palette,
                                move |s| s.open_in_editor(&p_open),
                            ))
                            .child(action_chip(
                                format!("agents-wt-{i}-fd"),
                                "Finder",
                                false,
                                None,
                                palette,
                                move |s| s.reveal_in_finder(&p_finder),
                            )),
                    ),
            );
        }
        root = root.child(wt_card);
    }

    // 7. User Scripts
    if !data.user_scripts.is_empty() {
        let mut sc_card = card("agents-scripts-card", palette).child(section_head(
            "agents-scripts-head",
            format!("User Scripts ({})", data.user_scripts.len()),
            None,
            palette,
        ));
        for sc in &data.user_scripts {
            let sid = sc.id.clone();
            sc_card = sc_card.child(
                row()
                    .key(format!("agents-sc-{}", sc.id))
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text(&sc.title)
                            .key(format!("agents-sc-{}-title", sc.id))
                            .font(text_style(10.0, 500.0, palette))
                            .color(palette.text),
                    )
                    .child(action_chip(
                        format!("agents-sc-{}-run", sc.id),
                        "Run",
                        false,
                        Some(palette.accent),
                        palette,
                        move |s| s.run_user_script(&sid),
                    )),
            );
        }
        root = root.child(sc_card);
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_token_counts() {
        assert_eq!(format_tokens(450), "450");
        assert_eq!(format_tokens(12_400), "12.4k");
        assert_eq!(format_tokens(2_410_000), "2.41M");
    }

    #[test]
    fn an_unknown_cost_is_not_shown_as_zero_or_as_the_whole() {
        assert_eq!(format_cost(Some(0.0), 0), "$0.00");
        assert_eq!(format_cost(Some(1.2), 0), "$1.20");
        assert_eq!(format_cost(Some(1.2), 500), "≥ $1.20");
        assert_eq!(format_cost(None, 500), "unknown");
    }
}
