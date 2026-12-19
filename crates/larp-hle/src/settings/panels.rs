//! Host-only F10 settings. Share the existing PanelScale target's live,
//! out-of-block routing. The key selects the individual panel property.

use super::{Setting, Target, When, layer_default};
use larp_game::settings::{Choice, Page};
use larp_gpu::overlay::{self, PanelPosition};

macro_rules! percentages {
    ($($n:literal),+) => {
        &[$(Choice { text: concat!(stringify!($n), "%"), value: $n as f64 / 100.0 }),+]
    };
}

pub(super) const EXTRA: &[Setting] = &[
    Setting {
        key: "panel_position",
        page: Page::Picture,
        label: "Performance overlay position",
        about: "Choose which corner of the screen shows F9.",
        target: Target::PanelScale,
        choices: &[
            Choice { text: "top-left", value: PanelPosition::TopLeft as u32 as f64 },
            Choice { text: "top-right", value: PanelPosition::TopRight as u32 as f64 },
            Choice { text: "bottom-left", value: PanelPosition::BottomLeft as u32 as f64 },
            Choice { text: "bottom-right", value: PanelPosition::BottomRight as u32 as f64 },
        ],
        when: When::Now,
        env: Some("LARP_PANEL_POSITION"),
    },
    Setting {
        key: "menu_scale",
        page: Page::Picture,
        label: "Settings menu size",
        about: "Resize the F10 menu and its text. The menu stays centered.",
        target: Target::PanelScale,
        choices: percentages!(75, 80, 85, 90, 95, 100, 105, 110, 115, 125, 150, 175, 200),
        when: When::Now,
        env: Some("LARP_MENU_SCALE"),
    },
    Setting {
        key: "overlay_opacity",
        page: Page::Picture,
        label: "Overlay opacity",
        about: "Lower values show more of the game behind F9, F10 and notices. Text stays solid.",
        target: Target::PanelScale,
        choices: percentages!(40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100),
        when: When::Now,
        env: Some("LARP_OVERLAY_OPACITY"),
    },
    Setting {
        key: "language", page: Page::Picture, label: "Language",
        about: "Display language for F10 and overlay panels.", target: Target::PanelScale,
        choices: &[Choice { text: "auto", value: 0.0 }, Choice { text: "en", value: 1.0 }, Choice { text: "de", value: 2.0 }, Choice { text: "fr", value: 3.0 }, Choice { text: "pl", value: 4.0 }, Choice { text: "tr", value: 5.0 }, Choice { text: "zh-CN", value: 6.0 }, Choice { text: "zh-TW", value: 7.0 }, Choice { text: "es", value: 8.0 }, Choice { text: "pt-BR", value: 9.0 }, Choice { text: "ru", value: 10.0 }, Choice { text: "it", value: 11.0 }, Choice { text: "ko", value: 12.0 }, Choice { text: "ja", value: 13.0 }, Choice { text: "ar", value: 14.0 }],
        when: When::Now, env: Some("LARP_LANGUAGE"),
    },
    Setting {
        key: "panel_opacity", page: Page::Picture, label: "F9 background opacity",
        about: "Set F9 opacity or inherit shared overlay opacity.", target: Target::PanelScale,
        choices: &[Choice { text: "auto", value: 0.0 }, Choice { text: "25%", value: 25.0 }, Choice { text: "40%", value: 40.0 }, Choice { text: "50%", value: 50.0 }, Choice { text: "65%", value: 65.0 }, Choice { text: "75%", value: 75.0 }, Choice { text: "85%", value: 85.0 }, Choice { text: "90%", value: 90.0 }, Choice { text: "95%", value: 95.0 }, Choice { text: "100%", value: 100.0 }],
        when: When::Now, env: None,
    },
    Setting {
        key: "menu_opacity", page: Page::Picture, label: "F10 background opacity",
        about: "Set F10 opacity or inherit shared overlay opacity.", target: Target::PanelScale,
        choices: &[Choice { text: "auto", value: 0.0 }, Choice { text: "25%", value: 25.0 }, Choice { text: "40%", value: 40.0 }, Choice { text: "50%", value: 50.0 }, Choice { text: "65%", value: 65.0 }, Choice { text: "75%", value: 75.0 }, Choice { text: "85%", value: 85.0 }, Choice { text: "90%", value: 90.0 }, Choice { text: "95%", value: 95.0 }, Choice { text: "100%", value: 100.0 }],
        when: When::Now, env: None,
    },
    Setting {
        key: "hud_colour", page: Page::Picture, label: "Accent colour",
        about: "Set the accent colour for F9 and F10.", target: Target::PanelScale,
        choices: &[Choice { text: "orange", value: 0.0 }, Choice { text: "blue", value: 1.0 }, Choice { text: "green", value: 2.0 }, Choice { text: "purple", value: 3.0 }, Choice { text: "red", value: 4.0 }, Choice { text: "white", value: 5.0 }],
        when: When::Now, env: None,
    },
    Setting {
        key: "gpu_temp", page: Page::Picture, label: "GPU temperature",
        about: "Show GPU temperature when available.", target: Target::PanelScale,
        choices: &[Choice { text: "off", value: 0.0 }, Choice { text: "on", value: 1.0 }],
        when: When::Now, env: None,
    },
    Setting {
        key: "gpu_watts", page: Page::Picture, label: "GPU power",
        about: "Show GPU power when available.", target: Target::PanelScale,
        choices: &[Choice { text: "off", value: 0.0 }, Choice { text: "on", value: 1.0 }],
        when: When::Now, env: None,
    },
    Setting {
        key: "perf_overlay", page: Page::Picture, label: "Performance overlay",
        about: "Press F9 to cycle overlay modes.", target: Target::PanelScale,
        choices: &[Choice { text: "off", value: 0.0 }, Choice { text: "simple", value: 1.0 }, Choice { text: "full", value: 2.0 }],
        when: When::Now, env: Some("LARP_PERF_OVERLAY"),
    },
];

