use rune::Color;
use rune_motion::srgb_decode;
use statpulse_core::application_preferences::contract::{ChartPalette, LayoutDensity, PopoverLook};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookPalette {
    pub bg: Color,
    pub rail: Color,
    pub surface: Color,
    pub card: Color,
    pub border: Color,
    pub card_border: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_tertiary: Color,
    pub accent: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
    pub uses_glass_material: bool,
    pub pill_buttons: bool,
    pub mono_font: bool,
}

impl LookPalette {
    pub fn island_oled(mut self) -> Self {
        self.bg = hex(0x000000);
        self.rail = hex(0x090A0F);
        self.surface = hex(0x11131C);
        self.card = hex(0x0C0E15);
        self.border = rgba(255, 255, 255, 0.14);
        self.card_border = rgba(255, 255, 255, 0.08);
        self.uses_glass_material = false;
        self
    }
}

#[allow(dead_code)]
pub fn scale_alpha(color: Color, factor: f32) -> Color {
    Color {
        a: (color.a * factor).clamp(0.0, 1.0),
        ..color
    }
}

pub fn hex(rgb: u32) -> Color {
    rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 1.0)
}

pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color {
        r: srgb_decode(r as f32 / 255.0),
        g: srgb_decode(g as f32 / 255.0),
        b: srgb_decode(b as f32 / 255.0),
        a,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThermalLoad {
    Cool,
    Warm,
    Hot,
}

impl ThermalLoad {
    pub fn from_cpu_celsius(cpu: Option<f64>) -> Self {
        match cpu {
            Some(c) if c >= 80.0 => Self::Hot,
            Some(c) if c >= 60.0 => Self::Warm,
            _ => Self::Cool,
        }
    }
}

pub fn look_name(look: PopoverLook) -> &'static str {
    match look {
        PopoverLook::LiquidGlass => "Liquid Glass",
        PopoverLook::Classic => "Classic",
        PopoverLook::TrafficLight => "Traffic Light",
        PopoverLook::ThermalAmber => "Thermal Amber",
        PopoverLook::Terminal => "Terminal",
        PopoverLook::Blueprint => "Blueprint",
        PopoverLook::Pill => "Pill",
        PopoverLook::Neon => "Neon",
        PopoverLook::Sunset => "Sunset",
        PopoverLook::Badge => "Badge",
        PopoverLook::Mint => "Mint",
        PopoverLook::Bold => "Bold",
        PopoverLook::Catppuccin => "Catppuccin Mocha",
        PopoverLook::TokyoNight => "Tokyo Night",
        PopoverLook::Nord => "Nord Frost",
        PopoverLook::Gruvbox => "Gruvbox Dark",
        PopoverLook::RosePine => "Rosé Pine",
        PopoverLook::Dracula => "Dracula",
    }
}

pub fn all_looks() -> &'static [PopoverLook] {
    &[
        PopoverLook::LiquidGlass,
        PopoverLook::Classic,
        PopoverLook::TrafficLight,
        PopoverLook::ThermalAmber,
        PopoverLook::Terminal,
        PopoverLook::Blueprint,
        PopoverLook::Pill,
        PopoverLook::Neon,
        PopoverLook::Sunset,
        PopoverLook::Badge,
        PopoverLook::Mint,
        PopoverLook::Bold,
        PopoverLook::Catppuccin,
        PopoverLook::TokyoNight,
        PopoverLook::Nord,
        PopoverLook::Gruvbox,
        PopoverLook::RosePine,
        PopoverLook::Dracula,
    ]
}

