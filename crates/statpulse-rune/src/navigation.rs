use statpulse_core::application_preferences::contract::EnabledFeatures;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppTab {
    Home,
    Fans,
    System,
    Apps,
    Network,
    Devices,
    Volume,
    Ports,
    Agents,
    Awake,
    Design,
    Settings,
}

impl AppTab {
    pub const ALL: [AppTab; 12] = [
        Self::Home,
        Self::Fans,
        Self::System,
        Self::Apps,
        Self::Network,
        Self::Devices,
        Self::Volume,
        Self::Ports,
        Self::Agents,
        Self::Awake,
        Self::Design,
        Self::Settings,
    ];

    pub const fn to_index(self) -> u8 {
        match self {
            Self::Home => 0,
            Self::Fans => 1,
            Self::System => 2,
            Self::Apps => 3,
            Self::Network => 4,
            Self::Devices => 5,
            Self::Volume => 6,
            Self::Ports => 7,
            Self::Agents => 8,
            Self::Awake => 9,
            Self::Design => 10,
            Self::Settings => 11,
        }
    }

    pub const fn from_index(idx: u8) -> Self {
        match idx {
            1 => Self::Fans,
            2 => Self::System,
            3 => Self::Apps,
            4 => Self::Network,
            5 => Self::Devices,
            6 => Self::Volume,
            7 => Self::Ports,
            8 => Self::Agents,
            9 => Self::Awake,
            10 => Self::Design,
            11 => Self::Settings,
            _ => Self::Home,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Fans => "fans",
            Self::System => "system",
            Self::Apps => "apps",
            Self::Network => "network",
            Self::Devices => "devices",
            Self::Volume => "volume",
            Self::Ports => "ports",
            Self::Agents => "agents",
            Self::Awake => "awake",
            Self::Design => "design",
            Self::Settings => "settings",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Fans => "Fans",
            Self::System => "System",
            Self::Apps => "Apps",
            Self::Network => "Network",
            Self::Devices => "Devices",
            Self::Volume => "Volume",
            Self::Ports => "Ports",
            Self::Agents => "Agents",
            Self::Awake => "Awake",
            Self::Design => "Design",
            Self::Settings => "Settings",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Fans => "Fans & Curve",
            Self::System => "System & Storage",
            Self::Apps => "Apps & Thermal Load",
            Self::Network => "Network & Speed",
            Self::Devices => "Devices & Power",
            Self::Volume => "Volume & Audio",
            Self::Ports => "Open Ports",
            Self::Agents => "AI Agents",
            Self::Awake => "Keep Awake",
            Self::Design => "Design Studio",
            Self::Settings => "Settings & Backup",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabCounts {
    pub fans: usize,
    pub apps: usize,
    pub ports: usize,
    pub agents: usize,
}

pub fn get_tab_badge(tab: AppTab, counts: TabCounts) -> Option<usize> {
    let n = match tab {
        AppTab::Fans => counts.fans,
        AppTab::Apps => counts.apps,
        AppTab::Ports => counts.ports,
        AppTab::Agents => counts.agents,
        _ => 0,
    };
    (n > 0).then_some(n)
}

pub fn filter_enabled_tabs(enabled: &EnabledFeatures) -> Vec<AppTab> {
    AppTab::ALL
        .into_iter()
        .filter(|tab| enabled.is_tab_enabled(tab.id()))
        .collect()
}

pub fn resolve_active_tab(current: AppTab, enabled: &EnabledFeatures) -> AppTab {
    if enabled.is_tab_enabled(current.id()) {
        current
    } else {
        AppTab::Home
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_keeps_home_and_settings_and_filters_disabled_tabs() {
        let features = EnabledFeatures {
            fans: false,
            agents: false,
            ..EnabledFeatures::default()
        };
        let tabs = filter_enabled_tabs(&features);
        assert!(tabs.contains(&AppTab::Home));
        assert!(tabs.contains(&AppTab::Settings));
        assert!(!tabs.contains(&AppTab::Fans));
        assert!(!tabs.contains(&AppTab::Agents));
        assert_eq!(resolve_active_tab(AppTab::Fans, &features), AppTab::Home);
        assert_eq!(resolve_active_tab(AppTab::Ports, &features), AppTab::Ports);
    }

    #[test]
    fn tab_badges_match_navigation_rules() {
        let counts = TabCounts {
            fans: 2,
            apps: 0,
            ports: 5,
            agents: 1,
        };
        assert_eq!(get_tab_badge(AppTab::Fans, counts), Some(2));
        assert_eq!(get_tab_badge(AppTab::Apps, counts), None);
        assert_eq!(get_tab_badge(AppTab::Ports, counts), Some(5));
        assert_eq!(get_tab_badge(AppTab::Agents, counts), Some(1));
        assert_eq!(get_tab_badge(AppTab::Home, counts), None);
    }
}
