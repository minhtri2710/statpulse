use super::source_status::Status;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{action_chip, card, format_rate_bps, kv_row, page, section_head, text_style};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit, LineChart};

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let Some(extras) = &data.extras else {
        return card("net-loading", palette)
            .child(Status::Waiting.render("net-source-status", palette));
    };

    let net = &extras.network;
    let interface_label = if net.counter_sample.is_none_or(|sample| sample.is_err()) {
        "No reading"
    } else if net.local_ip == "Offline" {
        "Offline"
    } else {
        net.interface.as_str()
    };

    // 1. Live throughput & interface status
    let speed_btn = if data.speed_test_running {
        action_chip(
            "net-speed-running",
            "Testing...",
            true,
            Some(palette.warn),
            palette,
            |_| {},
        )
    } else {
        action_chip(
            "net-speed-run",
            "Speed Test",
            false,
            Some(palette.accent),
            palette,
            |s| s.run_network_quality(),
        )
    };

    let mut status_badges = row().key("net-badges").gap(6.0).center_y().child(
        el().key("net-iface-badge").child(
            Badge::new(interface_label)
                .variant(if interface_label != net.interface {
                    BadgeVariant::Danger
                } else {
                    BadgeVariant::Success
                })
                .build(kit),
        ),
    );

    if net.vpn_active {
        status_badges = status_badges.child(
            el().key("net-vpn-badge").child(
                Badge::new(
                    net.vpn_ip
                        .as_deref()
                        .map(|ip| format!("VPN {ip}"))
                        .unwrap_or_else(|| "VPN".into()),
                )
                .variant(BadgeVariant::Accent)
                .build(kit),
            ),
        );
    }

    let mut summary_card = card("net-summary-card", palette)
        .child(section_head(
            "net-summary-head",
            "Network Throughput",
            Some(speed_btn),
            palette,
        ))
        .child(
            row()
                .key("net-stats-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(status_badges)
                .child(
                    text(format!(
                        "↓ {}  ·  ↑ {}",
                        format_rate_bps(net.rx_bytes_per_sec),
                        format_rate_bps(net.tx_bytes_per_sec)
                    ))
                    .key("net-rate-txt")
                    .font(text_style(11.0, 700.0, palette))
                    .color(palette.accent),
                ),
        )
        .child(kv_row(
            "net-local-ip",
            "Local IP / Session Totals",
            format!(
                "{}  ·  ↓ {:.2} GB / ↑ {:.2} GB",
                if net.local_ip.is_empty() {
                    "—"
                } else {
                    &net.local_ip
                },
                net.total_rx_gb,
                net.total_tx_gb
            ),
            palette.text,
            palette,
        ));

    if let Some(lat) = net.latency_ms {
        let jitter = net.jitter_ms.unwrap_or(0.0);
        let loss = net.packet_loss_percent.unwrap_or(0.0);
        summary_card = summary_card.child(kv_row(
            "net-latency",
            "Ping / Jitter / Loss",
            format!("{lat:.1} ms  ·  ±{jitter:.1} ms  ·  {loss:.1}%"),
            if loss > 1.0 || lat > 80.0 {
                palette.warn
            } else {
                palette.good
            },
            palette,
        ));
    }

    // 2. Network history chart (from history_samples)
    if let Some(status) = Status::sampled(
        net.counter_sample,
        "Could not read the network interface counters.",
    )
    .or_else(|| (net.local_ip == "Offline").then_some(Status::Offline))
    {
        summary_card = summary_card.child(status.render("net-source-status", palette));
    }
    let chart_card = if data.history_samples.len() >= 2 {
        let labels: Vec<String> = (0..data.history_samples.len())
            .map(|i| format!("{}", i + 1))
            .collect();
        let rx_kbps: Vec<f32> = data
            .history_samples
            .iter()
            .map(|h| h.net_down_kbps.map_or(f32::NAN, |v| v as f32))
            .collect();
        let tx_kbps: Vec<f32> = data
            .history_samples
            .iter()
            .map(|h| h.net_up_kbps.map_or(f32::NAN, |v| v as f32))
            .collect();

        Some(
            card("net-chart-card", palette)
                .child(section_head(
                    "net-chart-head",
                    "Throughput History (KB/s)",
                    None,
                    palette,
                ))
                .child(
                    el().key("net-chart-box").w_full().child(
                        LineChart::new("net-rx-tx-chart")
                            .label("Network KB/s")
                            .labels(labels)
                            .series_colored("RX", rx_kbps, palette.accent)
                            .series_colored("TX", tx_kbps, palette.warn)
                            .height(100.0)
                            .format(|v| format!("{v:.0}"))
                            .hovered(s.chart_hover)
                            .on_hover(|s: &mut AppState, i| s.chart_hover = i)
                            .build(kit),
                    ),
                ),
        )
    } else {
        None
    };

    // 3. Speed test result card (if available)
    let speed_card = data.speed_test.as_ref().map(|res| {
        card("net-speed-card", palette)
            .child(section_head(
                "net-speed-head",
                format!("networkQuality ({})", res.interface),
                None,
                palette,
            ))
            .child(kv_row(
                "net-speed-dl",
                "Download / Upload",
                format!(
                    "{:.1} Mbps  /  {:.1} Mbps",
                    res.download_mbps, res.upload_mbps
                ),
                palette.good,
                palette,
            ))
            .child(kv_row(
                "net-speed-rpm",
                "Responsiveness",
                format!("{} RPM", res.responsiveness_rpm),
                palette.text,
                palette,
            ))
    });

    // 4. Wi-Fi Diagnostics
    let wifi = &net.wifi;
    let mut wifi_card = card("net-wifi-card", palette)
        .child(section_head(
            "net-wifi-head",
            "Wi-Fi Diagnostics",
            None,
            palette,
        ))
        .child(kv_row(
            "net-wifi-phy",
            "Channel / PHY",
            format!(
                "{} · {}",
                if wifi.channel.is_empty() {
                    "—"
                } else {
                    &wifi.channel
                },
                if wifi.phy_mode.is_empty() {
                    "—"
                } else {
                    &wifi.phy_mode
                }
            ),
            palette.text,
            palette,
        ))
        .child(kv_row(
            "net-wifi-signal",
            "RSSI / Noise / SNR",
            format!(
                "{} dBm / {} dBm / {} dB",
                wifi.rssi_dbm
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into()),
                wifi.noise_dbm
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into()),
                wifi.snr_db
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into())
            ),
            palette.text,
            palette,
        ))
        .child(kv_row(
            "net-wifi-tx",
            "Link Rate / Security",
            format!(
                "{} · {}",
                wifi.tx_rate_mbps
                    .map(|r| format!("{r} Mbps"))
                    .unwrap_or_else(|| "—".into()),
                if wifi.security.is_empty() {
                    "—"
                } else {
                    &wifi.security
                }
            ),
            palette.text_secondary,
            palette,
        ));

    let wifi_status =
        Status::sampled_with_max_age(net.wifi_sample, "Could not read Wi-Fi diagnostics.", 25_000)
            .or_else(|| {
                (wifi.channel.is_empty()
                    && wifi.phy_mode.is_empty()
                    && wifi.rssi_dbm.is_none()
                    && wifi.tx_rate_mbps.is_none())
                .then_some(Status::Absent("No active Wi-Fi diagnostics reported."))
            });
    if let Some(status) = wifi_status {
        wifi_card = wifi_card.child(status.render("net-wifi-source-status", palette));
    }

    // 5. Tailscale & SSH Tunnels
    let ts = &net.tailscale;
    let mut overlay_card = card("net-overlay-card", palette)
        .child(section_head(
            "net-overlay-head",
            "Tailscale & SSH Tunnels",
            None,
            palette,
        ))
        .child(kv_row(
            "net-ts-status",
            "Tailscale",
            if !matches!(net.tailscale_sample, Some(Ok(_))) {
                "Not reported".into()
            } else if !ts.installed {
                "Not installed".into()
            } else if ts.running {
                format!(
                    "{} ({}) · {} online peers",
                    ts.host_name,
                    ts.tailscale_ip.as_deref().unwrap_or("—"),
                    ts.online_peers.len()
                )
            } else {
                "Stopped".into()
            },
            if ts.running {
                palette.good
            } else {
                palette.text_secondary
            },
            palette,
        ));

    if let Some(status) = Status::sampled_with_max_age(
        net.tailscale_sample,
        "Could not read Tailscale status.",
        90_000,
    ) {
        overlay_card = overlay_card.child(status.render("net-tailscale-source-status", palette));
    }
    let tunnel_status = Status::sampled_with_max_age(
        net.tunnel_sample,
        "Could not scan running processes for tunnels.",
        25_000,
    );
    let has_tunnel_status = tunnel_status.is_some();
    if let Some(status) = tunnel_status {
        overlay_card = overlay_card
            .child(section_head(
                "net-tunnel-head",
                "SSH & Other Tunnels",
                None,
                palette,
            ))
            .child(status.render("net-tunnel-source-status", palette));
    }
    if net.ssh_tunnels.is_empty() && !has_tunnel_status {
        overlay_card = overlay_card.child(
            text("No active SSH port-forward tunnels")
                .key("net-ssh-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for tun in net.ssh_tunnels.iter().take(6) {
            overlay_card = overlay_card.child(kv_row(
                format!("net-ssh-{}", tun.pid),
                format!("{} · PID {}", tun.kind, tun.pid),
                format!("{} → {}", tun.spec, tun.target),
                palette.accent,
                palette,
            ));
        }
    }

    // 6. Top Network Apps + lsof connection inspector
    let mut apps_card = card("net-apps-card", palette).child(section_head(
        "net-apps-head",
        "Top Network Apps (click Inspect)",
        None,
        palette,
    ));

    if net.top_net_apps.is_empty() {
        apps_card = apps_card.child(
            text("No active network apps sampled yet")
                .key("net-apps-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (idx, app) in net.top_net_apps.iter().take(8).enumerate() {
            let name_for_inspect = app.name.clone();
            let active = data.app_connections_target.as_deref() == Some(app.name.as_str());
            apps_card = apps_card.child(
                row()
                    .key(format!("net-app-{idx}-{}", app.name))
                    .w_full()
                    .justify_between()
                    .center_y()
                    .gap(6.0)
                    .child(
                        text(&app.name)
                            .key(format!("net-app-name-{idx}"))
                            .font(text_style(10.5, 600.0, palette))
                            .color(palette.text),
                    )
                    .child(
                        row()
                            .key(format!("net-app-right-{idx}"))
                            .gap(6.0)
                            .center_y()
                            .child(
                                text(format!(
                                    "↓ {} · ↑ {}",
                                    format_rate_bps(app.rx_bytes_per_sec),
                                    format_rate_bps(app.tx_bytes_per_sec)
                                ))
                                .key(format!("net-app-rate-{idx}"))
                                .font(text_style(10.0, 500.0, palette))
                                .color(palette.text_secondary),
                            )
                            .child(action_chip(
                                format!("net-app-inspect-{idx}"),
                                if active { "Connections" } else { "Inspect" },
                                active,
                                Some(palette.accent),
                                palette,
                                move |s| s.refresh_app_connections(&name_for_inspect),
                            )),
                    ),
            );
        }
    }

    let mut root = page("net-root").child(summary_card);
    if let Some(chart) = chart_card {
        root = root.child(chart);
    }
    if let Some(speed) = speed_card {
        root = root.child(speed);
    }
    root = root.child(wifi_card).child(overlay_card);

    if !net.custom_hosts.is_empty() {
        let mut hosts_list = col()
            .key("net-hosts-list")
            .w_full()
            .gap(3.0)
            .padding(6.0)
            .radius(6.0)
            .fill(palette.surface)
            .border(1.0, palette.card_border);
        for (i, entry) in net.custom_hosts.iter().take(12).enumerate() {
            hosts_list = hosts_list.child(
                text(entry.clone())
                    .key(format!("net-host-{i}"))
                    .font(text_style(9.5, 400.0, palette))
                    .color(palette.text_secondary),
            );
        }
        root = root.child(
            card("net-hosts-card", palette)
                .child(section_head(
                    "net-hosts-head",
                    format!("Custom /etc/hosts Overrides ({})", net.custom_hosts.len()),
                    None,
                    palette,
                ))
                .child(hosts_list),
        );
    }

    root = root.child(apps_card);

    if let Some(target) = &data.app_connections_target {
        let mut conn_card = card("net-conns-card", palette).child(section_head(
            "net-conns-head",
            format!("Sockets · {target} ({})", data.app_connections.len()),
            Some(action_chip(
                "net-conns-close",
                "Close",
                false,
                None,
                palette,
                |s| s.clear_app_connections(),
            )),
            palette,
        ));
        if data.app_connections.is_empty() {
            conn_card = conn_card.child(
                text("No open TCP/UDP sockets reported by lsof")
                    .key("net-conns-empty")
                    .font(text_style(10.0, 400.0, palette))
                    .color(palette.text_tertiary),
            );
        } else {
            for (i, c) in data.app_connections.iter().take(12).enumerate() {
                conn_card = conn_card.child(kv_row(
                    format!("net-conn-{i}"),
                    format!("{} · {}", c.protocol, c.state),
                    format!("{} → {}", c.local_endpoint, c.remote_endpoint),
                    palette.text_secondary,
                    palette,
                ));
            }
        }
        root = root.child(conn_card);
    }

    root
}
