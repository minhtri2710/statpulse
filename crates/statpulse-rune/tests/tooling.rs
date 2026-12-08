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
