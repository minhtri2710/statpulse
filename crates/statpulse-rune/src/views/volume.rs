use crate::runtime::LiveData;
use crate::shell::AppState;
use crate::theme::LookPalette;
use crate::views::{action_chip, card, page, section_head, text_style};
use rune::{El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, ControlSize, Kit, Slider, Switch};
use statpulse_core::application_preferences::contract::ApplicationPreferenceChange;

pub fn render(s: &AppState, data: &LiveData, palette: &LookPalette, kit: &Kit) -> El {
    let Some(extras) = &data.extras else {
        return card("vol-loading", palette).child(
            text("Reading CoreAudio devices and levels...")
                .key("vol-loading-txt")
                .font(text_style(11.0, 400.0, palette))
                .color(palette.text_secondary),
        );
    };

    let audio = &extras.audio;
    let out_vol = s.audio_out_vol.unwrap_or(audio.output_volume);
    let in_vol = s.audio_in_vol.unwrap_or(audio.input_volume);
    let muted = audio.output_muted;
    let in_muted = audio.input_muted;
    let auto_duck = data.preferences.auto_duck_media_on_call;

    let mut root = page("volume-root");

    // 1. Master Output + Input + Privacy + Auto-duck
    let mut privacy_row = row().key("vol-privacy-row").gap(6.0).center_y();
    if let Some(app) = &audio.mic_in_use_by {
        privacy_row = privacy_row.child(
            el().key("vol-mic-active-badge").child(
                Badge::new(format!("Mic: {app}"))
                    .variant(BadgeVariant::Warning)
                    .build(kit),
            ),
        );
    }
    if audio.camera_in_use {
        privacy_row = privacy_row.child(
            el().key("vol-cam-active-badge").child(
                Badge::new("Camera On")
                    .variant(BadgeVariant::Danger)
                    .build(kit),
            ),
        );
    }

    let master_card = card("vol-master-card", palette)
        .child(section_head(
            "vol-master-head",
            "System Audio & Mic",
            Some(privacy_row),
            palette,
        ))
        .child(
            row()
                .key("vol-out-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text("Output")
                        .key("vol-out-lbl")
                        .font(text_style(10.5, 600.0, palette))
                        .color(palette.text),
                )
                .child(
                    el().key("vol-out-slider").grow(1.0).min_w(0.0).child(
                        Slider::new("vol-slider-out", f32::from(out_vol))
                            .range(0.0..=100.0)
                            .step(2.0)
                            .control_size(ControlSize::Mini)
                            .fill()
                            .label("Output volume")
                            .hide_label()
                            .value_text(format!("{out_vol}%"))
                            .on_change(|s: &mut AppState, val, done| {
                                let v = val.round().clamp(0.0, 100.0) as u8;
                                s.audio_out_vol = Some(v);
                                if done {
                                    s.set_audio_volume(Some(v), None, None);
                                }
                            })
                            .build(kit),
                    ),
                )
                .child(action_chip(
                    "vol-out-mute",
                    if muted {
                        "Unmute".into()
                    } else {
                        format!("{out_vol}%")
                    },
                    muted,
                    if muted { Some(palette.bad) } else { None },
                    palette,
                    move |s| s.set_audio_volume(None, None, Some(!muted)),
                )),
        )
        .child(
            row()
                .key("vol-in-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text("Input")
                        .key("vol-in-lbl")
                        .font(text_style(10.5, 600.0, palette))
                        .color(palette.text),
                )
                .child(
                    el().key("vol-in-slider").grow(1.0).min_w(0.0).child(
                        Slider::new("vol-slider-in", f32::from(in_vol))
                            .range(0.0..=100.0)
                            .step(2.0)
                            .control_size(ControlSize::Mini)
                            .fill()
                            .label("Input gain")
                            .hide_label()
                            .value_text(format!("{in_vol}%"))
                            .on_change(|s: &mut AppState, val, done| {
                                let v = val.round().clamp(0.0, 100.0) as u8;
                                s.audio_in_vol = Some(v);
                                if done {
                                    s.set_audio_volume(None, Some(v), None);
                                }
                            })
                            .build(kit),
                    ),
                )
                .child(action_chip(
                    "vol-in-mute",
                    if in_muted { "Mic Muted" } else { "Mute Mic" },
                    in_muted,
                    if in_muted { Some(palette.warn) } else { None },
                    palette,
                    |s| s.toggle_mic_mute(),
                )),
        )
        .child(
            row()
                .key("vol-duck-row")
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Auto-duck media on call / mic active")
                        .key("vol-duck-lbl")
                        .font(text_style(10.0, 500.0, palette))
                        .color(palette.text_secondary),
                )
                .child(
                    el().key("vol-duck-sw").child(
                        Switch::new(auto_duck)
                            .label("Auto-duck media")
                            .hide_label()
                            .control_size(ControlSize::Mini)
                            .on_toggle(move |s: &mut AppState| {
                                s.apply_preference(
                                    ApplicationPreferenceChange::SetAutoDuckMediaOnCall {
                                        value: !auto_duck,
                                    },
                                );
                            })
                            .build(kit),
                    ),
                ),
        );
    root = root.child(master_card);

    // 2. Now Playing
    if let Some(np) = &audio.now_playing {
        let play_label = if np.playing { "Pause" } else { "Play" };
        root = root.child(
            card("vol-np-card", palette)
                .child(section_head(
                    "vol-np-head",
                    "Now Playing",
                    Some(
                        el().key("vol-np-app")
                            .child(Badge::new(&np.app).variant(BadgeVariant::Accent).build(kit)),
                    ),
                    palette,
                ))
                .child(
                    row()
                        .key("vol-np-body")
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            col()
                                .key("vol-np-meta")
                                .gap(1.0)
                                .child(
                                    text(&np.title)
                                        .key("vol-np-title")
                                        .font(text_style(11.0, 600.0, palette))
                                        .color(palette.text),
                                )
                                .child(
                                    text(&np.artist)
                                        .key("vol-np-artist")
                                        .font(text_style(9.5, 400.0, palette))
                                        .color(palette.text_secondary),
                                ),
                        )
                        .child(
                            row()
                                .key("vol-np-ctrls")
                                .gap(4.0)
                                .child(action_chip("np-prev", "Prev", false, None, palette, |s| {
                                    s.control_media_playback("previous");
                                }))
                                .child(action_chip(
                                    "np-toggle",
                                    play_label,
                                    np.playing,
                                    Some(palette.accent),
                                    palette,
                                    |s| s.control_media_playback("playpause"),
                                ))
                                .child(action_chip("np-next", "Next", false, None, palette, |s| {
                                    s.control_media_playback("next");
                                })),
                        ),
                ),
        );
    }

    // 3. Output & Input Devices
    let mut out_card = card("vol-out-devs-card", palette).child(section_head(
        "vol-out-devs-head",
        format!("Output Devices ({})", audio.output_devices.len()),
        None,
        palette,
    ));
    for dev in &audio.output_devices {
        let did = dev.id;
        out_card = out_card.child(action_chip(
            format!("vol-out-dev-{did}"),
            if dev.is_default_output {
                format!("● {}", dev.name)
            } else {
                dev.name.clone()
            },
            dev.is_default_output,
            Some(palette.accent),
            palette,
            move |s| s.set_audio_device(did, "output"),
        ));
    }

    let mut in_card = card("vol-in-devs-card", palette).child(section_head(
        "vol-in-devs-head",
        format!("Input Devices ({})", audio.input_devices.len()),
        None,
        palette,
    ));
    for dev in &audio.input_devices {
        let did = dev.id;
        in_card = in_card.child(action_chip(
            format!("vol-in-dev-{did}"),
            if dev.is_default_input {
                format!("● {}", dev.name)
            } else {
                dev.name.clone()
            },
            dev.is_default_input,
            Some(palette.accent),
            palette,
            move |s| s.set_audio_device(did, "input"),
        ));
    }
    root = root.child(out_card).child(in_card);

    // 4. Per-App Audio Mixer
    if audio.mixer_supported {
        let mut mixer_card = card("vol-mixer-card", palette).child(section_head(
            "vol-mixer-head",
            format!("Per-App Mixer ({})", audio.app_sessions.len()),
            None,
            palette,
        ));
        if audio.app_sessions.is_empty() {
            mixer_card = mixer_card.child(
                text("No active per-app CoreAudio taps detected")
                    .key("vol-mixer-empty")
                    .font(text_style(10.0, 400.0, palette))
                    .color(palette.text_tertiary),
            );
        } else {
            for (idx, app) in audio.app_sessions.iter().enumerate() {
                let pct = (app.volume * 100.0).round().clamp(0.0, 100.0);
                let pid = app.pid;
                let obj = app.object_id;
                let app_muted = app.muted;
                let app_vol = app.volume;
                mixer_card = mixer_card.child(
                    row()
                        .key(format!("vol-app-{idx}-{}", app.pid))
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(
                            text(&app.name)
                                .key(format!("vol-app-{idx}-name"))
                                .font(text_style(10.0, 600.0, palette))
                                .color(palette.text),
                        )
                        .child(
                            el().key(format!("vol-app-{idx}-sl"))
                                .grow(1.0)
                                .min_w(0.0)
                                .child(
                                    Slider::new(format!("app-vol-{pid}-{obj}"), pct)
                                        .range(0.0..=100.0)
                                        .step(5.0)
                                        .control_size(ControlSize::Mini)
                                        .fill()
                                        .label(app.name.clone())
                                        .hide_label()
                                        .value_text(format!("{pct:.0}%"))
                                        .on_change(move |s: &mut AppState, val, done| {
                                            if done {
                                                s.set_app_audio_volume(
                                                    pid,
                                                    obj,
                                                    (val / 100.0).clamp(0.0, 1.0),
                                                    app_muted,
                                                );
                                            }
                                        })
                                        .build(kit),
                                ),
                        )
                        .child(action_chip(
                            format!("vol-app-{idx}-mute"),
                            if app_muted { "Muted" } else { "Mute" },
                            app_muted,
                            if app_muted { Some(palette.warn) } else { None },
                            palette,
                            move |s| s.set_app_audio_volume(pid, obj, app_vol, !app_muted),
                        )),
                );
            }
        }
        root = root.child(mixer_card);
    }

    root
}
