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
