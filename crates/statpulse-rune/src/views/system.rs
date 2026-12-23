use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::{LookPalette, hex};
use crate::views::{
    SPACE_SM, action_chip, card, format_memory_mb, identified, kv_row, page, progress_bar,
    responsive_grid, section_head, text_style,
};
use rune::{El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit};
use statpulse_core::application_preferences::contract::QuickSwitchId;

const SILICON_TILE_MIN_WIDTH: f32 = 80.0;

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let Some(extras) = &data.extras else {
        return card("system-loading", palette).child(
            text("Collecting memory, APFS storage, and cache metrics...")
                .key("system-loading-txt")
                .font(text_style(11.0, 400.0, palette))
                .color(palette.text_secondary),
        );
    };

    // 1. Memory breakdown (3-segment bar matching .pp-membar)
    let mem = &extras.memory;
    let total_gb = mem.total_gb.max(1.0);
    let app_frac = (mem.app_gb / total_gb).clamp(0.0, 1.0) as f32;
    let wired_frac = (mem.wired_gb / total_gb).clamp(0.0, (1.0 - app_frac) as f64) as f32;
    let comp_frac =
        (mem.compressed_gb / total_gb).clamp(0.0, (1.0 - app_frac - wired_frac) as f64) as f32;
    let comp_col = hex(0xA78BFA);

    let legend_dot = |key: &'static str, dot_col: rune::Color, lbl: String| {
        row()
            .key(key)
            .gap(4.0)
            .center_y()
            .child(
                el().key(format!("{key}-d"))
                    .size(6.0, 6.0)
                    .radius(2.0)
                    .fill(dot_col),
            )
            .child(
                text(lbl)
                    .key(format!("{key}-t"))
                    .font(text_style(9.0, 500.0, palette).features("'tnum' 1"))
                    .color(palette.text_secondary),
            )
    };

    let mem_bar = row()
        .key("sys-mem-bar")
        .w_full()
        .h(7.0)
        .gap(2.0)
        .radius(4.0)
        .clip_rounded(4.0)
        .fill(palette.surface)
        .border(0.5, palette.card_border)
        .child(
            el().key("sys-mem-seg-app")
                .h_full()
                .w_frac(app_frac)
                .fill(palette.accent),
        )
        .child(
            el().key("sys-mem-seg-wired")
                .h_full()
                .w_frac(wired_frac)
                .fill(palette.warn),
        )
        .child(
            el().key("sys-mem-seg-comp")
                .h_full()
                .w_frac(comp_frac)
                .fill(comp_col),
        );

    let mem_card = card("sys-mem-card", palette)
        .child(section_head(
            "sys-mem-head",
            "Memory & Pressure",
            Some(action_chip(
                "sys-purge-ram",
                "Purge RAM",
                false,
                Some(palette.accent),
                palette,
                |s| s.run_maintenance("maint_purge_ram"),
            )),
            palette,
        ))
        .child(kv_row(
            "sys-mem-used",
            "RAM Used",
            format!("{:.1} / {:.0} GB", mem.used_gb, mem.total_gb),
            palette.accent,
            palette,
        ))
        .child(mem_bar)
        .child(
            row()
                .key("sys-mem-legend")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(legend_dot(
                    "leg-app",
                    palette.accent,
                    format!("App {:.1}G", mem.app_gb),
                ))
                .child(legend_dot(
                    "leg-wired",
                    palette.warn,
                    format!("Wired {:.1}G", mem.wired_gb),
                ))
                .child(legend_dot(
                    "leg-comp",
                    comp_col,
                    format!("Comp {:.1}G", mem.compressed_gb),
                )),
        )
        .child(kv_row(
            "sys-mem-swap",
            format!("Pressure: {}", mem.pressure_level),
            format!(
                "Swap {:.0} MB · {:.1} ins/s",
                mem.swap_used_mb, mem.page_ins_per_sec
            ),
            if mem.pressure_level == "nominal" {
                palette.good
            } else {
                palette.warn
            },
            palette,
        ));

    // 2. APFS Storage & SSD Health & NVMe Benchmark
    let disk = &extras.disk;
    let ssd = &extras.ssd_health;
    let mut storage_card = card("sys-storage-card", palette)
        .child(section_head(
            "sys-storage-head",
            "APFS Storage & SSD",
            Some(
                row()
                    .key("sys-storage-actions")
                    .gap(4.0)
                    .child(action_chip(
                        "sys-thin-apfs",
                        format!("Thin ({})", disk.apfs_snapshots_count),
                        false,
                        None,
                        palette,
                        |s| s.thin_apfs_snapshots(),
                    ))
                    .child(action_chip(
                        "sys-nvme-bench",
                        if data.nvme_benchmark_running {
                            "Running..."
                        } else {
                            "NVMe Bench"
                        },
                        data.nvme_benchmark_running,
                        Some(palette.accent),
                        palette,
                        |s| s.run_nvme_benchmark(),
                    )),
            ),
            palette,
        ))
        .child(kv_row(
            "sys-disk-used",
            format!("Disk ({}% used)", disk.used_percent),
            format!("{:.0} GB free", disk.free_gb),
            palette.accent,
            palette,
        ))
        .child(progress_bar(
            "sys-disk-prog",
            (disk.used_percent as f32 / 100.0).clamp(0.0, 1.0),
            palette.accent,
            palette,
        ))
        .child(kv_row(
            "sys-disk-strict",
            "Strict Free / Purgeable",
            format!(
                "{:.0} GB / {:.1} GB",
                disk.strict_free_gb, disk.purgeable_gb
            ),
            palette.text,
            palette,
        ))
        .child(kv_row(
            "sys-ssd-smart",
            format!("SMART · {}", ssd.device_model),
            format!(
                "{} · Wear {}% · {} TBW",
                ssd.smart_status,
                ssd.wear_used_percent
                    .map(|w| w.to_string())
                    .unwrap_or_else(|| "--".into()),
                ssd.data_written_tb
                    .map(|tb| format!("{tb:.1}"))
                    .unwrap_or_else(|| "--".into())
            ),
            palette.good,
            palette,
        ));

    if let Some(bench) = &data.nvme_benchmark {
        storage_card = storage_card.child(kv_row(
            "sys-nvme-res",
            format!("Benchmark ({} MB)", bench.test_size_mb),
            format!(
                "W {:.0} MB/s · R {:.0} MB/s",
                bench.write_mb_per_sec, bench.read_mb_per_sec
            ),
            palette.accent,
            palette,
        ));
    }

    let sp = &extras.silicon_power;
    let silicon_chip = |key: &'static str, lbl: &'static str, watts: f64| {
        col()
            .key(key)
            .padding(7.0)
            .radius(7.0)
            .fill(palette.surface)
            .border(1.0, palette.card_border)
            .gap(2.0)
            .child(
                text(lbl)
                    .key(format!("{key}-l"))
                    .font(text_style(8.5, 600.0, palette))
                    .color(palette.text_tertiary),
            )
            .child(
                text(format!("{watts:.1}W"))
                    .key(format!("{key}-v"))
                    .font(text_style(11.0, 700.0, palette).features("'tnum' 1"))
                    .color(palette.text),
            )
    };
    let silicon_card = card("sys-silicon-card", palette)
        .child(section_head(
            "sys-silicon-head",
            "Apple Silicon Power & Clocks",
            Some(
                text(format!("Pkg {:.1}W", sp.package_watts))
                    .key("sys-silicon-pkg")
                    .font(text_style(10.0, 700.0, palette).features("'tnum' 1"))
                    .color(palette.accent),
            ),
            palette,
        ))
        .child(
            responsive_grid("sys-silicon-grid", SILICON_TILE_MIN_WIDTH)
                .child(silicon_chip("sp-cpu", "CPU", sp.cpu_watts))
                .child(silicon_chip("sp-gpu", "GPU", sp.gpu_watts))
                .child(silicon_chip("sp-ane", "ANE", sp.ane_watts))
                .child(silicon_chip("sp-dram", "DRAM", sp.dram_watts)),
        )
        .child(kv_row(
            "sys-silicon-clk",
            "E / P / GPU Clocks",
            format!(
                "{} / {} / {} MHz",
                sp.e_cluster_mhz, sp.p_cluster_mhz, sp.gpu_mhz
            ),
            palette.text_secondary,
            palette,
        ))
        .child(kv_row(
            "sys-silicon-bw",
            "DRAM Bandwidth",
            format!("{:.1} GB/s", sp.dram_bw_gbps),
            palette.text,
            palette,
        ));

    // 3. Rebuildable Caches
    let total_cache_mb: f64 = extras.caches.iter().map(|c| c.size_mb).sum();
    let mut caches_card = card("sys-caches-card", palette).child(section_head(
        "sys-caches-head",
        format!("Developer Caches ({})", format_memory_mb(total_cache_mb)),
        Some(action_chip(
            "sys-clean-stale",
            "Clean Stale",
            false,
            Some(palette.warn),
            palette,
            |s| s.clean_stale_caches(),
        )),
        palette,
    ));

    for (i, cache) in extras.caches.iter().enumerate() {
        let id = cache.id.clone();
        let path = cache.path.clone();
        caches_card = caches_card.child(identified(
            format!("sys-cache-row-{}", cache.id),
            row()
                .key(format!("sys-cache-{i}"))
                .help(cache.path.clone())
                .w_full()
                .justify_between()
                .center_y()
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(palette.surface)
                .child(
                    col()
                        .key(format!("sys-cache-{i}-meta"))
                        .gap(1.0)
                        .child(
                            text(cache.label.clone())
                                .key(format!("sys-cache-{i}-lbl"))
                                .font(text_style(10.5, 600.0, palette))
                                .color(palette.text),
                        )
                        .child(
                            text(format!(
                                "{} · {}d old",
                                format_memory_mb(cache.size_mb),
                                cache.age_days
                            ))
                            .key(format!("sys-cache-{i}-sub"))
                            .font(text_style(9.5, 400.0, palette))
                            .color(palette.text_secondary),
                        ),
                )
                .child(
                    row()
                        .key(format!("sys-cache-{i}-btns"))
                        .gap(4.0)
                        .child(action_chip(
                            format!("sys-cache-{i}-finder"),
                            "Finder",
                            false,
                            None,
                            palette,
                            move |s| s.reveal_in_finder(path.clone()),
                        ))
                        .child(action_chip(
                            format!("sys-cache-{i}-clean"),
                            "Clean",
                            false,
                            Some(palette.bad),
                            palette,
                            move |s| s.clean_cache(id.clone()),
                        )),
                ),
        ));
    }

    // 4. Quick Switches & Maintenance
    let switches_card = card("sys-switches-card", palette)
        .child(section_head(
            "sys-switches-head",
            "Quick Switches",
            None,
            palette,
        ))
        .child(
            row()
                .key("sys-switches-row-1")
                .w_full()
                .flex_wrap()
                .gap(5.0)
                .child(action_chip(
                    "sw-dark",
                    "Dark Mode",
                    extras.quick_switches.dark_mode,
                    None,
                    palette,
                    |s| s.execute_quick_switch(QuickSwitchId::ToggleDarkMode),
                ))
                .child(action_chip(
                    "sw-hidden",
                    "Hidden Files",
                    extras.quick_switches.show_hidden_files,
                    None,
                    palette,
                    |s| s.execute_quick_switch(QuickSwitchId::ToggleHiddenFiles),
                ))
                .child(action_chip(
                    "sw-desktop",
                    "Desktop Icons",
                    extras.quick_switches.show_desktop_icons,
                    None,
                    palette,
                    |s| s.execute_quick_switch(QuickSwitchId::ToggleDesktopIcons),
                )),
        )
        .child(
            row()
                .key("sys-switches-row-2")
                .w_full()
                .flex_wrap()
                .gap(5.0)
                .child(action_chip(
                    "sw-dns",
                    "Flush DNS",
                    false,
                    None,
                    palette,
                    |s| s.run_maintenance("maint_flush_dns"),
                ))
                .child(action_chip(
                    "sw-clip",
                    "Clear Clipboard",
                    false,
                    None,
                    palette,
                    |s| s.execute_quick_switch(QuickSwitchId::ClearClipboard),
                ))
                .child(action_chip(
                    "sw-trash",
                    "Empty Trash",
                    false,
                    Some(palette.bad),
                    palette,
                    |s| s.execute_quick_switch(QuickSwitchId::EmptyTrash),
                )),
        );

    // 5. Containers & Launch Agents
    let mut containers_card = card("sys-containers-card", palette).child(section_head(
        "sys-containers-head",
        format!("Containers ({})", extras.containers.len()),
        None,
        palette,
    ));
    if extras.containers.is_empty() {
        containers_card = containers_card.child(
            text("No running Docker/OrbStack/Podman containers.")
                .key("sys-containers-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_secondary),
        );
    } else {
        for (i, c) in extras.containers.iter().enumerate() {
            let cid = c.id.clone();
            let cid_restart = c.id.clone();
            let cid_logs = c.id.clone();
            let cname_logs = c.name.clone();
            containers_card = containers_card.child(identified(
                format!("sys-cont-row-{}", c.id),
                row()
                    .key(format!("sys-cont-{i}"))
                    .w_full()
                    .flex_wrap()
                    .gap(4.0)
                    .justify_between()
                    .center_y()
                    .px(8.0)
                    .py(5.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        col()
                            .key(format!("sys-cont-{i}-meta"))
                            .gap(1.0)
                            .child(
                                text(format!("{} ({})", c.name, c.runtime))
                                    .key(format!("sys-cont-{i}-name"))
                                    .font(text_style(10.5, 600.0, palette))
                                    .color(palette.text),
                            )
                            .child(
                                text(format!("{} · {}", c.image, c.status))
                                    .key(format!("sys-cont-{i}-sub"))
                                    .font(text_style(9.5, 400.0, palette))
                                    .color(palette.text_secondary),
                            ),
                    )
                    .child(
                        row()
                            .key(format!("sys-cont-{i}-acts"))
                            .gap(4.0)
                            .child(action_chip(
                                format!("sys-cont-{i}-logs"),
                                "Logs",
                                data.container_logs_target
                                    .as_ref()
                                    .is_some_and(|(id, _)| id == &c.id),
                                Some(palette.accent),
                                palette,
                                move |s| {
                                    s.fetch_container_logs(cid_logs.clone(), cname_logs.clone())
                                },
                            ))
                            .child(action_chip(
                                format!("sys-cont-{i}-restart"),
                                "Restart",
                                false,
                                None,
                                palette,
                                move |s| s.control_container(cid_restart.clone(), "restart"),
                            ))
                            .child(action_chip(
                                format!("sys-cont-{i}-stop"),
                                "Stop",
                                false,
                                Some(palette.bad),
                                palette,
                                move |s| s.control_container(cid.clone(), "stop"),
                            )),
                    ),
            ));
        }
    }

    if let (Some((_, cname)), Some(logs)) = (&data.container_logs_target, &data.container_logs) {
        let logs_copy = logs.clone();
        containers_card = containers_card.child(
            col()
                .key("sys-cont-logs-box")
                .w_full()
                .gap(5.0)
                .padding(8.0)
                .radius(7.0)
                .fill(palette.rail)
                .border(1.0, palette.accent.alpha(0.5))
                .child(section_head(
                    "sys-cont-logs-head",
                    format!("Logs · {cname}"),
                    Some(
                        row()
                            .key("sys-cont-logs-acts")
                            .gap(4.0)
                            .child(
                                el().key("sys-cont-logs-copy")
                                    .px(7.0)
                                    .py(3.0)
                                    .radius(5.0)
                                    .fill(palette.accent.alpha(0.18))
                                    .border(1.0, palette.accent)
                                    .cursor(rune::Cursor::Pointer)
                                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                                        tx.copy(logs_copy.clone());
                                        s.live.status_message =
                                            Some("Copied container logs".into());
                                    })
                                    .child(
                                        text("Copy")
                                            .key("sys-cont-logs-copy-t")
                                            .font(text_style(9.0, 600.0, palette))
                                            .color(palette.accent),
                                    ),
                            )
                            .child(action_chip(
                                "sys-cont-logs-close",
                                "Close",
                                false,
                                None,
                                palette,
                                |s| s.clear_container_logs(),
                            )),
                    ),
                    palette,
                ))
                .child(
                    col()
                        .key("sys-cont-logs-scroll")
                        .w_full()
                        .max_h(140.0)
                        .scroll(ScrollSpec::default())
                        .child(
                            text(logs)
                                .key("sys-cont-logs-body")
                                .wrap()
                                .font(
                                    rune::TextStyle::new(9.0, 400.0)
                                        .family(rune::Family::SystemMono),
                                )
                                .color(palette.text_secondary),
                        ),
                ),
        );
    }

    let mut agents_card = card("sys-agents-card", palette).child(section_head(
        "sys-agents-head",
        format!("LaunchAgents ({})", extras.launch_agents.len()),
        Some(action_chip(
            "sys-agents-toggle",
            if s.show_launch_agents { "Hide" } else { "Show" },
            s.show_launch_agents,
            None,
            palette,
            |s| s.show_launch_agents = !s.show_launch_agents,
        )),
        palette,
    ));

    if s.show_launch_agents {
        for (i, ag) in extras.launch_agents.iter().take(12).enumerate() {
            let plist = ag.plist_path.clone();
            let enable_next = !ag.enabled;
            agents_card = agents_card.child(identified(
                format!("sys-la-row-{}", ag.plist_path),
                row()
                    .key(format!("sys-la-{i}"))
                    .w_full()
                    .justify_between()
                    .center_y()
                    .px(8.0)
                    .py(5.0)
                    .radius(6.0)
                    .fill(palette.surface)
                    .child(
                        col()
                            .key(format!("sys-la-{i}-meta"))
                            .gap(1.0)
                            .child(
                                text(ag.label.clone())
                                    .key(format!("sys-la-{i}-lbl"))
                                    .font(text_style(10.0, 600.0, palette))
                                    .color(palette.text),
                            )
                            .child(
                                el().key(format!("sys-la-{i}-badge")).child(
                                    Badge::new(if ag.signed { "Signed" } else { "Unsigned" })
                                        .variant(if ag.signed {
                                            BadgeVariant::Success
                                        } else {
                                            BadgeVariant::Warning
                                        })
                                        .build(kit),
                                ),
                            ),
                    )
                    .child(action_chip(
                        format!("sys-la-{i}-btn"),
                        if ag.enabled { "Disable" } else { "Enable" },
                        ag.enabled,
                        None,
                        palette,
                        move |s| s.toggle_launch_agent(plist.clone(), enable_next),
                    )),
            ));
        }
    }

    let brew_card = (extras.homebrew_outdated.count > 0).then(|| {
        let mut pkgs_row = row()
            .key("sys-brew-pkgs")
            .w_full()
            .flex_wrap()
            .gap(SPACE_SM);
        for (i, pkg) in extras.homebrew_outdated.packages.iter().take(6).enumerate() {
            pkgs_row = pkgs_row.child(
                row()
                    .key(format!("sys-brew-pkg-{i}"))
                    .role("status")
                    .label(pkg.clone())
                    .shrink()
                    .center_y()
                    .px(SPACE_SM)
                    .py(2.5)
                    .radius(2.0)
                    .fill(kit.c.warning.bg)
                    .border(0.5, kit.c.warning.border)
                    .child(
                        text(pkg)
                            .key(format!("sys-brew-pkg-{i}-name"))
                            .a11y_hidden()
                            .shrink()
                            .wrap_anywhere()
                            .font(TextStyle {
                                line_height: kit.text_size(11.0),
                                ..kit.ty.small_medium
                            })
                            .color(kit.c.warning.fg),
                    ),
            );
        }
        let copy_brew = el()
            .key("sys-brew-copy")
            .label("Copy brew upgrade command")
            .px(8.0)
            .py(5.0)
            .radius(if palette.pill_buttons { 999.0 } else { 6.0 })
            .fill(palette.accent.alpha(0.18))
            .border(1.0, palette.accent)
            .cursor(rune::Cursor::Pointer)
            .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                tx.copy("brew upgrade");
                s.live.status_message = Some("Copied `brew upgrade`".into());
            })
            .child(
                text("Copy upgrade")
                    .key("sys-brew-copy-t")
                    .font(text_style(9.5, 600.0, palette))
                    .color(palette.accent),
            );
        card("sys-brew-card", palette)
            .child(section_head(
                "sys-brew-head",
                format!("Homebrew Outdated ({})", extras.homebrew_outdated.count),
                Some(copy_brew),
                palette,
            ))
            .child(pkgs_row)
    });

    let mut root = page("system-view")
        .child(mem_card)
        .child(silicon_card)
        .child(storage_card)
        .child(caches_card)
        .child(switches_card)
        .child(containers_card);
    if let Some(bc) = brew_card {
        root = root.child(bc);
    }
    root.child(agents_card)
}
