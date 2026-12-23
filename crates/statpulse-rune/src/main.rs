mod deep_link;
mod icons;
mod island;
mod navigation;
mod runtime;
mod shell;
mod shortcuts;
mod theme;
mod tray;
mod views;
#[cfg(target_os = "macos")]
mod window_frame;
mod workspace;

use crate::navigation::AppTab;
use crate::runtime::{StatPulseRuntime, headless_fixture};
use crate::shell::{AppState, on_key, view};
use crate::theme::layout_window_size;
use rune::{App, AppSpec, CloseResponse, ColorScheme, MacWindowOptions, Tray, WindowOptions};
use statpulse_core::app_update::{self, UpdateOffer};
use statpulse_core::application_preferences::contract::LayoutDensity;
use std::sync::{Arc, Mutex};

type SceneEntry = (&'static str, fn(&mut AppState));

static SCENES: &[SceneEntry] = &[
    ("home", |s| s.active_tab = AppTab::Home),
    ("home-no-smc", |s| {
        s.live.telemetry.as_mut().unwrap().temperatures =
            statpulse_core::hardware_telemetry::contract::Availability::Unavailable {
                reason: "SMC access is unavailable.".into(),
            };
    }),
    ("home-health", |s| {
        s.active_tab = AppTab::Home;
        s.show_health_report = true;
    }),
    ("fans", |s| s.active_tab = AppTab::Fans),
    ("fans-dust-status", |s| {
        s.active_tab = AppTab::Fans;
        s.live.status_message = Some(
            "Dust Blast could not start: The fan control helper is not registered. Install the helper from the packaged StatPulse app and try again.".into(),
        );
    }),
    ("fans-no-helper", |s| {
        s.active_tab = AppTab::Fans;
        s.live.fan_actuation_status =
            statpulse_core::hardware_telemetry::contract::FanActuationStatus::NotRegistered;
    }),
    ("system", |s| s.active_tab = AppTab::System),
    ("apps", |s| s.active_tab = AppTab::Apps),
    ("network", |s| s.active_tab = AppTab::Network),
    ("network-stale", |s| {
        s.active_tab = AppTab::Network;
        let net = &mut s.live.extras.as_mut().unwrap().network;
        let old_sample = Some(Ok(
            statpulse_core::clock::now_unix_ms().saturating_sub(120_000)
        ));
        net.wifi_sample = old_sample;
        net.tunnel_sample = old_sample;
        net.tailscale_sample = old_sample;
        net.counter_sample = old_sample;
        let sample = &mut s.live.history_samples[3];
        sample.net_down_kbps = None;
        sample.net_up_kbps = None;
    }),
    ("ports", |s| s.active_tab = AppTab::Ports),
    ("devices", |s| s.active_tab = AppTab::Devices),
    ("volume", |s| s.active_tab = AppTab::Volume),
    ("agents", |s| s.active_tab = AppTab::Agents),
    ("awake", |s| s.active_tab = AppTab::Awake),
    ("design", |s| s.active_tab = AppTab::Design),
    ("settings", |s| s.active_tab = AppTab::Settings),
    ("command-palette", |s| s.cmd_palette_open = true),
    ("island-pill", |s| s.island_preview = true),
    ("island-expanded", |s| {
        s.live.preferences.layout_density = LayoutDensity::DynamicIsland;
        s.active_tab = AppTab::Home;
        s.island_expanded = true;
    }),
    ("update-modal", |s| {
        s.live.update_offer = Some(UpdateOffer {
            version: "1.9.0".into(),
            name: "StatPulse v1.9.0 — Native Rune Engine".into(),
            body: "- Native Metal UI & CoreText rendering\n- Dynamic Island alerts\n- Lower idle footprint"
                .into(),
            published_at: Some("2026-12-08T12:00:00Z".into()),
            release_url: "https://github.com/minhtri2710/statpulse/releases/tag/v1.9.0".into(),
        });
        s.update_modal_open = true;
    }),
];

fn main() {
    let awaiting_history_handoff = app_update::capture_launch_marker();
    if statpulse_core::mcp::maybe_handle_cli_args() {
        return;
    }

    let use_fixture = rune::is_headless()
        || (cfg!(any(debug_assertions, feature = "tooling"))
            && std::env::args().any(|arg| arg == "--scene"));
    let open_on_launch = use_fixture || std::env::args().any(|arg| arg == "--open");
    let runtime = if use_fixture {
        None
    } else {
        match StatPulseRuntime::initialize(awaiting_history_handoff) {
            Ok(rt) => {
                rt.window_visible
                    .store(open_on_launch, std::sync::atomic::Ordering::SeqCst);
                Some(rt)
            }
            Err(err) => {
                eprintln!("statpulse-rune: failed to initialize runtime: {err}");
                std::process::exit(1);
            }
        }
    };

    let initial_live = runtime
        .as_ref()
        .map(|rt| rt.snapshot_live())
        .unwrap_or_else(headless_fixture);
    let is_island_mode = initial_live.preferences.layout_density == LayoutDensity::DynamicIsland;
    let open_normal_window =
        open_normal_window_on_launch(use_fixture, open_on_launch, is_island_mode);
    if let Some(rt) = &runtime {
        rt.window_visible
            .store(open_normal_window, std::sync::atomic::Ordering::SeqCst);
    }
    let initial_size = layout_window_size(initial_live.preferences.layout_density);

    let init_rt = runtime.clone();
    let window_rt = runtime.clone();
    let init_live = initial_live.clone();
    let mut app = App::new(AppSpec {
        min_size: Some((360.0, 480.0)),
        on_key: Some(on_key),
        scenes: SCENES,
        ..AppSpec::new(
            "StatPulse",
            initial_size,
            || AppState::new(None, headless_fixture(), true),
            view,
        )
    })
    .init(move || {
        let mut st = AppState::new(init_rt.clone(), init_live.clone(), use_fixture);
        st.window_visible = open_normal_window;
        st
    })
    .accessory()
    .color_scheme(ColorScheme::Dark)
    .keep_running()
    .release_gpu_when_closed()
    .wheel_glide(true)
    .trackpad_momentum(true)
    .on_focus(|s, focused, _| {
        if !focused && s.cmd_palette_open {
            views::command_palette::close(s);
        }
    })
    .on_open_url(deep_link::open)
    .on_window(move |window| {
        if let Some(rt) = &window_rt {
            let tray_frame = rt.tray_open_frame.lock().unwrap().take();
            #[cfg(target_os = "macos")]
            window_frame::remember(window, tray_frame.is_none());
            if let Some(frame) = tray_frame {
                window.set_outer_frame(frame.position, frame.size);
            }
        }
    })
    .on_placement(|s, placement, _| {
        if let Some(rt) = &s.runtime
            && !placement.minimized
            && !placement.full_screen
            && placement.content_size.0 > 0
            && placement.content_size.1 > 0
        {
            rt.normal_window_size
                .lock()
                .unwrap()
                .remember(placement.logical_content_size());
        }
        false
    })
    .macos_window(MacWindowOptions::default().corner_radius(14.0).shadow(true))
    .window_options(WindowOptions {
        transparent: true,
        borderless: true,
        resizable: true,
        min_size: Some((360.0, 480.0)),
        visible: open_normal_window,
        ..Default::default()
    })
    .on_close_request(|s, _tx| {
        s.hide_normal_window();
        CloseResponse::Close
    });

    if !open_normal_window {
        app = app.windowless();
    }

    let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));
    if let Some(rt) = &runtime {
        let handle = app.handle();
        let mut tray_ready = true;
        if initial_live.preferences.layout_density != LayoutDensity::DynamicIsland {
            match tray::build_tray(rt, handle.clone(), &tray_slot) {
                Ok(tray) => *tray_slot.lock().unwrap() = Some(tray),
                Err(err) => {
                    eprintln!("statpulse-rune: tray unavailable: {err}");
                    tray_ready = false;
                }
            }
        }
        rt.attach_ui(handle.clone(), tray_slot.clone());
        let island_handle = app.overlay(
            island::build_overlay_spec(),
            AppState::new(Some(rt.clone()), initial_live, false),
        );
        rt.attach_island(island_handle.clone());
        let ih_for_state = island_handle.clone();
        island_handle.update(move |st, tx| {
            st.island_handle = Some(ih_for_state);
            if open_on_launch && is_island_mode {
                tx.animated();
                st.expand_island();
            }
        });
        if tray_ready {
            app_update::native_ready();
            let runtime = rt.clone();
            handle.update(move |_, _| {
                std::thread::spawn(
                    move || match app_update::ui_ready(awaiting_history_handoff) {
                        Ok(()) if awaiting_history_handoff => runtime.accept_history_handoff(),
                        Ok(()) => {}
                        Err(error) => {
                            eprintln!("statpulse-rune: {error}");
                            std::process::exit(1);
                        }
                    },
                );
            });
        }
    }

    app.run();

    if let Some(rt) = &runtime {
        rt.shutdown();
    }
    drop(tray_slot.lock().unwrap().take());
}

fn open_normal_window_on_launch(
    use_fixture: bool,
    open_on_launch: bool,
    is_island_mode: bool,
) -> bool {
    use_fixture || (open_on_launch && !is_island_mode)
}

#[cfg(test)]
mod tests {
    use super::open_normal_window_on_launch;

    #[test]
    fn island_open_launch_does_not_create_the_normal_window() {
        assert!(!open_normal_window_on_launch(false, true, true));
        assert!(open_normal_window_on_launch(false, true, false));
        assert!(open_normal_window_on_launch(true, true, true));
    }
}