pub(super) fn apply(def: &Setting, value: Option<f64>) {
    let value = value.unwrap_or_else(|| {
        def.choices.iter().find(|c| Some(c.text) == layer_default(def)).unwrap().value
    });
    let percent = (value * 100.0).round() as u32;
    match def.key {
        "language" => larp_core::i18n::set_language(if value == 0.0 { None } else { Some(def.choices[value as usize].text) }),
        "perf_overlay" => overlay::perf::set_size(overlay::perf::Size::of(value as u32)),
        "panel_opacity" => overlay::ask_hud_option(overlay::HudOption::PanelOpacity, value as u32),
        "menu_opacity" => overlay::ask_hud_option(overlay::HudOption::MenuOpacity, value as u32),
        "hud_colour" => overlay::ask_hud_option(overlay::HudOption::Accent, value as u32),
        "gpu_temp" => overlay::ask_hud_option(overlay::HudOption::Temperature, value as u32),
        "gpu_watts" => overlay::ask_hud_option(overlay::HudOption::Power, value as u32),
        "panel_position" => overlay::ask_panel_position(PanelPosition::from_index(value as u32)),
        "overlay_opacity" => overlay::ask_overlay_opacity(percent),
        "menu_scale" => overlay::ask_menu_scale(percent),
        "panel_scale" => overlay::ask_panel_scale(percent),
        _ => unreachable!("unknown panel property"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{parse, parse_panel_scale_env};

    #[test]
    fn percentage_ranges_and_all_file_choices_are_unambiguous() {
        for def in EXTRA {
            assert_eq!(parse(def, "default"), Some(None));
            assert_eq!(parse(def, "unknown"), None);
            assert!(def.choices.iter().any(|c| Some(c.text) == layer_default(def)));
            for (i, choice) in def.choices.iter().enumerate() {
                assert_eq!(parse(def, choice.text), Some(Some(i)));
            }
            if def.key == "panel_position" {
                assert_eq!(parse(def, "middle"), None);
                continue;
            }
            if !matches!(def.key, "menu_scale" | "overlay_opacity") { continue; }
            let (lo, hi) = if def.key == "menu_scale" { (75, 200) } else { (40, 100) };
            for n in lo..=hi {
                let factor = f64::from(n) / 100.0;
                for text in [format!("{n}"), format!("{n}%"), factor.to_string()] {
                    assert_eq!(parse_panel_scale_env(&text, lo, hi), Some(factor));
                }
                assert_eq!(parse(def, &format!("{n}%")).is_some(), n % 5 == 0 && (n <= 115 || n % 25 == 0));
            }
            for text in [format!("{}%", lo - 1), format!("{}", hi + 1), "NaN".into(), "inf".into()] {
                assert_eq!(parse_panel_scale_env(&text, lo, hi), None);
            }
        }
    }
}
