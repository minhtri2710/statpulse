#![cfg(any(debug_assertions, feature = "tooling"))]

use std::process::Command;

#[test]
fn rune_story_discovery_does_not_initialize_statpulse() {
    let output = Command::new(env!("CARGO_BIN_EXE_statpulse-rune"))
        .args(["--list-stories", "--json"])
        .env_remove("HOME")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stories: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(stories.is_array());
}

#[test]
fn standalone_scene_reaches_rune_window_validation_without_live_runtime() {
    let output = Command::new(env!("CARGO_BIN_EXE_statpulse-rune"))
        .args(["--scene", "not-a-statpulse-scene"])
        .env_remove("HOME")
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("no scene \"not-a-statpulse-scene\""),
        "{stderr}"
    );
}

#[cfg(unix)]
fn scene_elements(scene: &str) -> serde_json::Value {
    scene_elements_with_args(scene, &[])
}

#[cfg(unix)]
fn scene_elements_with_args(scene: &str, args: &[&str]) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_statpulse-rune"))
        .args(["--scene", scene, "--tree", "/dev/stdout"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[cfg(unix)]
fn scene_rect(tree: &serde_json::Value, key: &str) -> [f64; 4] {
    let rect = tree["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["key"] == key)
        .unwrap()["rect"]
        .as_array()
        .unwrap();
    [0, 1, 2, 3].map(|i| rect[i].as_f64().unwrap())
}

#[cfg(unix)]
#[test]
fn workspace_uses_aligned_gutters_and_equal_metric_columns() {
    let tree = scene_elements_with_args("home", &["--size", "560x650"]);
    let rect = |key| scene_rect(&tree, key);

    assert_eq!(rect("shell-rail")[2], 64.0);
    assert_eq!(rect("tab-home")[3], 40.0);
    assert_eq!(rect("shell-header")[3], 40.0);
    assert_eq!(rect("shell-brand")[0], rect("tab-view-home")[0]);
    let [x, y, width, height] = rect("bento-cpu");
    assert!((rect("bento-gpu")[0] - (x + width) - 8.0).abs() < 0.02);
    assert!((rect("bento-fan")[1] - (y + height) - 8.0).abs() < 0.02);
    for (top, bottom) in [
        ("bento-cpu", "bento-fan"),
        ("bento-gpu", "bento-net"),
        ("bento-mem", "bento-bat"),
    ] {
        let [top_x, _, top_width, _] = rect(top);
        let [bottom_x, _, bottom_width, _] = rect(bottom);
        assert_eq!(top_x, bottom_x);
        assert!((top_width - width).abs() < 0.02);
        assert_eq!(top_width, bottom_width);
    }
}

#[cfg(unix)]
#[test]
fn dashboard_grids_reflow_with_available_content_width() {
    let tiles = [
        "bento-cpu",
        "bento-gpu",
        "bento-mem",
        "bento-fan",
        "bento-net",
        "bento-bat",
    ];
    for (scene, widths) in [("home", [1, 2, 3]), ("island-expanded", [2, 2, 3])] {
        for (size, columns) in ["360x1350", "430x1350", "560x1350"].into_iter().zip(widths) {
            let tree = scene_elements_with_args(scene, &["--size", size]);
            let [gx, _, gw, _] = scene_rect(&tree, "home-metrics");
            let expected_width = (gw - 8.0 * (columns - 1) as f64) / columns as f64;
            for (i, key) in tiles.iter().enumerate() {
                let [x, y, w, _] = scene_rect(&tree, key);
                let expected_x = gx + (i % columns) as f64 * (expected_width + 8.0);
                assert!(
                    (x - expected_x).abs() <= 0.02,
                    "{scene} {size}: {key} in wrong column"
                );
                assert!((w - expected_width).abs() <= 0.02 && w >= 144.0);
                if i >= columns {
                    let [_, prev_y, _, prev_h] = scene_rect(&tree, tiles[i - columns]);
                    assert!(
                        y >= prev_y + prev_h + 7.98,
                        "{scene} {size}: {key} overlaps previous row"
                    );
                }
            }
        }
    }

    for (scene, grid, first, next) in [
        ("system", "sys-silicon-grid", "sp-cpu", "sp-ane"),
        (
            "design",
            "design-look-grid",
            "design-look-LiquidGlass",
            "design-look-Classic",
        ),
        ("island-expanded", "di-nav", "di-tab-home", "di-tab-network"),
    ] {
        let narrow = scene_elements_with_args(scene, &["--size", "360x1350"]);
        let wide = scene_elements_with_args(scene, &["--size", "560x1350"]);
        assert!(
            scene_rect(&narrow, next)[1] > scene_rect(&narrow, first)[1],
            "{grid} must wrap"
        );
        assert_eq!(
            scene_rect(&wide, next)[1],
            scene_rect(&wide, first)[1],
            "{grid} must share a row when wide"
        );
    }
}

#[cfg(unix)]
#[test]
fn system_storage_label_leaves_space_for_its_value() {
    let tree = scene_elements("system");
    let [label_x, _, label_width, _] = scene_rect(&tree, "sys-ssd-smart-lbl");
    let [value_x, ..] = scene_rect(&tree, "sys-ssd-smart-val");
    assert!(value_x - label_x - label_width >= 7.98);
}

#[cfg(unix)]
#[test]
fn dust_blast_status_wraps_at_compact_and_minimum_widths() {
    for (size, width) in [("430x650", 430.0), ("360x650", 360.0)] {
        let tree = scene_elements_with_args("fans-dust-status", &["--size", size]);
        let [banner_x, _, banner_width, banner_height] = scene_rect(&tree, "shell-status-banner");
        let [text_x, _, text_width, text_height] = scene_rect(&tree, "shell-status-msg");
        assert!(text_x >= banner_x && text_x + text_width <= banner_x + banner_width);
        assert!(banner_x + banner_width <= width);
        assert!(text_height > 24.0 && text_height < banner_height);
    }
}

#[cfg(unix)]
#[test]
fn thermal_history_title_clears_range_controls_at_minimum_width() {
    let tree = scene_elements_with_args("fans", &["--size", "360x650"]);
    let [_, title_y, _, title_height] = scene_rect(&tree, "fans-chart-head-title");
    for chip in ["win-2m", "win-1h", "win-24h", "win-7d", "win-rec"] {
        let [x, y, width, _] = scene_rect(&tree, chip);
        assert!(title_y + title_height <= y, "{chip} overlaps the title");
        assert!(x + width <= 360.0, "{chip} extends beyond the window");
    }
}

#[cfg(unix)]
#[test]
fn dashboard_controls_stay_inside_their_rows_at_minimum_width() {
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "home",
            &[
                ("home-util-strip", "home-health-btn"),
                ("home-hero-top", "home-thermals-badge"),
            ],
        ),
        (
            "ports",
            &[
                ("ports-filters-row", "ports-exposed-badge"),
                ("ports-filters-row", "ports-flt-hide-sys"),
                ("port-top-5432-3102", "port-ctr-5432"),
                ("port-top-5432-3102", "port-kill-5432"),
            ],
        ),
        (
            "system",
            &[
                ("sys-switches-row-1", "sw-desktop"),
                ("sys-cont-0", "sys-cont-0-stop"),
            ],
        ),
        ("devices", &[("dev-charge-steppers", "dev-cap-up")]),
        (
            "agents",
            &[
                ("appr-req-1-top", "appr-req-1-deny"),
                ("agents-llm-0", "agents-llm-0-stop"),
            ],
        ),
        (
            "awake",
            &[
                ("awake-presets-1", "awake-stop"),
                ("awake-focus-presets", "focus-stop"),
                ("awake-assert-0-top", "awake-assert-0-type"),
            ],
        ),
        (
            "settings",
            &[
                ("workspace-mode-options", "layout_dynamic_island"),
                ("set-tab-options", "set-tab-devices"),
                ("set-al-thresh-row", "set-al-d-up"),
                ("set-about-profiles", "set-prof-import"),
            ],
        ),
    ];
    for &(scene, controls) in cases {
        let tree = scene_elements_with_args(scene, &["--size", "360x650"]);
        for &(row, control) in controls {
            let [rx, ry, rw, rh] = scene_rect(&tree, row);
            let [x, y, w, h] = scene_rect(&tree, control);
            assert!(
                x >= rx && x + w <= rx + rw + 0.02,
                "{control} overflows {row} horizontally"
            );
            assert!(
                y >= ry && y + h <= ry + rh + 0.02,
                "{control} overflows {row} vertically"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn long_content_stays_readable_at_minimum_width() {
    let assert_inside = |tree: &serde_json::Value, container: &str, item: &str| {
        let [cx, cy, cw, ch] = scene_rect(tree, container);
        let [x, y, w, h] = scene_rect(tree, item);
        assert!(
            x >= cx && x + w <= cx + cw + 0.02,
            "{item} overflows {container} horizontally"
        );
        assert!(
            y >= cy && y + h <= cy + ch + 0.02,
            "{item} overflows {container} vertically"
        );
    };

    let system = scene_elements_with_args("system", &["--size", "360x1350"]);
    for i in 0..6 {
        let key = format!("sys-brew-pkg-{i}");
        let pill = system["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|element| element["key"] == key)
            .unwrap();
        assert_eq!(
            pill["role"], "status",
            "{key} should retain the badge's live role"
        );
        assert_inside(&system, "sys-brew-pkgs", &key);
        assert_inside(&system, &key, &format!("{key}-name"));
    }
    let [_, first_y, _, _] = scene_rect(&system, "sys-brew-pkg-0");
    let [_, last_y, _, last_height] = scene_rect(&system, "sys-brew-pkg-5");
    assert!(
        last_y > first_y && last_height > 20.0,
        "long package names must wrap"
    );

    let apps = scene_elements_with_args("apps", &["--size", "360x650"]);
    for item in [
        "apps-name-1",
        "apps-quit-1",
        "apps-cnt-1",
        "apps-paused-1",
        "apps-stats-1",
    ] {
        assert_inside(&apps, "apps-row-1-3180", item);
    }
    assert!(
        scene_rect(&apps, "apps-stats-1")[3] > 24.0,
        "process metadata must wrap"
    );

    let agents = scene_elements_with_args("agents", &["--size", "360x650"]);
    let [label_x, _, label_width, label_height] = scene_rect(&agents, "agents-bridge-srv-lbl");
    let [path_x, _, _, path_height] = scene_rect(&agents, "agents-bridge-srv-val");
    assert!(path_x - (label_x + label_width) >= 7.98);
    assert!(label_height < 20.0 && path_height > 24.0);
    assert_inside(&agents, "agents-bridge-srv", "agents-bridge-srv-val");

    let settings = scene_elements_with_args("settings", &["--size", "360x1350"]);
    for key in ["set-at-perf", "set-prom-en"] {
        let label = format!("{key}-lbl");
        let switch = format!("{key}-sw");
        let [label_x, _, label_width, _] = scene_rect(&settings, &label);
        let [switch_x, ..] = scene_rect(&settings, &switch);
        assert!(
            switch_x - (label_x + label_width) >= 7.98,
            "{key} has no label-to-switch gap"
        );
        assert_inside(&settings, key, &switch);
    }
}

#[cfg(unix)]
#[test]
fn home_prioritizes_attention_after_current_thermal_status() {
    for scene in ["home", "island-expanded"] {
        let tree = scene_elements(scene);
        let y = |key| scene_rect(&tree, key)[1];
        assert!(y("home-thermals") < y("home-attention"));
        assert!(y("home-attention") < y("home-metrics"));
    }
}

#[cfg(unix)]
#[test]
fn unavailable_and_stale_sources_explain_what_to_do() {
    for (scene, status, badge) in [
        ("home-no-smc", "home-temperature-status", "Unavailable"),
        ("fans-no-helper", "fans-helper-status", "Helper required"),
        ("network-stale", "net-source-status", "Stale"),
        ("network-stale", "net-wifi-source-status", "Stale"),
        ("network-stale", "net-tailscale-source-status", "Stale"),
        ("network-stale", "net-tunnel-source-status", "Stale"),
    ] {
        let tree = scene_elements(scene);
        let elements = tree["elements"].as_array().unwrap();
        let element = |suffix: &str| {
            let key = format!("{status}-{suffix}");
            elements.iter().find(|e| e["key"] == key).unwrap()
        };
        assert_eq!(element("badge")["text"], badge);
        assert!(
            element("reason")["text"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert_eq!(element("action")["role"], "button");
        if scene == "home-no-smc" {
            let footer = elements
                .iter()
                .find(|e| e["key"] == "shell-footer-smc-lbl")
                .unwrap();
            assert_eq!(footer["text"], "SMC: Limited");
        }
    }
}

#[cfg(unix)]
#[test]
fn settings_owns_the_named_workspace_choices() {
    let tree = scene_elements("settings");
    let elements = tree["elements"].as_array().unwrap();
    for (key, label) in [
        ("layout_comfortable", "Window"),
        ("layout_compact", "Compact Window"),
        ("layout_dynamic_island", "Dynamic Island"),
    ] {
        let element = elements.iter().find(|e| e["key"] == key).unwrap();
        assert_eq!(element["label"], label);
    }
}

#[cfg(unix)]
#[test]
fn island_notch_strip_aligns_wings_and_centers_bridge() {
    for (size, strip_w) in [("488x200", 488.0_f64), ("560x200", 560.0_f64)] {
        let tree = scene_elements_with_args("island-expanded", &["--size", size]);
        let rect = |key| scene_rect(&tree, key);
        let [_, strip_y, sw, strip_h] = rect("island-top-strip");
        assert!((sw - strip_w).abs() < 0.1, "{size}: strip width {sw}");
        let strip_mid_y = strip_y + strip_h / 2.0;

        let dot = rect("island-sev-dot");
        assert!(
            ((dot[1] + dot[3] / 2.0) - strip_mid_y).abs() < 0.1,
            "{size}: sev-dot not centered"
        );
        for i in 0..5 {
            let key = format!("di-wave-{i}");
            let bar = scene_rect(&tree, &key);
            assert!(
                ((bar[1] + bar[3] / 2.0) - strip_mid_y).abs() < 0.1,
                "{size}: di-wave-{i} not centered"
            );
        }

        let left_txt = rect("island-left-txt");
        let metrics = rect("island-metrics");
        assert!(
            (left_txt[1] - metrics[1]).abs() < 1.0,
            "{size}: wing text y mismatch {} vs {}",
            left_txt[1],
            metrics[1]
        );
        assert!(
            ((left_txt[1] + left_txt[3] / 2.0) - (metrics[1] + metrics[3] / 2.0)).abs() < 0.25,
            "{size}: wing text vertical center mismatch"
        );

        let gap = rect("island-notch-gap");
        let glow = rect("di-notch-glow");
        assert!(
            ((gap[0] + gap[2] / 2.0) - strip_w / 2.0).abs() < 0.1,
            "{size}: notch gap off-center {}",
            gap[0] + gap[2] / 2.0
        );
        assert!(
            ((glow[0] + glow[2] / 2.0) - strip_w / 2.0).abs() < 0.1,
            "{size}: notch glow off-center {}",
            glow[0] + glow[2] / 2.0
        );

        let left_wing = rect("island-left-wing");
        let right_wing = rect("island-right-wing");
        assert!(
            left_wing[0] + left_wing[2] <= gap[0] + 0.05,
            "{size}: left wing overlaps notch gap"
        );
        assert!(
            right_wing[0] >= gap[0] + gap[2] - 0.05,
            "{size}: right wing overlaps notch gap"
        );
        assert!(
            right_wing[0] + right_wing[2] <= strip_w - 12.0 + 0.05,
            "{size}: right wing overflows right padding ({})",
            right_wing[0] + right_wing[2]
        );
    }
}
