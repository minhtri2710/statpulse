use super::source_status::Status;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{
    DETAIL_SIZE, SPACE_SM, action_chip, card, format_memory_mb, format_rate_bps, kv_row, page,
    section_head, text_style,
};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit, TextInput};
use statpulse_core::hardware_telemetry::contract::ProcessReading;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppsSort {
    #[default]
    Cpu,
    Memory,
    Energy,
}

impl AppsSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU%",
            Self::Memory => "RAM",
            Self::Energy => "Energy",
        }
    }
}

pub fn filter_and_sort_processes<'a>(
    processes: &'a [ProcessReading],
    query: &str,
    sort: AppsSort,
) -> Vec<&'a ProcessReading> {
    let q = query.trim().to_ascii_lowercase();
    let mut items: Vec<&ProcessReading> = processes
        .iter()
        .filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
        .collect();

    items.sort_by(|a, b| match sort {
        AppsSort::Cpu => b.cpu_percent.total_cmp(&a.cpu_percent),
        AppsSort::Memory => {
            let am = a.phys_footprint_mb.unwrap_or(a.memory_mb);
            let bm = b.phys_footprint_mb.unwrap_or(b.memory_mb);
            bm.total_cmp(&am)
        }
        AppsSort::Energy => b
            .energy_mw
            .unwrap_or(0.0)
            .total_cmp(&a.energy_mw.unwrap_or(0.0)),
    });
    items
}

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let processes = filter_and_sort_processes(data.processes(), &s.apps_search.text, s.apps_sort);
    let orphaned = data
        .extras
        .as_ref()
        .map(|e| e.orphaned_servers.as_slice())
        .unwrap_or(&[]);

    // 1. Search + Sort controls
    let controls_card = card("apps-controls-card", palette)
        .child(section_head(
            "apps-head",
            format!("Processes ({} matched)", processes.len()),
            Some(
                row()
                    .key("apps-sort-chips")
                    .gap(4.0)
                    .child(action_chip(
                        "apps-sort-cpu",
                        AppsSort::Cpu.label(),
                        s.apps_sort == AppsSort::Cpu,
                        None,
                        palette,
                        |s| s.apps_sort = AppsSort::Cpu,
                    ))
                    .child(action_chip(
                        "apps-sort-mem",
                        AppsSort::Memory.label(),
                        s.apps_sort == AppsSort::Memory,
                        None,
                        palette,
                        |s| s.apps_sort = AppsSort::Memory,
                    ))
                    .child(action_chip(
                        "apps-sort-energy",
                        AppsSort::Energy.label(),
                        s.apps_sort == AppsSort::Energy,
                        None,
                        palette,
                        |s| s.apps_sort = AppsSort::Energy,
                    )),
            ),
            palette,
        ))
        .child(
            TextInput::new(&s.apps_search)
                .label("Search processes")
                .placeholder("Filter running apps & processes...")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.apps_search)
                .build(kit),
        );

    let mut root = page("apps-root").child(controls_card);

    // 2. Orphaned dev servers alert banner
    if !orphaned.is_empty() {
        let mut orphan_card = card("apps-orphan-card", palette).child(section_head(
            "apps-orphan-head",
            format!("Orphaned Dev Servers ({})", orphaned.len()),
            Some(action_chip(
                "apps-orphan-clean",
                "Clean All",
                true,
                Some(palette.warn),
                palette,
                |s| s.cleanup_orphaned_dev_servers(),
            )),
            palette,
        ));
        for item in orphaned.iter().take(4) {
            let pid = item.pid;
            let start_sec = item.start_sec;
            let name = item.name.clone();
            let port_txt = item.port.map(|p| format!(" :{p}")).unwrap_or_default();
            orphan_card = orphan_card.child(
                row()
                    .key(format!("apps-orphan-{}", item.pid))
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text(format!(
                            "{}{port_txt} · PID {} · {}",
                            item.name,
                            item.pid,
                            format_memory_mb(item.memory_mb)
                        ))
                        .key(format!("apps-orphan-txt-{}", item.pid))
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.warn),
                    )
                    .child(action_chip(
                        format!("apps-orphan-kill-{}", item.pid),
                        "Kill",
                        false,
                        Some(palette.bad),
                        palette,
                        move |s| s.terminate_process(pid, start_sec, &name),
                    )),
            );
        }
        root = root.child(orphan_card);
    }

    // 3. Running process list
    let mut list_card = card("apps-list-card", palette);
    let process_status = Status::telemetry(
        data,
        |s| &s.top_processes,
        "No process sample yet. Press ⌘R to retry.",
    );
    let has_status = process_status.is_some();
    if let Some(status) = process_status {
        list_card = list_card.child(status.render("apps-process-status", palette));
    }
    if processes.is_empty() {
        if !has_status || !data.processes().is_empty() {
            list_card = list_card.child(
                text(if s.apps_search.text.trim().is_empty() {
                    "No processes reported. Press ⌘R to refresh."
                } else {
                    "No processes match this search. Try another name or clear the search."
                })
                .key("apps-empty-txt")
                .wrap()
                .font(text_style(10.5, 400.0, palette))
                .color(palette.text_tertiary),
            );
        }
    } else {
        for (idx, p) in processes.into_iter().take(18).enumerate() {
            let pid = p.primary_pid;
            let start_sec = p.start_sec;
            let pname = p.name.clone();
            let paused = p.is_paused;
            let mem_mb = p.phys_footprint_mb.unwrap_or(p.memory_mb);
            let energy_str = p
                .energy_mw
                .map(|mw| {
                    if mw >= 1000.0 {
                        format!(" · {:.1} W", mw / 1000.0)
                    } else {
                        format!(" · {:.0} mW", mw)
                    }
                })
                .unwrap_or_default();
            let disk_str = if p.disk_io_bps >= 1024.0 {
                format!(" · IO {}", format_rate_bps(p.disk_io_bps))
            } else {
                String::new()
            };

            let mut title_row = row()
                .key(format!("apps-title-row-{idx}"))
                .shrink()
                .gap(5.0)
                .center_y()
                .child(
                    text(&p.name)
                        .key(format!("apps-name-{idx}"))
                        .shrink()
                        .wrap_anywhere()
                        .font(text_style(11.0, 600.0, palette))
                        .color(palette.text),
                );
            if p.process_count > 1 {
                title_row = title_row.child(
                    el().key(format!("apps-cnt-{idx}")).child(
                        Badge::new(format!("×{}", p.process_count))
                            .variant(BadgeVariant::Neutral)
                            .build(kit),
                    ),
                );
            }
            if paused {
                title_row = title_row.child(
                    el().key(format!("apps-paused-{idx}")).child(
                        Badge::new("Paused")
                            .variant(BadgeVariant::Warning)
                            .build(kit),
                    ),
                );
            }

            let pause_chips = pause_actions(p).into_iter().map(|(label, target, pause)| {
                action_chip(
                    format!("apps-{}-{idx}", label.to_lowercase()),
                    label,
                    !pause,
                    None,
                    palette,
                    move |s| s.set_process_paused(target.0, target.1, pause),
                )
            });
            let actions = row()
                .key(format!("apps-acts-{idx}"))
                .gap(4.0)
                .children(pause_chips)
                .child(action_chip(
                    format!("apps-insp-{idx}"),
                    "Inspect",
                    data.inspected_process.as_ref().map(|d| d.pid) == Some(pid),
                    Some(palette.accent),
                    palette,
                    move |s| s.inspect_process(pid, start_sec),
                ))
                .child(action_chip(
                    format!("apps-quit-{idx}"),
                    "Quit",
                    false,
                    Some(palette.bad),
                    palette,
                    move |s| s.terminate_process(pid, start_sec, &pname),
                ));

            list_card = list_card.child(
                col()
                    .key(format!("apps-row-{idx}-{}", p.primary_pid))
                    .w_full()
                    .gap(3.0)
                    .padding(7.0)
                    .radius(7.0)
                    .fill(palette.surface)
                    .border(1.0, palette.card_border)
                    .child(
                        row()
                            .key(format!("apps-top-{idx}"))
                            .w_full()
                            .flex_wrap()
                            .gap(SPACE_SM)
                            .justify_between()
                            .center_y()
                            .child(title_row)
                            .child(actions),
                    )
                    .child(
                        text(format!(
                            "PID {} · {:.1}% CPU · {}{energy_str}{disk_str}",
                            p.primary_pid,
                            p.cpu_percent,
                            format_memory_mb(mem_mb)
                        ))
                        .key(format!("apps-stats-{idx}"))
                        .wrap()
                        .font(text_style(DETAIL_SIZE, 400.0, palette))
                        .color(palette.text_secondary),
                    ),
            );
        }
    }
    root = root.child(list_card);

    // 4. Inline Process Inspection panel
    if let Some(d) = &data.inspected_process {
        let mut insp_card = card("apps-inspect-card", palette)
            .child(section_head(
                "apps-inspect-head",
                format!("Inspect · {} (PID {})", d.name, d.pid),
                Some(action_chip(
                    "apps-inspect-close",
                    "Close",
                    false,
                    None,
                    palette,
                    |s| s.clear_inspected_process(),
                )),
                palette,
            ))
            .child(kv_row(
                "insp-arch",
                "Arch / User / PPID",
                format!(
                    "{} · {} · {} ({})",
                    d.arch, d.user, d.parent_name, d.parent_pid
                ),
                palette.text,
                palette,
            ))
            .child(kv_row(
                "insp-time",
                "CPU Time / Elapsed",
                format!("{} · {}", d.cpu_time, d.elapsed_time),
                palette.text,
                palette,
            ))
            .child(kv_row(
                "insp-sign",
                "Signature / Security",
                format!(
                    "{} · Notarized: {} · Sandbox: {}",
                    d.authority.as_deref().unwrap_or("Unsigned"),
                    if d.notarized { "Yes" } else { "No" },
                    if d.sandboxed { "Yes" } else { "No" }
                ),
                palette.text_secondary,
                palette,
            ))
            .child(
                row()
                    .key("insp-bin-row")
                    .w_full()
                    .justify_between()
                    .center_y()
                    .gap(6.0)
                    .child(
                        text(format!("Bin: {}", d.executable_path))
                            .key("insp-bin")
                            .help(d.executable_path.clone())
                            .grow(1.0)
                            .min_w(0.0)
                            .font(text_style(9.5, 400.0, palette))
                            .color(palette.text_secondary),
                    )
                    .child(action_chip(
                        "insp-bin-finder",
                        "Finder",
                        false,
                        None,
                        palette,
                        {
                            let bin_path = d.executable_path.clone();
                            move |s| s.reveal_in_finder(bin_path.clone())
                        },
                    )),
            );

        if let Some(cwd) = &d.cwd {
            insp_card = insp_card.child(
                text(format!("CWD: {cwd}"))
                    .key("insp-cwd")
                    .font(text_style(9.5, 400.0, palette))
                    .color(palette.text_secondary),
            );
        }

        if !d.open_files.is_empty() {
            let mut files_box = col()
                .key("insp-files-box")
                .w_full()
                .gap(3.0)
                .padding(6.0)
                .radius(6.0)
                .fill(palette.surface)
                .border(1.0, palette.card_border);
            for (fi, f) in d.open_files.iter().take(12).enumerate() {
                files_box = files_box.child(
                    text(f.clone())
                        .key(format!("insp-file-{fi}"))
                        .help(f.clone())
                        .font(text_style(9.0, 400.0, palette))
                        .color(palette.text_secondary),
                );
            }
            insp_card = insp_card
                .child(
                    text(format!("Open files ({})", d.open_files.len()))
                        .key("insp-files-hdr")
                        .font(text_style(9.5, 600.0, palette))
                        .color(palette.text_tertiary),
                )
                .child(files_box);
        }

        root = root.child(insp_card);
    }

    root
}

