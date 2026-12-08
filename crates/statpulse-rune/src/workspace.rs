use statpulse_core::application_preferences::contract::LayoutDensity;

pub const TITLE: &str = "Workspace Mode";

pub const MODES: &[Mode] = &[
    Mode {
        id: "layout_comfortable",
        label: "Window",
        density: LayoutDensity::Comfortable,
    },
    Mode {
        id: "layout_compact",
        label: "Compact Window",
        density: LayoutDensity::Compact,
    },
    Mode {
        id: "layout_dynamic_island",
        label: "Dynamic Island",
        density: LayoutDensity::DynamicIsland,
    },
];

pub struct Mode {
    pub id: &'static str,
    pub label: &'static str,
    pub density: LayoutDensity,
}

pub fn opens_window(
    previous: LayoutDensity,
    next: LayoutDensity,
    island_expanded: bool,
    window_visible: bool,
) -> bool {
    previous == LayoutDensity::DynamicIsland
        && next != LayoutDensity::DynamicIsland
        && island_expanded
        && !window_visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use LayoutDensity::{Comfortable, Compact, DynamicIsland};

    #[test]
    fn leaving_an_expanded_island_opens_a_hidden_window_for_either_preset() {
        for next in [Comfortable, Compact] {
            assert!(opens_window(DynamicIsland, next, true, false));
            assert!(!opens_window(DynamicIsland, next, false, false));
            assert!(!opens_window(DynamicIsland, next, true, true));
        }
        assert!(!opens_window(DynamicIsland, DynamicIsland, true, false));
        assert!(!opens_window(Comfortable, DynamicIsland, false, true));
    }
}
