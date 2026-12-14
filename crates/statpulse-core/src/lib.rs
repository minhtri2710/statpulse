pub mod agent_hooks;
pub mod alerts;
pub mod app_update;
pub mod application_preferences;
pub mod awake;
pub mod charge_policy;
pub mod clock;
pub mod fan_actuation;
pub mod hardware_telemetry;
pub mod macos_bridge;
pub mod mcp;
pub mod menu_bar;
#[cfg(test)]
mod perf_probe;
pub mod ports;
pub mod power_management;
pub mod proc_info;
pub mod profile_files;
pub mod prometheus_server;
pub mod smc;
pub mod system_extras;
pub mod telemetry_history;
pub mod thermal_policy;

use fan_actuation::client;
use hardware_telemetry::contract::HardwareTelemetrySnapshot;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUNDLE_ID: &str = "com.statpulse.app";

pub fn telemetry_snapshot() -> HardwareTelemetrySnapshot {
    hardware_telemetry::capture_now(client::cached_status())
}

pub fn tray_telemetry_snapshot_scoped(
    include_processes: bool,
    include_rusage: bool,
) -> HardwareTelemetrySnapshot {
    if include_processes && include_rusage {
        hardware_telemetry::capture_tray_with_procs_now(client::cached_status())
    } else if include_processes {
        hardware_telemetry::capture_tray_with_light_procs_now(client::cached_status())
    } else {
        hardware_telemetry::capture_tray_now(client::cached_status())
    }
}

pub fn tray_telemetry_snapshot(include_processes: bool) -> HardwareTelemetrySnapshot {
    tray_telemetry_snapshot_scoped(include_processes, include_processes)
}

pub fn poll_island_bluetooth() -> Vec<system_extras::BluetoothDeviceItem> {
    system_extras::collect_bluetooth_devices()
}

pub fn capture_metrics_now() -> HardwareTelemetrySnapshot {
    hardware_telemetry::capture_metrics_now()
}
