fn main() {
    // Release validation uses the build's version and canonical bundle identity.
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../package.json")).expect("valid package.json");
    let version = manifest["version"].as_str().expect("package.json version");
    println!("cargo:rerun-if-changed=../package.json");
    println!("cargo:rustc-env=STATPULSE_VERSION={version}");
    let config: serde_json::Value =
        serde_json::from_str(include_str!("tauri.conf.json")).expect("valid tauri.conf.json");
    let identifier = config["identifier"]
        .as_str()
        .expect("Tauri bundle identifier");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rustc-env=STATPULSE_BUNDLE_ID={identifier}");

    tauri_build::build();
}
