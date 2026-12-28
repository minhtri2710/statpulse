# StatPulse architecture

## Workspace

- [`statpulse-rune`](../crates/statpulse-rune/) is the native macOS app. Rune renders the dashboard and the Dynamic Island. The shell dispatches actions through `StatPulseRuntime`, which publishes Rust state to the dashboard, overlay, and tray.
- [`statpulse-core`](../crates/statpulse-core/) owns Hardware telemetry snapshots, Thermal policy, Application preferences, telemetry history, the CLI/MCP server, and macOS services. The app uses its Rust types directly. [`CONTEXT.md`](../CONTEXT.md) defines the domain terms.
- [`fan-actuation-daemon`](../crates/statpulse-core/src/bin/fan-actuation-daemon.rs) is a separate privileged executable built from the core crate. Its Unix socket accepts commands only from the active console user. A lease restores System Auto if the client stops heartbeating.
- [`extensions/raycast-statpulse`](../extensions/raycast-statpulse/) is distributed independently and uses the installed CLI and `statpulse://` deep links, not the desktop application's internal Rust types.

## Native runtime

The runtime samples hardware, applies Thermal policy, enforces charge limits through the helper, and updates history and the tray. Visible dashboards collect tab-scoped system extras (`ExtrasSections`), the collapsed pill uses the lighter collector, and CLI/MCP requests full extras. `ProfileFiles` atomically persists preferences and policy under `~/Library/Application Support/com.statpulse.app`. The telemetry contracts explicitly distinguish `available`, `not_present`, and `unavailable`; hardware control must not use invented readings.

The app runs as a macOS accessory (`LSUIElement`), and the menu bar icon supplies dashboard placement and access to Workspace Mode. Rune overlays host the Dynamic Island without using a separate process. The updater verifies and stages the replacement bundle and waits for a native startup acknowledgment before committing the replacement.

## macOS distribution

[`scripts/build-rune-dmg.sh`](../scripts/build-rune-dmg.sh) builds the app and helper for Apple Silicon and Intel, merges the slices, signs the app, and verifies the bundle. [`packaging/macos`](../packaging/macos/) contains the icon, app plist, and helper installation resources.

The bundle preserves `StatPulse.app`, identifier `com.statpulse.app`, and executable `Contents/MacOS/statpulse`. The uninstalled helper and installer resources are under `Contents/Resources/fan-actuation/`. Administrator authorization is required to install the helper at `/Library/PrivilegedHelperTools/com.statpulse.fan-actuation` and the plist at `/Library/LaunchDaemons/com.statpulse.fan-actuation.plist`.

[CI](../.github/workflows/ci.yml) checks formatting, lints, and tests the workspace. The [release workflow](../.github/workflows/build-macos.yml) builds and uploads the universal DMG and app archive using ad-hoc signing (see [ADR-0007](adr/0007-adhoc-release-signing-and-update-trust.md) for the release signing and updater trust model). Update cask versions and checksums only after the corresponding release asset is published.
