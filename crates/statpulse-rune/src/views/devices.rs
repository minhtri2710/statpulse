use super::source_status::Status;
use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{action_chip, card, kv_row, page, section_head, text_style};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit, Progress};
use statpulse_core::application_preferences::contract::ApplicationPreferenceChange;

pub fn render(_s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let mut root = page("devices-root");

    // 1. Battery Health & Power Adapter
    let mut charge_limit = data.preferences.charge_limit;
    let charge_toggle_next = {
        let mut next = charge_limit;
        next.enabled = !next.enabled;
        next
    };

    let mut power_card = card("dev-power-card", palette)
        .child(section_head("dev-power-head", "Battery Health & Power", None, palette))
        .child(
            row()
                .key("dev-power-acts")
                .w_full()
                .flex_wrap()
                .gap(4.0)
                .child(
                    el().key("dev-pm-badge").child(
                        Badge::new(format!("Mode: {}", data.macos_power_mode))
                            .variant(BadgeVariant::Accent)
                            .build(kit),
                    ),
                )
                .child(action_chip(
                    "dev-charge-limit-btn",
                    if charge_limit.enabled {
                        format!("Cap {}%", charge_limit.limit_percent)
                    } else {
                        "Cap Off".into()
                    },
                    charge_limit.enabled,
                    Some(palette.accent),
                    palette,
                    move |s| {
                        s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                            value: charge_toggle_next,
                        });
                    },
                ))
                .child(action_chip(
                    "dev-refresh-btn",
                    "Refresh",
                    false,
                    None,
                    palette,
                    |s| s.refresh_devices(),
                )),
        );

    if let Some(status) = Status::telemetry(data, |s| &s.battery, "No battery detected. Desktop Macs may not have one.") {
        power_card = power_card.child(status.render("dev-battery-status", palette));
    }
    if let Some(dev) = &data.devices {
        let bh = &dev.battery_health;
        if let Some(health_pct) = bh.health_percent {
            power_card = power_card.child(
                el().key("dev-health-prog").w_full().child(
                    Progress::new(Some((f32::from(health_pct) / 100.0).clamp(0.0, 1.0)))
                        .label("Battery Health")
                        .show_value()
                        .value_text(format!("{health_pct}%"))
                        .build(kit),
                ),
            );
        } else if data.battery().is_some() {
            power_card = power_card.child(kv_row(
                "dev-health-unknown", "Battery Health", "Not reported",
                palette.text_secondary, palette,
            ));
        }
        power_card = power_card
            .child(kv_row(
                "dev-cap-mah",
                "Capacity (Nominal / Design)",
                format!(
                    "{} mAh / {} mAh",
                    bh.nominal_capacity_mah
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "—".into()),
                    bh.design_capacity_mah
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "—".into())
                ),
                palette.text,
                palette,
            ))
            .child(kv_row(
                "dev-elec",
                "Voltage / Current / Remaining",
                format!(
                    "{} V · {} mA · {}",
                    bh.voltage_v
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "—".into()),
                    bh.amperage_ma
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "—".into()),
                    bh.time_remaining_min
                        .map(|m| format!("{}h {:02}m", m / 60, m % 60))
                        .unwrap_or_else(|| "Calculating".into()),
                ),
                palette.text_secondary,
                palette,
            ));

        let ch = &dev.charger;
        let ch_desc = if ch.connected {
            format!(
                "{} ({} W · {} V / {} A)",
                ch.description.as_deref().unwrap_or("AC Adapter"),
                ch.watts
                    .map(|w| w.to_string())
                    .unwrap_or_else(|| "—".into()),
                ch.voltage_v
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "—".into()),
                ch.current_a
                    .map(|a| format!("{a:.1}"))
                    .unwrap_or_else(|| "—".into()),
            )
        } else {
                if data.battery().is_some() { "On Battery Power" } else { "Not reported" }.into()
        };
        power_card = power_card.child(kv_row(
            "dev-charger",
            "Charger",
            ch_desc,
            if ch.connected {
                palette.good
            } else {
                palette.text_secondary
            },
            palette,
        ));
    } else {
        power_card = power_card.child(
            text("Sampling IOKit battery & USB/Bluetooth topology...")
                .key("dev-loading")
                .font(text_style(10.5, 400.0, palette))
                .color(palette.text_secondary),
        );
    }

    // Also allow quick limit adjusters when enabled
    charge_limit.enabled = true;
    let mut down_cap = charge_limit;
    down_cap.limit_percent = down_cap.limit_percent.saturating_sub(5).max(50);
    let mut up_cap = charge_limit;
    up_cap.limit_percent = (up_cap.limit_percent + 5).min(100);
    power_card = power_card.child(
        row()
            .key("dev-charge-steppers")
            .w_full()
            .gap(4.0)
            .justify_between()
            .center_y()
            .child(
                text(format!(
                    "Charge Limit: {}% (Sail Δ{}% · Heat {}°C)",
                    data.preferences.charge_limit.limit_percent,
                    data.preferences.charge_limit.sailing_delta_percent,
                    data.preferences.charge_limit.heat_protection_celsius
                ))
                .key("dev-charge-info")
                .shrink()
                .min_w(0.0)
                .wrap()
                .font(text_style(10.0, 500.0, palette))
                .color(palette.text_secondary),
            )
            .child(
                row()
                    .key("dev-charge-btns")
                    .gap(4.0)
                    .child(action_chip(
                        "dev-cap-dn",
                        "-5%",
                        false,
                        None,
                        palette,
                        move |s| {
                            s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                value: down_cap,
                            });
                        },
                    ))
                    .child(action_chip(
                        "dev-cap-up",
                        "+5%",
                        false,
                        None,
                        palette,
                        move |s| {
                            s.apply_preference(ApplicationPreferenceChange::SetChargeLimit {
                                value: up_cap,
                            });
                        },
                    )),
            ),
    );
    root = root.child(power_card);

    // 2. Bluetooth Devices
    let bt_list = data
        .devices
        .as_ref()
        .map(|d| d.bluetooth.as_slice())
        .unwrap_or(&[]);
    let mut bt_card = card("dev-bt-card", palette).child(section_head(
        "dev-bt-head",
        format!("Bluetooth Devices ({})", bt_list.len()),
        None,
        palette,
    ));
    if bt_list.is_empty() {
        bt_card = bt_card.child(
            text("No paired Bluetooth accessories reported")
                .key("dev-bt-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (i, bt) in bt_list.iter().enumerate() {
            let mut item = col()
                .key(format!("dev-bt-{i}"))
                .w_full()
                .gap(4.0)
                .padding(7.0)
                .radius(7.0)
                .fill(palette.surface)
                .border(1.0, palette.card_border)
                .child(
                    row()
                        .key(format!("dev-bt-{i}-top"))
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(format!("{} · {}", bt.name, bt.device_type))
                                .key(format!("dev-bt-{i}-name"))
                                .font(text_style(10.5, 600.0, palette))
                                .color(palette.text),
                        )
                        .child(
                            row()
                                .key(format!("dev-bt-{i}-badges"))
                                .gap(4.0)
                                .center_y()
                                .child(
                                    text(
                                        bt.rssi
                                            .map(|r| format!("{r} dBm"))
                                            .unwrap_or_default(),
                                    )
                                    .key(format!("dev-bt-{i}-rssi"))
                                    .font(text_style(9.5, 400.0, palette))
                                    .color(palette.text_tertiary),
                                )
                                .child(
                                    el().key(format!("dev-bt-{i}-st")).child(
                                        Badge::new(if bt.connected {
                                            "Connected"
                                        } else {
                                            "Idle"
                                        })
                                        .variant(if bt.connected {
                                            BadgeVariant::Success
                                        } else {
                                            BadgeVariant::Neutral
                                        })
                                        .build(kit),
                                    ),
                                ),
                        ),
                );
            if let Some(pct) = bt.battery_percent {
                item = item.child(
                    el().key(format!("dev-bt-{i}-bat")).w_full().child(
                        Progress::new(Some((f32::from(pct) / 100.0).clamp(0.0, 1.0)))
                            .label("Battery")
                            .show_value()
                            .value_text(format!("{pct}%"))
                            .build(kit),
                    ),
                );
            }
            bt_card = bt_card.child(item);
        }
    }
    root = root.child(bt_card);

    // 3. USB Topology
    let usb_list = data
        .devices
        .as_ref()
        .map(|d| d.usb.as_slice())
        .unwrap_or(&[]);
    let mut usb_card = card("dev-usb-card", palette).child(section_head(
        "dev-usb-head",
        format!("USB Topology ({})", usb_list.len()),
        None,
        palette,
    ));
    if usb_list.is_empty() {
        usb_card = usb_card.child(
            text("No external USB devices connected")
                .key("dev-usb-empty")
                .font(text_style(10.0, 400.0, palette))
                .color(palette.text_tertiary),
        );
    } else {
        for (i, u) in usb_list.iter().enumerate() {
            let indent = "  ".repeat(usize::from(u.depth.min(6)));
            usb_card = usb_card.child(
                text(format!("{indent}↳ {}", u.name))
                    .key(format!("dev-usb-{i}"))
                    .font(text_style(10.0, 500.0, palette))
                    .color(palette.text_secondary),
            );
        }
    }
    root.child(usb_card)
}
