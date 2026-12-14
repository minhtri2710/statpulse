use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::{LookPalette, ThermalLoad, all_looks, look_name, palette_for};
use crate::tray::MENU_BAR_STYLES;
use crate::views::{
    CONTROL_RADIUS, DETAIL_SIZE, SPACE_MD, action_chip, card, page, responsive_grid, section_head,
    text_style,
};
use rune::{El, el, row, text};
use rune_kit::{ControlSize, Kit, Switch};
use statpulse_core::application_preferences::contract::{
    ApplicationPreferenceChange, ChartPalette, TemperatureUnit,
};

const CHOICE_PADDING_Y: f32 = 6.0;
const CHOICE_TILE_MIN_WIDTH: f32 = 144.0;

pub fn render(_s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let prefs = &data.preferences;
    let load = ThermalLoad::from_cpu_celsius(data.cpu_celsius());

    // 1. Popover Looks
    let looks = all_looks();
    let mut look_card = card("design-look-card", palette).child(section_head(
        "design-look-head",
        format!("Popover Look ({})", look_name(prefs.popover_look)),
        None,
        palette,
    ));

    let mut looks_grid = responsive_grid("design-look-grid", CHOICE_TILE_MIN_WIDTH);
    for &look in looks {
        let active = prefs.popover_look == look;
        let p = palette_for(look, prefs.chart_palette, load);
        let name = look_name(look);
        looks_grid = looks_grid.child(
            row()
                .key(format!("design-look-{look:?}"))
                .label(format!("Switch popover look to {name}"))
                .min_w(0.0)
                .gap(6.0)
                .px(SPACE_MD)
                .py(CHOICE_PADDING_Y)
                .center_y()
                .radius(CONTROL_RADIUS)
                .fill(if active {
                    palette.accent.alpha(0.18)
                } else {
                    palette.surface
                })
                .border(
                    1.0,
                    if active {
                        palette.accent
                    } else {
                        palette.card_border
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut AppState| {
                    s.apply_preference(ApplicationPreferenceChange::SetPopoverLook { value: look });
                })
                .child(
                    row()
                        .key(format!("design-swatches-{look:?}"))
                        .gap(2.0)
                        .center_y()
                        .child(
                            el().key(format!("design-sw-bg-{look:?}"))
                                .size(8.0, 12.0)
                                .radius(3.0)
                                .fill(p.bg)
                                .border(0.5, palette.card_border),
                        )
                        .child(
                            el().key(format!("design-sw-card-{look:?}"))
                                .size(8.0, 12.0)
                                .radius(3.0)
                                .fill(p.card)
                                .border(0.5, palette.card_border),
                        )
                        .child(
                            el().key(format!("design-sw-acc-{look:?}"))
                                .size(8.0, 12.0)
                                .radius(3.0)
                                .fill(p.accent),
                        ),
                )
                .child(
                    text(if active {
                        format!("✓ {name}")
                    } else {
                        name.to_string()
                    })
                    .key(format!("design-look-lbl-{look:?}"))
                    .min_w(0.0)
                    .shrink()
                    .wrap()
                    .font(text_style(
                        DETAIL_SIZE,
                        if active { 600.0 } else { 500.0 },
                        palette,
                    ))
                    .color(if active {
                        palette.text
                    } else {
                        palette.text_secondary
                    }),
                ),
        );
    }
    look_card = look_card.child(looks_grid);

    // 2. Menu Bar Style + Traffic Light Menu Bar
    let traffic = prefs.traffic_light_menu_bar;
    let mut tray_card = card("design-tray-card", palette)
        .child(section_head(
            "design-tray-head",
            "Menu Bar Style",
            None,
            palette,
        ))
        .child(
            row()
                .key("design-traffic-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Traffic-light thermal tint in menu bar")
                        .key("design-traffic-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    el().key("design-traffic-sw").child(
                        Switch::new(traffic)
                            .label("Traffic-light menu bar")
                            .hide_label()
                            .control_size(ControlSize::Mini)
                            .on_toggle(move |s: &mut AppState| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetTrafficLightMenuBar {
                                        value: !traffic,
                                    },
                                );
                            })
                            .build(kit),
                    ),
                ),
        );

    let mut styles_grid = responsive_grid("design-mbs-grid", CHOICE_TILE_MIN_WIDTH);
    for &(id, label, style) in MENU_BAR_STYLES {
        let active = prefs.menu_bar_style == style;
        styles_grid = styles_grid.child(
            el().key(format!("design-mbs-{id}"))
                .label(format!("Switch menu bar style to {label}"))
                .min_w(0.0)
                .center_y()
                .px(SPACE_MD)
                .py(CHOICE_PADDING_Y)
                .radius(CONTROL_RADIUS)
                .fill(if active {
                    palette.accent.alpha(0.18)
                } else {
                    palette.surface
                })
                .border(
                    1.0,
                    if active {
                        palette.accent
                    } else {
                        palette.card_border
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut AppState| {
                    s.apply_preference(ApplicationPreferenceChange::SetMenuBarStyle {
                        value: style,
                    });
                })
                .child(
                    text(label)
                        .key(format!("design-mbs-{id}-lbl"))
                        .wrap()
                        .font(text_style(
                            DETAIL_SIZE,
                            if active { 600.0 } else { 500.0 },
                            palette,
                        ))
                        .color(if active {
                            palette.text
                        } else {
                            palette.text_secondary
                        }),
                ),
        );
    }
    tray_card = tray_card.child(styles_grid);

    // 3. Chart Palette and Temperature Unit
    let layout_card = card("design-layout-card", palette)
        .child(section_head(
            "design-layout-head",
            "Layout, Charts & Island",
            None,
            palette,
        ))
        .child(
            row()
                .key("design-chart-pal-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Charts")
                        .key("design-chart-pal-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    row()
                        .key("design-chart-pal-btns")
                        .gap(4.0)
                        .child(action_chip(
                            "pal-def",
                            "Default",
                            prefs.chart_palette == ChartPalette::Default,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChartPalette {
                                    value: ChartPalette::Default,
                                });
                            },
                        ))
                        .child(action_chip(
                            "pal-oi",
                            "Okabe-Ito",
                            prefs.chart_palette == ChartPalette::OkabeIto,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChartPalette {
                                    value: ChartPalette::OkabeIto,
                                });
                            },
                        ))
                        .child(action_chip(
                            "pal-mono",
                            "Mono",
                            prefs.chart_palette == ChartPalette::Monochrome,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(ApplicationPreferenceChange::SetChartPalette {
                                    value: ChartPalette::Monochrome,
                                });
                            },
                        )),
                ),
        )
        .child(action_chip(
            "design-workspace-settings",
            "Workspace Mode Settings…",
            false,
            None,
            palette,
            |s| s.set_tab(crate::navigation::AppTab::Settings),
        ))
        .child(
            row()
                .key("design-unit-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Temperature Unit")
                        .key("design-unit-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    row()
                        .key("design-unit-btns")
                        .gap(4.0)
                        .child(action_chip(
                            "unit-c",
                            "°C",
                            prefs.temperature_unit == TemperatureUnit::Celsius,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetTemperatureUnit {
                                        value: TemperatureUnit::Celsius,
                                    },
                                );
                            },
                        ))
                        .child(action_chip(
                            "unit-f",
                            "°F",
                            prefs.temperature_unit == TemperatureUnit::Fahrenheit,
                            None,
                            palette,
                            |s| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetTemperatureUnit {
                                        value: TemperatureUnit::Fahrenheit,
                                    },
                                );
                            },
                        )),
                ),
        );

    page("design-root")
        .child(look_card)
        .child(tray_card)
        .child(layout_card)
}