/// The Pause and Resume buttons of a row: label, PID with start time, and
/// whether it pauses.
fn pause_actions(p: &ProcessReading) -> Vec<(&'static str, (u32, u64), bool)> {
    let mut actions = Vec::new();
    if !p.is_paused {
        actions.push(("Pause", (p.primary_pid, p.start_sec), true));
    }
    if let Some(paused) = p.paused_process {
        actions.push(("Resume", paused, false));
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_process_can_be_resumed_without_losing_pause_for_the_others() {
        let mut p = proc_item("node", 90.0, 100.0, None);
        assert_eq!(pause_actions(&p), [("Pause", (100, 0), true)]);
        p.paused_process = Some((101, 5));
        assert_eq!(
            pause_actions(&p),
            [("Pause", (100, 0), true), ("Resume", (101, 5), false)]
        );
        p.is_paused = true;
        assert_eq!(pause_actions(&p), [("Resume", (101, 5), false)]);
    }

    fn proc_item(name: &str, cpu: f64, mem: f64, energy: Option<f64>) -> ProcessReading {
        ProcessReading {
            name: name.into(),
            cpu_percent: cpu,
            memory_mb: mem,
            process_count: 1,
            primary_pid: 100,
            start_sec: 0,
            is_paused: false,
            paused_process: None,
            energy_mw: energy,
            disk_io_bps: 0.0,
            phys_footprint_mb: Some(mem),
        }
    }

    #[test]
    fn filter_and_sort_orders_correctly() {
        let list = vec![
            proc_item("Safari", 12.0, 2200.0, Some(900.0)),
            proc_item("rust-analyzer", 84.0, 1400.0, Some(3200.0)),
            proc_item("WindowServer", 24.0, 600.0, Some(1500.0)),
        ];

        let by_cpu = filter_and_sort_processes(&list, "", AppsSort::Cpu);
        assert_eq!(by_cpu[0].name, "rust-analyzer");

        let by_mem = filter_and_sort_processes(&list, "", AppsSort::Memory);
        assert_eq!(by_mem[0].name, "Safari");

        let by_energy = filter_and_sort_processes(&list, "", AppsSort::Energy);
        assert_eq!(by_energy[0].name, "rust-analyzer");

        let searched = filter_and_sort_processes(&list, "wind", AppsSort::Cpu);
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].name, "WindowServer");
    }
}
