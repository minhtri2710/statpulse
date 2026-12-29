use crate::navigation::AppTab;
use crate::shell::AppState;
use statpulse_core::application_preferences::contract::QuickSwitchId;
use statpulse_core::ports::{ListeningPort, list_listening_ports_fast};
use statpulse_core::thermal_policy::contract::ThermalPolicyMode;

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Open(AppTab),
    Fan(ThermalPolicyMode),
    DustBlast,
    Awake(bool, Option<u64>),
    Mic,
    KillPort(u16),
    QuickSwitch(QuickSwitchId),
    ChargeTopUp,
    PowerMode(&'static str),
}

fn parse(raw: &str) -> Option<Action> {
    let rest = raw.trim().strip_prefix("statpulse://")?.trim_matches('/');
    let (action, arg) = rest.split_once('/').unwrap_or((rest, ""));
    let arg = arg.trim();
    match action.to_ascii_lowercase().as_str() {
        "open" => AppTab::ALL
            .into_iter()
            .find(|tab| tab.id() == arg)
            .map(Action::Open),
        "fan" => ThermalPolicyMode::parse_preset_arg(arg)
            .ok()
            .map(Action::Fan),
        "dust-blast" => Some(Action::DustBlast),
        "awake" => match arg.to_ascii_lowercase().as_str() {
            "off" | "0" => Some(Action::Awake(false, None)),
            "always" | "on" | "" => Some(Action::Awake(true, None)),
            "30m" => Some(Action::Awake(true, Some(1800))),
            "1h" => Some(Action::Awake(true, Some(3600))),
            "2h" => Some(Action::Awake(true, Some(7200))),
            _ => None,
        },
        "mic" if arg.eq_ignore_ascii_case("toggle") || arg.is_empty() => Some(Action::Mic),
        "kill-port" => arg.parse().ok().map(Action::KillPort),
        "quick-switch" => QuickSwitchId::from_id(arg).map(Action::QuickSwitch),
        "charge-topup" => Some(Action::ChargeTopUp),
        "power-mode" => ["low", "auto", "high"]
            .into_iter()
            .find(|mode| mode.eq_ignore_ascii_case(arg))
            .map(Action::PowerMode),
        _ => None,
    }
}

pub fn open(state: &mut AppState, url: &str, _: &mut rune::Tx) {
    match parse(url) {
        Some(Action::Open(tab)) => present(state, tab, |_| {}),
        Some(Action::Fan(mode)) => state.select_thermal_mode(mode),
        Some(Action::DustBlast) => present(state, AppTab::Fans, AppState::start_dust_blast),
        Some(Action::Awake(enabled, duration)) => state.set_keep_awake(enabled, duration),
        Some(Action::Mic) => state.toggle_mic_mute(),
        Some(Action::KillPort(port)) => present(state, AppTab::Ports, move |state| {
            // The live port list is emptied while the UI is hidden.
            let ports = list_listening_ports_fast().unwrap_or_default();
            match only_listener(ports, port) {
                Ok(target) => {
                    state.terminate_process(target.pid, target.start_sec, target.process_name)
                }
                Err(message) => {
                    if let Some(rt) = &state.runtime {
                        rt.show_status(message);
                    }
                }
            }
        }),
        Some(Action::QuickSwitch(id @ QuickSwitchId::EmptyTrash)) => {
            present(state, AppTab::System, move |s| s.execute_quick_switch(id));
        }
        Some(Action::QuickSwitch(id)) => state.execute_quick_switch(id),
        Some(Action::ChargeTopUp) => state.spawn_rt(|rt| rt.charge_top_up()),
        Some(Action::PowerMode(mode)) => {
            let show_devices = navigation(state, AppTab::Devices, |_| {});
            state.spawn_rt(move |rt| {
                change_power_mode(
                    || rt.change_power_mode(mode),
                    || rt.present_deep_link(show_devices),
                );
                // A window opened just now has not received the message yet.
                rt.push_live_to_ui();
                // After the message: reading the mode is slow if pmset hangs.
                rt.refresh_devices();
            });
        }
        None => (),
    }
}

/// The link opens no window by itself, so a failure has to show its message.
fn change_power_mode(change: impl FnOnce() -> bool, show_message: impl FnOnce()) {
    if !change() {
        show_message();
    }
}

fn only_listener(ports: Vec<ListeningPort>, port: u16) -> Result<ListeningPort, String> {
    let mut listeners = ports.into_iter().filter(|item| item.port == port);
    let target = listeners
        .next()
        .ok_or_else(|| format!("No listening process found on port {port}."))?;
    if listeners.any(|item| item.pid != target.pid) {
        return Err(format!(
            "Several processes listen on port {port}. Choose one in the list."
        ));
    }
    Ok(target)
}

fn navigation(
    state: &AppState,
    tab: AppTab,
    action: impl FnOnce(&mut AppState) + Send + 'static,
) -> impl FnOnce(&mut AppState) + Send + 'static {
    let enabled = state
        .live
        .preferences
        .enabled_features
        .is_tab_enabled(tab.id());
    move |state: &mut AppState| {
        state.set_tab(if enabled { tab } else { AppTab::Home });
        if enabled {
            action(state);
        }
    }
}

fn present(state: &mut AppState, tab: AppTab, action: impl FnOnce(&mut AppState) + Send + 'static) {
    let navigate = navigation(state, tab, action);
    if let Some(rt) = &state.runtime {
        rt.present_deep_link(navigate);
    } else {
        navigate(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_power_mode_change_shows_its_message() {
        for changed in [true, false] {
            let mut shown = false;
            change_power_mode(|| changed, || shown = true);
            assert_eq!(shown, !changed);
        }
    }

    #[test]
    fn kill_port_never_guesses_between_listeners() {
        let listener = |port: u16, pid: u32| ListeningPort {
            port,
            pid,
            process_name: format!("server-{pid}"),
            bind_address: "127.0.0.1".into(),
            is_exposed: false,
            is_system: false,
            project_path: None,
            launcher: None,
            container_name: None,
            start_sec: 0,
        };
        let ports = vec![listener(3000, 10), listener(8080, 20), listener(8080, 21)];
        assert_eq!(only_listener(ports.clone(), 3000).unwrap().pid, 10);
        assert!(only_listener(ports.clone(), 8080).is_err());
        assert!(only_listener(ports, 9000).is_err());
    }

    #[test]
    fn parses_legacy_statpulse_urls() {
        for (path, expected) in [
            ("open/ports", Action::Open(AppTab::Ports)),
            (
                "fan/performance",
                Action::Fan(ThermalPolicyMode::Performance),
            ),
            ("dust-blast", Action::DustBlast),
            ("awake/1h", Action::Awake(true, Some(3600))),
            ("mic/toggle", Action::Mic),
            ("kill-port/3000", Action::KillPort(3000)),
            ("charge-topup", Action::ChargeTopUp),
            ("power-mode/HIGH", Action::PowerMode("high")),
        ] {
            assert_eq!(parse(&format!("statpulse://{path}")), Some(expected));
        }
        for url in [
            "https://example.com",
            "statpulse://open/unknown",
            "statpulse://power-mode/invalid",
        ] {
            assert_eq!(parse(url), None);
        }
    }
}
