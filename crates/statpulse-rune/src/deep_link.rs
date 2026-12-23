use crate::navigation::AppTab;
use crate::shell::AppState;
use statpulse_core::application_preferences::contract::QuickSwitchId;
use statpulse_core::ports::list_listening_ports_fast;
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
            if let Some(target) = ports.into_iter().find(|item| item.port == port) {
                state.terminate_process(target.pid, target.process_name);
            } else if let Some(rt) = &state.runtime {
                rt.show_status(format!("No listening process found on port {port}."));
            }
        }),
        Some(Action::QuickSwitch(id)) => state.execute_quick_switch(id),
        Some(Action::ChargeTopUp) => state.spawn_rt(|rt| rt.charge_top_up()),
        Some(Action::PowerMode(mode)) => state.spawn_rt(move |rt| rt.change_power_mode(mode)),
        None => (),
    }
}

fn present(state: &mut AppState, tab: AppTab, action: impl FnOnce(&mut AppState) + Send + 'static) {
    let enabled = state
        .live
        .preferences
        .enabled_features
        .is_tab_enabled(tab.id());
    let navigate = move |state: &mut AppState| {
        state.set_tab(if enabled { tab } else { AppTab::Home });
        if enabled {
            action(state);
        }
    };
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