pub fn palette_for(
    look: PopoverLook,
    chart_palette: ChartPalette,
    thermal_load: ThermalLoad,
) -> LookPalette {
    let mut palette = match look {
        PopoverLook::LiquidGlass => LookPalette {
            bg: rgba(13, 17, 27, 0.94),
            rail: rgba(9, 12, 20, 0.96),
            surface: rgba(29, 39, 59, 0.78),
            card: rgba(19, 26, 41, 0.86),
            border: rgba(255, 255, 255, 0.14),
            card_border: rgba(255, 255, 255, 0.08),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x22D3EE),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: true,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Classic => LookPalette {
            bg: hex(0x1F2124),
            rail: hex(0x18191C),
            surface: hex(0x26292D),
            card: hex(0x232528),
            border: hex(0x34373C),
            card_border: hex(0x2C2F33),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0xF0A36B),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::TrafficLight => {
            let (border, accent) = match thermal_load {
                ThermalLoad::Cool => (hex(0x32363E), hex(0x9EA2A9)),
                ThermalLoad::Warm => (rgba(251, 191, 36, 0.42), hex(0xFBBF24)),
                ThermalLoad::Hot => (rgba(244, 63, 94, 0.50), hex(0xF43F5E)),
            };
            LookPalette {
                bg: hex(0x1C1E22),
                rail: hex(0x15171A),
                surface: hex(0x25282E),
                card: hex(0x212429),
                border,
                card_border: hex(0x2A2D34),
                text: hex(0xE9EAEC),
                text_secondary: hex(0x9EA2A9),
                text_tertiary: hex(0xC3C6CB),
                accent,
                good: hex(0x9AD48A),
                warn: hex(0xF0B35A),
                bad: hex(0xE5484D),
                uses_glass_material: false,
                pill_buttons: false,
                mono_font: false,
            }
        }
        PopoverLook::ThermalAmber => LookPalette {
            bg: hex(0x1B1614),
            rail: hex(0x14100E),
            surface: hex(0x29201B),
            card: hex(0x231B17),
            border: rgba(240, 163, 107, 0.25),
            card_border: rgba(240, 163, 107, 0.13),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0xF0A36B),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Terminal => LookPalette {
            bg: hex(0x0B100D),
            rail: hex(0x070B08),
            surface: hex(0x111C16),
            card: hex(0x0E1712),
            border: rgba(74, 222, 128, 0.28),
            card_border: rgba(74, 222, 128, 0.15),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x4ADE80),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: true,
        },
        PopoverLook::Blueprint => LookPalette {
            bg: hex(0x0C182C),
            rail: hex(0x081222),
            surface: hex(0x132542),
            card: rgba(15, 31, 56, 0.85),
            border: rgba(56, 189, 248, 0.32),
            card_border: rgba(56, 189, 248, 0.18),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x38BDF8),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Pill => LookPalette {
            bg: hex(0x161B26),
            rail: hex(0x11151E),
            surface: hex(0x1F2738),
            card: hex(0x1B2230),
            border: rgba(96, 165, 250, 0.25),
            card_border: rgba(96, 165, 250, 0.13),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x60A5FA),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: true,
            mono_font: false,
        },
        PopoverLook::Neon => LookPalette {
            bg: hex(0x0F101A),
            rail: hex(0x0A0B12),
            surface: hex(0x191A2E),
            card: hex(0x141524),
            border: rgba(232, 121, 249, 0.34),
            card_border: rgba(34, 211, 238, 0.20),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x22D3EE),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Sunset => LookPalette {
            bg: hex(0x1E1419),
            rail: hex(0x160E12),
            surface: hex(0x2C1C23),
            card: hex(0x25171D),
            border: rgba(251, 113, 133, 0.28),
            card_border: rgba(251, 146, 60, 0.16),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0xFB7185),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Badge => LookPalette {
            bg: hex(0x1B1D24),
            rail: hex(0x14161B),
            surface: hex(0x252834),
            card: hex(0x20232D),
            border: rgba(129, 140, 248, 0.28),
            card_border: rgba(129, 140, 248, 0.15),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x818CF8),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Mint => LookPalette {
            bg: hex(0x111C19),
            rail: hex(0x0C1412),
            surface: hex(0x182924),
            card: hex(0x15231F),
            border: rgba(52, 211, 153, 0.26),
            card_border: rgba(52, 211, 153, 0.14),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0x34D399),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Bold => LookPalette {
            bg: hex(0x121215),
            rail: hex(0x0B0B0D),
            surface: hex(0x1E1E24),
            card: hex(0x18181D),
            border: hex(0x484A52),
            card_border: hex(0x33353D),
            text: hex(0xE9EAEC),
            text_secondary: hex(0x9EA2A9),
            text_tertiary: hex(0xC3C6CB),
            accent: hex(0xFACC15),
            good: hex(0x9AD48A),
            warn: hex(0xF0B35A),
            bad: hex(0xE5484D),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Catppuccin => LookPalette {
            bg: hex(0x1E1E2E),
            rail: hex(0x181825),
            surface: hex(0x313244),
            card: hex(0x242536),
            border: rgba(137, 180, 250, 0.34),
            card_border: rgba(180, 190, 254, 0.16),
            text: hex(0xCDD6F4),
            text_secondary: hex(0xA6ADC8),
            text_tertiary: hex(0xBAC2DE),
            accent: hex(0x89B4FA),
            good: hex(0xA6E3A1),
            warn: hex(0xF9E2AF),
            bad: hex(0xF38BA8),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::TokyoNight => LookPalette {
            bg: hex(0x1A1B26),
            rail: hex(0x16161E),
            surface: hex(0x24283B),
            card: hex(0x1F2335),
            border: rgba(122, 162, 247, 0.34),
            card_border: rgba(122, 162, 247, 0.18),
            text: hex(0xC0CAF5),
            text_secondary: hex(0x9296B0),
            text_tertiary: hex(0xA9B1D6),
            accent: hex(0x7AA2F7),
            good: hex(0x9ECE6A),
            warn: hex(0xE0AF68),
            bad: hex(0xF7768E),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Nord => LookPalette {
            bg: hex(0x2E3440),
            rail: hex(0x242933),
            surface: hex(0x3B4252),
            card: hex(0x333947),
            border: rgba(136, 192, 208, 0.32),
            card_border: rgba(216, 222, 233, 0.14),
            text: hex(0xECEFF4),
            text_secondary: hex(0xABB5C4),
            text_tertiary: hex(0xD8DEE9),
            accent: hex(0x88C0D0),
            good: hex(0xA3BE8C),
            warn: hex(0xEBCB8B),
            bad: hex(0xBF616A),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Gruvbox => LookPalette {
            bg: hex(0x1D2021),
            rail: hex(0x17191A),
            surface: hex(0x32302F),
            card: hex(0x282828),
            border: rgba(250, 189, 47, 0.30),
            card_border: rgba(235, 219, 178, 0.14),
            text: hex(0xEBDBB2),
            text_secondary: hex(0xA89984),
            text_tertiary: hex(0xD5C4A1),
            accent: hex(0xFABD2F),
            good: hex(0xB8BB26),
            warn: hex(0xFE8019),
            bad: hex(0xFB4934),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::RosePine => LookPalette {
            bg: hex(0x191724),
            rail: hex(0x14121D),
            surface: hex(0x26233A),
            card: hex(0x1F1D2E),
            border: rgba(156, 207, 216, 0.30),
            card_border: rgba(235, 188, 186, 0.14),
            text: hex(0xE0DEF4),
            text_secondary: hex(0x908CAA),
            text_tertiary: hex(0xC4C1DB),
            accent: hex(0x9CCFD8),
            good: hex(0x31748F),
            warn: hex(0xF6C177),
            bad: hex(0xEB6F92),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
        PopoverLook::Dracula => LookPalette {
            bg: hex(0x282A36),
            rail: hex(0x21222C),
            surface: hex(0x343746),
            card: hex(0x2C2F3E),
            border: rgba(189, 147, 249, 0.36),
            card_border: rgba(248, 248, 242, 0.12),
            text: hex(0xF8F8F2),
            text_secondary: hex(0x9AA2C5),
            text_tertiary: hex(0xCFD4EC),
            accent: hex(0xBD93F9),
            good: hex(0x50FA7B),
            warn: hex(0xFFB86C),
            bad: hex(0xFF5555),
            uses_glass_material: false,
            pill_buttons: false,
            mono_font: false,
        },
    };

    match chart_palette {
        ChartPalette::Default => {}
        ChartPalette::OkabeIto => {
            palette.accent = hex(0x56B4E9);
            palette.good = hex(0x009E73);
            palette.warn = hex(0xE69F00);
            palette.bad = hex(0xD55E00);
        }
        ChartPalette::Monochrome => {
            palette.accent = hex(0xE2E8F0);
            palette.good = hex(0xCBD5E1);
            palette.warn = hex(0x94A3B8);
            palette.bad = hex(0xF8FAFC);
        }
    }

    palette
}

pub fn layout_window_size(density: LayoutDensity) -> (f32, f32) {
    match density {
        LayoutDensity::Comfortable => (460.0, 720.0),
        LayoutDensity::Compact => (430.0, 650.0),
        LayoutDensity::DynamicIsland => (560.0, 680.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn secondary_text_meets_minimum_contrast_on_dark_theme_surfaces() {
        let luminance = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        for &look in all_looks() {
            for load in [ThermalLoad::Cool, ThermalLoad::Warm, ThermalLoad::Hot] {
                let p = palette_for(look, ChartPalette::Default, load);
                for p in [p, p.island_oled()] {
                    for surface in [p.bg, p.rail, p.card, p.surface] {
                        for text in [p.text_secondary, p.text_tertiary] {
                            let ratio = (luminance(text) + 0.05) / (luminance(surface) + 0.05);
                            assert!(ratio >= 4.5, "{look:?}: contrast {ratio}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn all_18_looks_resolve_distinct_palettes() {
        let looks = all_looks();
        assert_eq!(looks.len(), 18);
        let mut names = HashSet::new();
        let mut fingerprints = HashSet::new();
        for &look in looks {
            assert!(names.insert(look_name(look)));
            let p = palette_for(look, ChartPalette::Default, ThermalLoad::Cool);
            assert!(p.bg.a > 0.0 && p.text.a > 0.0 && p.accent.a > 0.0);
            let fp = (
                p.bg.r.to_bits(),
                p.bg.g.to_bits(),
                p.bg.b.to_bits(),
                p.accent.r.to_bits(),
                p.accent.g.to_bits(),
                p.accent.b.to_bits(),
            );
            assert!(
                fingerprints.insert(fp),
                "duplicate fingerprint for {look:?}"
            );
        }
    }

    #[test]
    fn traffic_light_look_reacts_to_thermal_load() {
        let cool = palette_for(
            PopoverLook::TrafficLight,
            ChartPalette::Default,
            ThermalLoad::Cool,
        );
        let warm = palette_for(
            PopoverLook::TrafficLight,
            ChartPalette::Default,
            ThermalLoad::Warm,
        );
        let hot = palette_for(
            PopoverLook::TrafficLight,
            ChartPalette::Default,
            ThermalLoad::Hot,
        );
        assert_ne!(cool.accent, warm.accent);
        assert_ne!(warm.accent, hot.accent);
    }
}
