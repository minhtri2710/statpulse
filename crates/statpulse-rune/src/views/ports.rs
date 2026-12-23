use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{DETAIL_SIZE, action_chip, card, page, section_head, text_style};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit, TextInput};
use statpulse_core::ports::ListeningPort;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PortsFilter {
    #[default]
    All,
    Dev,
    Exposed,
    Containers,
}

impl PortsFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dev => "Dev",
            Self::Exposed => "0.0.0.0",
            Self::Containers => "Containers",
        }
    }
}

pub fn filter_ports<'a>(
    ports: &'a [ListeningPort],
    query: &str,
    filter: PortsFilter,
    hide_system: bool,
) -> Vec<&'a ListeningPort> {
    let q = query.trim().to_ascii_lowercase();
    ports
        .iter()
        .filter(|p| {
            if hide_system && p.is_system {
                return false;
            }
            let matches_filter = match filter {
                PortsFilter::All => true,
                PortsFilter::Dev => p.project_path.is_some() || p.launcher.is_some(),
                PortsFilter::Exposed => p.is_exposed,
                PortsFilter::Containers => p.container_name.is_some(),
            };
            if !matches_filter {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            p.port.to_string().contains(&q)
                || p.process_name.to_ascii_lowercase().contains(&q)
                || p.project_path
                    .as_deref()
                    .map(|path| path.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
                || p.container_name
                    .as_deref()
                    .map(|c| c.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
        })
        .collect()
}

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let filtered = filter_ports(
        &data.ports,
        &s.ports_search.text,
        s.ports_filter,
        s.hide_system_ports,
    );
    let exposed_user_count = data
        .ports
        .iter()
        .filter(|p| p.is_exposed && !p.is_system)
        .count();
    let exposed_system_count = data
        .ports
        .iter()
        .filter(|p| p.is_exposed && p.is_system)
        .count();

    let controls_card = card("ports-controls-card", palette)
        .child(section_head(
            "ports-head",
            format!(
                "Listening Ports ({} / {} total)",
                filtered.len(),
                data.ports.len()
            ),
            Some(
                row()
                    .key("ports-head-actions")
                    .gap(4.0)
                    .child(action_chip(
                        "ports-probe-btn",
                        "HTTP Probe",
                        false,
                        Some(palette.accent),
                        palette,
                        |s| s.probe_localhost_ports(),
                    ))
                    .child(action_chip(
                        "ports-refresh-btn",
                        "Refresh",
                        false,
                        None,
                        palette,
                        |s| s.refresh_ports(),
                    )),
            ),
            palette,
        ))
        .child(
            TextInput::new(&s.ports_search)
                .label("Search ports")
                .placeholder("Port, process, project, container")
                .width(None)
                .on_edit(|s: &mut AppState| &mut s.ports_search)
                .build(kit),
        )
        .child(
            row()
                .key("ports-filters-row")
                .w_full()
                .flex_wrap()
                .gap(4.0)
                .justify_between()
                .center_y()
                .child(
                    row()
                        .key("ports-filter-chips")
                        .w_full()
                        .min_w(0.0)
                        .flex_wrap()
                        .gap(4.0)
                        .child(action_chip(
                            "ports-flt-all",
                            PortsFilter::All.label(),
                            s.ports_filter == PortsFilter::All,
                            None,
                            palette,
                            |s| s.ports_filter = PortsFilter::All,
                        ))
                        .child(action_chip(
                            "ports-flt-dev",
                            PortsFilter::Dev.label(),
                            s.ports_filter == PortsFilter::Dev,
                            None,
                            palette,
                            |s| s.ports_filter = PortsFilter::Dev,
                        ))
                        .child(action_chip(
                            "ports-flt-exposed",
                            PortsFilter::Exposed.label(),
                            s.ports_filter == PortsFilter::Exposed,
                            Some(palette.warn),
                            palette,
                            |s| s.ports_filter = PortsFilter::Exposed,
                        ))
                        .child(action_chip(
                            "ports-flt-containers",
                            PortsFilter::Containers.label(),
                            s.ports_filter == PortsFilter::Containers,
                            None,
                            palette,
                            |s| s.ports_filter = PortsFilter::Containers,
                        ))
                        .child(action_chip(
                            "ports-flt-hide-sys",
                            "Hide System",
                            s.hide_system_ports,
                            None,
                            palette,
                            |s| s.hide_system_ports = !s.hide_system_ports,
                        )),
                )
                .child({
                    let mut summary = row()
                        .key("ports-exposed-summary")
                        .gap(4.0)
                        .center_y()
                        .child(
                            el().key("ports-exposed-badge").child(
                                Badge::new(format!("{exposed_user_count} exposed"))
                                    .variant(if exposed_user_count > 0 {
                                        BadgeVariant::Warning
                                    } else {
                                        BadgeVariant::Neutral
                                    })
                                    .build(kit),
                            ),
                        );
                    if exposed_system_count > 0 {
                        summary = summary.child(
                            el().key("ports-system-badge").child(
                                Badge::new(format!("{exposed_system_count} system"))
                                    .variant(BadgeVariant::Neutral)
                                    .build(kit),
                            ),
                        );
                    }
                    summary
                }),
        );

    let mut list_card = card("ports-list-card", palette);
    if filtered.is_empty() {
        list_card = list_card.child(
            text(if data.ports.is_empty() {
                "No listening ports reported. Choose Refresh to check again."
            } else {
                "No ports match. Clear the search or choose All to see every listening port."
            })
            .key("ports-empty-txt")
            .wrap()
            .font(text_style(10.5, 400.0, palette))
            .color(palette.text_tertiary),
        );
    } else {
        for p in filtered.into_iter().take(24) {
            let probe = data.port_probes.iter().find(|pr| pr.port == p.port);
            let mut badges = row()
                .key(format!("port-badges-{}", p.port))
                .shrink()
                .flex_wrap()
                .gap(4.0)
                .center_y()
                .child(
                    text(format!(":{}", p.port))
                        .key(format!("port-num-{}", p.port))
                        .font(text_style(12.0, 700.0, palette))
                        .color(palette.accent),
                )
                .child(
                    text(&p.process_name)
                        .key(format!("port-proc-{}", p.port))
                        .font(text_style(11.0, 600.0, palette))
                        .color(palette.text),
                );

            if p.is_system {
                badges = badges.child(
                    el().key(format!("port-sys-{}", p.port)).child(
                        Badge::new("System")
                            .variant(BadgeVariant::Neutral)
                            .build(kit),
                    ),
                );
            }
            if p.is_exposed {
                badges = badges.child(
                    el().key(format!("port-exp-{}", p.port)).child(
                        Badge::new(&p.bind_address)
                            .variant(if p.is_system {
                                BadgeVariant::Neutral
                            } else {
                                BadgeVariant::Warning
                            })
                            .build(kit),
                    ),
                );
            }
            if let Some(container) = &p.container_name {
                badges = badges.child(
                    el().key(format!("port-ctr-{}", p.port)).child(
                        Badge::new(container)
                            .variant(BadgeVariant::Accent)
                            .build(kit),
                    ),
                );
            }
            if let Some(pr) = probe {
                let code_txt = match pr.status_code {
                    Some(c) => format!("HTTP {c}"),
                    None => "No HTTP".into(),
                };
                badges = badges.child(
                    el().key(format!("port-http-{}", p.port)).child(
                        Badge::new(code_txt)
                            .variant(if pr.status_code.is_some() {
                                BadgeVariant::Success
                            } else {
                                BadgeVariant::Neutral
                            })
                            .build(kit),
                    ),
                );
            }

            let pid = p.pid;

            let start_sec = p.start_sec;
            let pname = p.process_name.clone();
            let path_opt = p.project_path.clone();

            let mut meta_parts = vec![format!("PID {}", p.pid), p.bind_address.clone()];
            if let Some(launcher) = &p.launcher {
                meta_parts.push(launcher.clone());
            }
            if let Some(path) = &p.project_path {
                meta_parts.push(path.clone());
            }
            if let Some(title) = probe.and_then(|pr| pr.title.as_deref()) {
                meta_parts.push(format!("“{title}”"));
            }

            let mut actions = row().key(format!("port-acts-{}", p.port)).gap(4.0);
            if let Some(path) = path_opt {
                actions = actions.child(action_chip(
                    format!("port-reveal-{}", p.port),
                    "Finder",
                    false,
                    None,
                    palette,
                    move |s| s.reveal_in_finder(&path),
                ));
            }
            actions = actions.child(action_chip(
                format!("port-kill-{}", p.port),
                "Kill",
                false,
                Some(palette.bad),
                palette,
                move |s| s.terminate_process(pid, start_sec, &pname),
            ));

            list_card = list_card.child(
                col()
                    .key(format!("port-row-{}-{}", p.port, p.pid))
                    .w_full()
                    .gap(3.0)
                    .padding(7.0)
                    .radius(7.0)
                    .fill(palette.surface)
                    .border(1.0, palette.card_border)
                    .child(
                        row()
                            .key(format!("port-top-{}-{}", p.port, p.pid))
                            .w_full()
                            .flex_wrap()
                            .gap(4.0)
                            .justify_between()
                            .center_y()
                            .child(badges)
                            .child(actions),
                    )
                    .child(
                        text(meta_parts.join(" · "))
                            .key(format!("port-meta-{}-{}", p.port, p.pid))
                            .w_full()
                            .wrap()
                            .font(text_style(DETAIL_SIZE, 400.0, palette))
                            .color(palette.text_secondary),
                    ),
            );
        }
    }

    page("ports-root").child(controls_card).child(list_card)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_port(
        port: u16,
        proc_name: &str,
        exposed: bool,
        is_system: bool,
        project: Option<&str>,
        container: Option<&str>,
    ) -> ListeningPort {
        ListeningPort {
            port,
            pid: 1000 + u32::from(port),
            process_name: proc_name.into(),
            bind_address: if exposed { "0.0.0.0" } else { "127.0.0.1" }.into(),
            is_exposed: exposed,
            is_system,
            project_path: project.map(str::to_string),
            launcher: project.map(|_| "vite".into()),
            container_name: container.map(str::to_string),
            start_sec: 0,
        }
    }

    #[test]
    fn filter_ports_by_category_and_query() {
        let ports = vec![
            sample_port(3000, "node", true, false, Some("/Users/dev/web"), None),
            sample_port(5432, "postgres", false, false, None, Some("pg-local")),
            sample_port(8080, "cargo", false, false, Some("/Users/dev/api"), None),
            sample_port(7000, "ControlCenter", true, true, None, None),
        ];

        assert_eq!(filter_ports(&ports, "", PortsFilter::All, false).len(), 4);
        assert_eq!(filter_ports(&ports, "", PortsFilter::All, true).len(), 3);
        assert_eq!(filter_ports(&ports, "", PortsFilter::Dev, false).len(), 2);
        assert_eq!(
            filter_ports(&ports, "", PortsFilter::Exposed, false).len(),
            2
        );
        assert_eq!(
            filter_ports(&ports, "", PortsFilter::Exposed, true).len(),
            1
        );
        assert_eq!(
            filter_ports(&ports, "", PortsFilter::Containers, false).len(),
            1
        );
        assert_eq!(
            filter_ports(&ports, "5432", PortsFilter::All, false).len(),
            1
        );
        assert_eq!(
            filter_ports(&ports, "web", PortsFilter::Dev, false).len(),
            1
        );
    }
}
