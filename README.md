# StatPulse — macOS System, Developer & Thermal Monitor 🚀

A high-performance, ultra-lightweight menu bar application for monitoring macOS hardware thermals, per-core temperatures, fan speeds, memory pressure & Apple Silicon DRAM bandwidth, APFS storage, listening TCP ports, AI coding agent sessions, network throughput, connected devices, and controlling fan curves on macOS.

Built with **Rust and the native Rune UI toolkit**, with a built-in **CLI & MCP Server (`--mcp`)**.

---

## 📥 Installation

### Via Homebrew (macOS)
```bash
brew install minhtri2710/tap/statpulse
```

### Manual Download
Download the latest `.dmg` installer from [GitHub Releases](https://github.com/minhtri2710/statpulse/releases).

**Upgrading from v1.3.0 to v1.3.1+:** Export your profile from Settings before replacing the app, then import it in the new version to keep preferences and thermal rules. The bundle ID (`com.statpulse.app`) uses a separate data directory; the old one is not moved or deleted. If your MCP client uses the old executable path, copy the new configuration from Agents.

**Upgrading from the Tauri app to Rune:** Run `brew upgrade --cask statpulse` or replace `StatPulse.app` from [GitHub Releases](https://github.com/minhtri2710/statpulse/releases). The app identifier, data directory, CLI path, and fan helper service are unchanged.

---

## ⚡ Key Features

- 🌡️ **Real-Time Hardware Telemetry**: Accurate CPU (Apple Silicon P/E Cores & Intel), GPU, and Battery metrics.
- 💻 **Per-Core Thermal Breakdown**: View individual core temperatures (`P-Core`, `E-Core`, `GPU Cluster`).
- 💨 **Smart Thermal Control**:
  - **System Auto**: Default Apple SMC thermal control.
  - **Quiet Profile**: Ultra-quiet fan acoustic curve ($50^\circ\text{C} - 85^\circ\text{C}$).
  - **Performance Profile**: Aggressive thermal dissipation ($40^\circ\text{C} - 75^\circ\text{C}$).
  - **Custom Sensor Rules**: Target specific sensors (e.g. `P-Core 1`, `GPU Core`, or `Hottest Component`) with custom temperature triggers and Min/Max Fan RPM %.
- 📈 **Real-Time Temp History Sparkline**: Native charts track temperature trends over time.
- ⚡ **Battery, Power & Memory Bandwidth Telemetry**: Real-time wattage draw (W), Apple Silicon Unified Memory Bandwidth (GB/s) via `IOReport` (`AMC Stats`), APFS `Strict Free` vs. `Purgeable` disk breakdown, battery percentage, temperature, and cycle count via macOS `IOKit` (`IOPowerSources`, `AppleSmartBattery`, and `AppleSmartBatteryPack` fallback).
- 📌 **Native Menu Bar, Dynamic Island & Dockless Accessory App**: Runs as a macOS Menu Bar utility (`LSUIElement` / `ActivationPolicy::Accessory`), automatically hiding from Dock and `Cmd + Tab` switcher, positioning its popover window directly below the **StatPulse** tray icon (or as a multi-display notch-aware Dynamic Island) with 13 @2x Retina Menu Bar Styles and 18 Popover Looks (including Catppuccin, Tokyo Night, Nord, Gruvbox, Rosé Pine & Dracula).
- 🔍 **Developer Observability, Local AI & MCP Server**: Inspect listening ports (`cwd` + parent launcher + container port attribution + Reveal in Finder + Open in IDE + Project Stacks), monitor SSH/`cloudflared`/`ngrok`/`kubectl`/`tailscale` tunnels, freeze/resume background processes (`SIGSTOP`/`SIGCONT`), manage Ollama VRAM models & Docker/OrbStack containers, track multi-worktree AI agent sessions & model-aware token burn rate, inspect Apple Silicon power rails & NVMe SMART health, clean descriptor-pinned developer caches, run 1-tap `⌘K` commands or custom `~/.config/statpulse/scripts/`, or run `statpulse --mcp` / `statpulse status --json`.
- 🎙️ **CoreAudio Switcher & Deep Links (`statpulse://`)**: Switch default Output/Input CoreAudio devices, toggle instant Mic Mute (`⌘⇧M` or custom shortcut), trigger actions via `statpulse://` URLs, or use the bundled **Raycast Extension** (`extensions/raycast-statpulse`).
- 🎚️ **Per-App Volume Mixer**: Core Audio Process Taps (macOS 14.2+) give each playing app its own volume and mute control; taps follow the default output device when it changes.
- 🔋 **Battery Charge Limiter & Power Modes**: Cap charging at a target % with a Sailing hysteresis band, Battery Heat Protection (3°C hysteresis), one-shot **Top Up to 100%**, and macOS Low Power / High Power switching (`statpulse://charge-topup`, `statpulse://power-mode/<low|auto|high>`), all written through the privileged helper under the same fail-safe lease as fan control.
- 🤝 **Live Agent Hooks & Island Approvals**: Install Claude Code `PermissionRequest` hooks from the Agents tab; pending tool approvals appear in the Dynamic Island (and its mirrored displays) with Allow / Deny / Defer.
- 🕘 **Telemetry History Windows & A/B Compare**: Retained 1h / 24h / 7d history buckets, recordable sessions, and a current-vs-baseline comparison of average and peak temperature, CPU, power, and fan RPM.
- 📊 **Prometheus Exporter**: Opt-in `GET http://127.0.0.1:9108/metrics` (port configurable in Settings).
- 🔒 **Privileged Fan Actuation Service**: Administrator-installed `launchd` helper (`/Library/PrivilegedHelperTools/com.statpulse.fan-actuation`) with active console-user authorization, hardware envelope validation, and a 5-second fail-safe heartbeat lease.
- 🎨 **Liquid Glass UI**: Premium macOS dark mode aesthetic with frameless rounded glass window, custom typography, and native window dragging.

---

## 🛠️ Architecture & Tech Stack

| Layer | Technology |
| :--- | :--- |
| **Native UI** | Rust, Rune, Metal, and AppKit windows and overlays |
| **Core** | Rust, Tokio async event loop, `ProfileFiles` atomic journaled store |
| **Hardware & OS FFI** | Apple SMC FFI (`smc.c`/`smc.h`), `IOKitLib`, `macos_bridge.m` (`IOReport`, `CoreAudio`, `CoreWLAN`, `Carbon`, `UserNotifications`), `cache_permissions.c` |
| **Privileged Daemon** | Rust `fan-actuation-daemon` `launchd` service (`com.statpulse.fan-actuation`) over Unix domain socket |
| **CI/CD** | GitHub Actions CI checks (`ci.yml`) & Universal macOS App/DMG release pipeline (`build-macos.yml`) |

---

## 📦 Development & Building

### Requirements
- **macOS** 13.0 or later (Apple Silicon M1-M4 or Intel)
- **Stable Rust** & Xcode Command Line Tools

### 1. Run in Development Mode
```bash
cargo run --locked -p statpulse-rune -- --open
```

### 2. Build Production Application & DMG Bundle locally
```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
./scripts/build-rune-dmg.sh --universal
```
The app, DMG, and app archive are under `target/release/bundle-rune/`. For a host-only local package, use `./scripts/build-rune-dmg.sh --native`.

### 3. CI/CD & Automated GitHub Actions Build
The project includes GitHub Actions workflows:
- [`.github/workflows/ci.yml`](.github/workflows/ci.yml) checks Rust formatting, runs Clippy, and runs workspace tests with Rune tooling on `main` and PRs.
- [`.github/workflows/build-macos.yml`](.github/workflows/build-macos.yml) builds Universal macOS App (`.app` and `.dmg`) supporting Apple Silicon and Intel Macs and uploads release artifacts when a version tag (`v*`) is pushed.

For Homebrew, the cask must pin the SHA-256 of the **same Universal DMG bytes that GitHub serves**, not the app archive or a separate rebuild. Compare the release asset's `digest` with the cask's `sha256` before updating `minhtri2710/tap`; a CI rebuild can have a different digest from a local candidate of the same version.

Publish a new release by updating `[workspace.package].version` in `Cargo.toml`, pushing the matching `v<version>` tag for `build-macos.yml`, and updating `Casks/statpulse.rb` with the published Universal DMG `sha256`.

---

## 🔒 Security & Privileges

Writing fan speed target values (`F*Tg`, `F*Md` / `F*md`, `Ftst`) on modern macOS requires root privileges. **StatPulse** uses `com.statpulse.fan-actuation` and does not send commands to older helper sockets. macOS remains the fail-safe authority:

1. **Temperature & Telemetry Reading**: Runs completely unprivileged in user-space via IOKit.
2. **Fan Actuation Service**: Prompt for administrator authorization once in **Settings -> Install Helper**. This transactionally installs `/Library/PrivilegedHelperTools/com.statpulse.fan-actuation` and `/Library/LaunchDaemons/com.statpulse.fan-actuation.plist`. The installer removes the retired helper under its original name after activating its replacement. The daemon authorizes only the active console user via `getpeereid(3)`, validates targets against hardware RPM envelopes, and automatically restores **System Auto** if the heartbeat lease expires or communication fails.
3. **Local MCP Server (`statpulse --mcp`)**: Runs unauthenticated over local `stdio` with the invoking user's privileges. Every tool publishes MCP `readOnlyHint` / `destructiveHint` annotations so clients can gate approvals appropriately:
   - **Destructive / process-affecting tools**: `kill_port`, `cleanup_orphans`, `set_process_paused`, `clean_stale_caches`, `thin_apfs_snapshots`, `unload_ollama_model`.
   - **State-changing tools**: `set_thermal_mode`, `set_charge_limit`, `set_audio_device`, `toggle_mic_mute`.
   - **Read-only tools**: `get_system_status`, `list_ports`, `inspect_process`, `list_containers`, `get_container_logs`, `get_prometheus_metrics`, `probe_http_ports`, `get_devices_health`, `get_ai_token_usage`, `export_telemetry_csv`, `list_audio_devices`.
4. **Release Signing**: Releases are currently ad-hoc signed rather than Apple-notarized; see [ADR-0007](docs/adr/0007-adhoc-release-signing-and-update-trust.md) for the Gatekeeper and updater trust model.

---

## 📄 Documentation

- [CONTEXT.md](CONTEXT.md): Canonical domain glossary.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): Developer & system architecture guide.
- [docs/performance.md](docs/performance.md): Performance budgets, benchmarks, and optimization log.

---

## 📜 License

Distributed under the GPL-3.0 License.
