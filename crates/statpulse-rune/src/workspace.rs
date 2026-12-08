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
