use crate::awake;
use crate::hardware_telemetry::contract::{Availability, HardwareTelemetrySnapshot};
use crate::ports;
use crate::system_extras;
use crate::thermal_policy::contract::ThermalPolicyMode;
use crate::thermal_policy::state::{
    FanActuation, SettingsStore, ThermalPolicyChange, ThermalPolicyState,
};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const MIN_CACHE_AGE_DAYS: u32 = 7;

fn init_cli_runtime_context() {
    system_extras::set_swr_blocking_mode(true);
    if let Ok(dir) = crate::profile_files::default_macos_app_data_dir() {
        let files = crate::profile_files::ProfileFiles::new(dir);
        if let Ok(Some(prefs)) =
            crate::application_preferences::preferences::PreferencesStore::load(&files)
        {
            system_extras::set_workspace_roots(prefs.workspace_roots);
        }
    }
}

pub fn maybe_handle_cli_args() -> bool {
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("-psn_") && a != "--autostart")
        .collect();

    if args.is_empty() {
        return false;
    }

    let json_flag = args.iter().any(|a| a == "--json" || a == "-j");

    match args[0].as_str() {
        "--mcp" | "mcp" => {
            init_cli_runtime_context();
            run_mcp_stdio_server();
            true
        }
        "status" | "--status" => {
            init_cli_runtime_context();
            if json_flag {
                print_cli_status_json();
            } else {
                print_cli_status();
            }
            true
        }
        "ports" | "--ports" => {
            if json_flag {
                print_cli_ports_json();
            } else {
                print_cli_ports();
            }
            true
        }
        "audio" | "--audio" => {
            let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");
            if sub == "mute-mic" {
                match system_extras::toggle_mic_mute() {
                    Ok(a) => {
                        if json_flag {
                            println!("{}", serde_json::to_string_pretty(&a).unwrap_or_default());
                        } else {
                            println!("Mic {}", if a.input_muted { "muted" } else { "unmuted" });
                        }
                    }
                    Err(e) => {
                        eprintln!("Error: {e}");
                        std::process::exit(1);
                    }
                }
            } else {
                let (outputs, inputs) = system_extras::list_audio_devices();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "output_devices": outputs,
                        "input_devices": inputs,
                    }))
                    .unwrap_or_default()
                );
            }
            true
        }
        "pause" | "resume" => {
            let paused = args[0] == "pause";
            let Some(pid_arg) = args.get(1) else {
                eprintln!("Usage: {} {} <pid>", env!("CARGO_PKG_NAME"), args[0]);
                std::process::exit(2);
            };
            let Ok(pid) = pid_arg.parse::<u32>() else {
                eprintln!("Invalid PID: {pid_arg}");
                std::process::exit(2);
            };
            match system_extras::set_process_paused(pid, paused) {
                Ok(()) => println!("{} PID {pid}.", if paused { "Paused" } else { "Resumed" }),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "cleanup-orphans" | "--cleanup-orphans" => {
            match system_extras::cleanup_orphaned_dev_servers() {
                Ok(n) => println!("Cleaned up {n} orphaned dev server process(es)."),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "metrics" | "--metrics" => {
            init_cli_runtime_context();
            println!("{}", format_prometheus_metrics());
            true
        }
        "export-csv" | "--export-csv" => {
            init_cli_runtime_context();
            println!("{}", format_telemetry_csv());
            true
        }
        "fan" => {
            let Some(mode_arg) = args.get(1).map(|s| s.as_str()) else {
                eprintln!(
                    "Usage: {} fan <auto|quiet|performance>",
                    env!("CARGO_PKG_NAME")
                );
                std::process::exit(2);
            };
            match apply_cli_thermal_mode(mode_arg) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "kill" => {
            let Some(port_arg) = args.get(1) else {
                eprintln!("Usage: {} kill <port>", env!("CARGO_PKG_NAME"));
                std::process::exit(2);
            };
            let Ok(port_num) = port_arg.parse::<u16>() else {
                eprintln!("Invalid port number: {port_arg}");
                std::process::exit(2);
            };
            match ports::kill_listening_port(port_num) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "hook" => {
            let source = args.get(1).map(String::as_str).unwrap_or("claude-code");
            match crate::agent_hooks::handle_hook_cli(source) {
                Ok(code) => {
                    if code != 0 {
                        std::process::exit(code);
                    }
                }
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "history" => {
            let mut window = "24h";
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--window" {
                    if let Some(w) = args.get(i + 1) {
                        window = w.as_str();
                        i += 2;
                        continue;
                    }
                }
                i += 1;
            }
            let Ok(dir) = crate::profile_files::default_macos_app_data_dir() else {
                eprintln!("Telemetry history directory unavailable.");
                std::process::exit(1);
            };
            let path = dir.join("telemetry-history.json");
            let payload = crate::telemetry_history::read_persisted_payload(&path, window);
            if json_flag {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&payload).unwrap_or_default()
                );
            } else {
                print_cli_history(&payload);
            }
            true
        }
        "--help" | "-h" | "help" => {
            print_help();
            true
        }
        _ => false,
    }
}

fn print_help() {
    let cli = env!("CARGO_PKG_NAME");
    println!(
        "\
StatPulse — macOS System, Developer & Thermal Monitor

USAGE:
  {cli}                   Launch menu bar GUI application
  {cli} --mcp             Run JSON-RPC 2.0 MCP server over stdio
  {cli} status [--json]   Print CPU/GPU temp, fans, memory, disk & AI agents
  {cli} ports [--json]    List listening TCP ports, project folders & launchers
  {cli} kill <port>       Terminate user-owned process listening on <port>
  {cli} pause <pid>       Freeze a user-owned process (SIGSTOP)
  {cli} resume <pid>      Resume a frozen process (SIGCONT)
  {cli} audio [mute-mic]  List CoreAudio devices (JSON) or toggle mic mute
  {cli} cleanup-orphans   Terminate orphaned dev servers (ppid == 1)
  {cli} metrics           Export live telemetry in Prometheus / OpenMetrics format
  {cli} export-csv        Print live hardware & power telemetry as CSV
  {cli} history [--window 2m|1h|24h|7d] [--json]  Inspect stored telemetry history
  {cli} hook <claude-code|codex>  Handle AI coding agent hook event over stdin
  {cli} fan <mode>        Set Thermal policy (auto, quiet, performance)
"
    );
}

fn print_cli_history(payload: &crate::telemetry_history::TelemetryHistoryPayload) {
    println!(
        "StatPulse History ({} · {} samples)",
        payload.window,
        payload.samples.len()
    );
    if payload.samples.is_empty() {
        println!("No samples persisted yet.");
        return;
    }
    let avg_temp =
        payload.samples.iter().map(|s| s.temp).sum::<f64>() / payload.samples.len() as f64;
    let peak_temp = payload
        .samples
        .iter()
        .map(|s| s.temp)
        .fold(0.0_f64, f64::max);
    let avg_cpu = payload.samples.iter().map(|s| s.cpu).sum::<f64>() / payload.samples.len() as f64;
    let avg_pwr =
        payload.samples.iter().map(|s| s.sys_power).sum::<f64>() / payload.samples.len() as f64;
    println!("Temp: avg {avg_temp:.1}°C / peak {peak_temp:.1}°C · CPU avg {avg_cpu:.1}% · Power avg {avg_pwr:.1}W");
}

fn capture_full_status_pair() -> (
    crate::hardware_telemetry::contract::HardwareTelemetrySnapshot,
    system_extras::SystemExtrasSnapshot,
) {
    let snap = capture_seeded_with(crate::telemetry_snapshot);
    let extras = system_extras::collect_system_extras();
    (snap, extras)
}

fn capture_metrics_pair(
    include_agents_and_tokens: bool,
) -> (
    crate::hardware_telemetry::contract::HardwareTelemetrySnapshot,
    system_extras::SystemExtrasSnapshot,
) {
    let snap = capture_seeded_with(crate::hardware_telemetry::capture_metrics_now);
    let extras = system_extras::collect_metrics_extras(include_agents_and_tokens);
    (snap, extras)
}

// Telemetry capture that makes sure the Apple Silicon sampler has a baseline
// before extras read it: a cold process needs a 25 ms window between the seed
// and the real sample, an already-seeded persistent session does not.
fn capture_seeded_with(
    capture: fn() -> crate::hardware_telemetry::contract::HardwareTelemetrySnapshot,
) -> crate::hardware_telemetry::contract::HardwareTelemetrySnapshot {
    let t0 = std::time::Instant::now();
    let seeded = crate::macos_bridge::sample_apple_silicon_metrics().is_some();
    let snap = capture();
    if !seeded {
        if let Some(rem) = std::time::Duration::from_millis(25).checked_sub(t0.elapsed()) {
            std::thread::sleep(rem);
        }
    }
    snap
}

pub fn format_prometheus_metrics() -> String {
    let (snap, extras) = capture_metrics_pair(true);
    let mut lines = Vec::new();
    if let Availability::Available { value } = &snap.temperatures {
        if let Some(cpu) = value.cpu_celsius {
            lines.push(format!("statpulse_cpu_temperature_celsius {cpu:.2}"));
        }
        if let Some(gpu) = value.gpu_celsius {
            lines.push(format!("statpulse_gpu_temperature_celsius {gpu:.2}"));
        }
    }
    if let Availability::Available { value } = &snap.fans {
        for fan in value {
            lines.push(format!(
                "statpulse_fan_speed_rpm{{fan_id=\"{}\"}} {}",
                fan.id, fan.speed_rpm
            ));
        }
    }
    lines.push(format!(
        "statpulse_package_power_watts {:.2}",
        extras.silicon_power.package_watts
    ));
    lines.push(format!(
        "statpulse_memory_used_gb {:.2}",
        extras.memory.used_gb
    ));
    lines.push(format!("statpulse_disk_free_gb {:.2}", extras.disk.free_gb));
    lines.push(format!(
        "statpulse_network_rx_bytes_per_sec {:.0}",
        extras.network.rx_bytes_per_sec
    ));
    lines.push(format!(
        "statpulse_network_tx_bytes_per_sec {:.0}",
        extras.network.tx_bytes_per_sec
    ));
    lines.push(format!("statpulse_active_agents {}", extras.agents.len()));
    lines.push(format!(
        "statpulse_e_cluster_mhz {}",
        extras.silicon_power.e_cluster_mhz
    ));
    lines.push(format!(
        "statpulse_p_cluster_mhz {}",
        extras.silicon_power.p_cluster_mhz
    ));
    lines.push(format!(
        "statpulse_gpu_mhz {}",
        extras.silicon_power.gpu_mhz
    ));
    lines.push(format!(
        "statpulse_ai_tokens_24h {}",
        extras.ai_token_usage.window_24h_tokens
    ));
    lines.push(format!(
        "statpulse_dram_bandwidth_gbps {:.2}",
        extras.silicon_power.dram_bw_gbps
    ));
    lines.push(format!(
        "statpulse_disk_purgeable_gb {:.2}",
        extras.disk.purgeable_gb
    ));
    lines.join("\n")
}

fn apply_cli_thermal_mode(mode_raw: &str) -> Result<String, String> {
    use crate::thermal_policy::adapters::ProductionFanActuation;

    let mode = ThermalPolicyMode::parse_preset_arg(mode_raw)?;
    let mode_label = format!("{mode:?}");
    let dir = crate::profile_files::default_macos_app_data_dir()?;
    let profile_files = crate::profile_files::ProfileFiles::new(dir);
    let fans_enabled =
        crate::application_preferences::preferences::PreferencesStore::load(&profile_files)
            .is_ok_and(|prefs| prefs.unwrap_or_default().enabled_features.fans);
    let mut state = ThermalPolicyState::load(profile_files, ProductionFanActuation);
    select_thermal_mode(&mut state, mode, fans_enabled, crate::telemetry_snapshot)?;
    Ok(format!("Thermal policy set to {mode_label}."))
}

fn select_thermal_mode<S: SettingsStore, F: FanActuation>(
    state: &mut ThermalPolicyState<S, F>,
    mode: ThermalPolicyMode,
    fans_enabled: bool,
    snapshot: impl FnOnce() -> HardwareTelemetrySnapshot,
) -> Result<(), String> {
    state.update(ThermalPolicyChange::SelectMode(mode.clone()))?;
    // While the Fans feature is off, the app would not release what is set here.
    if fans_enabled && mode != ThermalPolicyMode::SystemAuto {
        let _ = state.process_snapshot(&snapshot());
    }
    Ok(())
}

fn format_telemetry_csv() -> String {
    let (snap, extras) = capture_metrics_pair(false);
    let (cpu_c, gpu_c) = match &snap.temperatures {
        Availability::Available { value } => (
            value
                .cpu_celsius
                .map(|c| format!("{c:.1}"))
                .unwrap_or_default(),
            value
                .gpu_celsius
                .map(|c| format!("{c:.1}"))
                .unwrap_or_default(),
        ),
        _ => (String::new(), String::new()),
    };
    let fan0 = match &snap.fans {
        Availability::Available { value } => value
            .first()
            .map(|f| f.speed_rpm.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    };
    format!(
        "timestamp_ms,cpu_c,gpu_c,fan0_rpm,pkg_w,cpu_w,gpu_w,e_mhz,p_mhz,gpu_mhz,mem_used_gb,swap_mb,disk_free_gb,rx_bps,tx_bps,dram_bw_gbps,disk_purgeable_gb\n{},{cpu_c},{gpu_c},{fan0},{:.1},{:.1},{:.1},{},{},{},{:.1},{:.1},{:.1},{:.0},{:.0},{:.1},{:.1}",
        snap.captured_at_unix_ms,
        extras.silicon_power.package_watts,
        extras.silicon_power.cpu_watts,
        extras.silicon_power.gpu_watts,
        extras.silicon_power.e_cluster_mhz,
        extras.silicon_power.p_cluster_mhz,
        extras.silicon_power.gpu_mhz,
        extras.memory.used_gb,
        extras.memory.swap_used_mb,
        extras.disk.free_gb,
        extras.network.rx_bytes_per_sec,
        extras.network.tx_bytes_per_sec,
        extras.silicon_power.dram_bw_gbps,
        extras.disk.purgeable_gb,
    )
}

fn print_cli_status_json() {
    let (snap, extras) = capture_full_status_pair();
    let ports = ports::list_listening_ports_fast().unwrap_or_default();
    let payload = json!({
        "telemetry": snap,
        "extras": extras,
        "ports_count": ports.len(),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&payload).unwrap_or_default()
    );
}

fn print_cli_ports_json() {
    match ports::list_listening_ports() {
        Ok(list) => println!(
            "{}",
            serde_json::to_string_pretty(&list).unwrap_or_default()
        ),
        Err(e) => {
            eprintln!("Failed to list ports: {e}");
            std::process::exit(1);
        }
    }
}

fn print_cli_status() {
    let (snap, extras) = capture_full_status_pair();
    let ports = ports::list_listening_ports_fast().unwrap_or_default();

    println!("=== StatPulse System Status ===");
    match &snap.temperatures {
        Availability::Available { value } => {
            let cpu = value
                .cpu_celsius
                .map(|c| format!("{c:.1}°C"))
                .unwrap_or_else(|| "--".into());
            let gpu = value
                .gpu_celsius
                .map(|c| format!("{c:.1}°C"))
                .unwrap_or_else(|| "--".into());
            println!(
                "Thermals : CPU {cpu} | GPU {gpu} ({} sensors)",
                value.sensors.len()
            );
        }
        Availability::NotPresent => println!("Thermals : Not present"),
        Availability::Unavailable { reason } => println!("Thermals : Unavailable ({reason})"),
    }

    match &snap.fans {
        Availability::Available { value } => {
            let fan_str = value
                .iter()
                .map(|f| format!("{}: {} RPM", f.label, f.speed_rpm))
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "Fans     : {}",
                if fan_str.is_empty() { "None" } else { &fan_str }
            );
        }
        _ => println!("Fans     : Unavailable"),
    }

    println!(
        "Memory   : {:.1}/{:.0} GB (pressure: {}, swap: {:.0} MB)",
        extras.memory.used_gb,
        extras.memory.total_gb,
        extras.memory.pressure_level,
        extras.memory.swap_used_mb
    );
    println!(
        "Disk     : {:.0} GB free / {:.0} GB total ({}% used)",
        extras.disk.free_gb, extras.disk.total_gb, extras.disk.used_percent
    );
    println!(
        "Network  : {} ({}) | VPN: {}",
        extras.network.interface,
        extras.network.local_ip,
        extras.network.vpn_ip.as_deref().unwrap_or("Off")
    );
    println!(
        "Developer: {} listening port(s) | {} AI agent(s) | {} orphaned dev server(s)",
        ports.len(),
        extras.agents.len(),
        extras.orphaned_servers.len()
    );
}

fn print_cli_ports() {
    match ports::list_listening_ports() {
        Ok(list) if list.is_empty() => println!("No listening TCP ports found."),
        Ok(list) => {
            println!(
                "{:<7} {:<8} {:<18} {:<16} {:<16} PROJECT",
                "PORT", "PID", "PROCESS", "BIND", "LAUNCHER"
            );
            for p in list {
                println!(
                    "{:<7} {:<8} {:<18} {:<16} {:<16} {}",
                    p.port,
                    p.pid,
                    p.process_name,
                    p.bind_address,
                    p.launcher.as_deref().unwrap_or("-"),
                    p.project_path.as_deref().unwrap_or("-")
                );
            }
        }
        Err(e) => {
            eprintln!("Failed to list ports: {e}");
            std::process::exit(1);
        }
    }
}

fn run_mcp_stdio_server() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let Ok(raw) = line else {
            break;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp) = handle_mcp_request(trimmed) {
            let _ = serde_json::to_writer(&mut out, &resp);
            let _ = out.write_all(b"\n");
            let _ = out.flush();
        }
    }
}

pub fn handle_mcp_request(line: &str) -> Option<Value> {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {e}") }
            }));
        }
    };

    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

    if id.is_none() || method == "notifications/initialized" {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "statpulse-mcp",
                    "version": crate::APP_VERSION
                }
            }
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [
                    {
                        "name": "get_system_status",
                        "description": "Get live macOS CPU/GPU temperatures, fan RPM, memory pressure, disk free space, network throughput, active AI coding agents, and orphaned dev servers.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "list_ports",
                        "description": "List all listening TCP ports with PID, process name, project folder (cwd), parent launcher (Claude Code, Cursor, Terminal, Docker), and LAN exposure.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "kill_port",
                        "description": "Terminate the user-owned process listening on a given TCP port.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": { "port": { "type": "integer", "minimum": 1, "maximum": 65535 } },
                            "required": ["port"]
                        }
                    },
                    {
                        "name": "cleanup_orphans",
                        "description": "Detect and terminate orphaned dev server processes (ppid == 1) such as lingering node, vite, next, or python workers.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "inspect_process",
                        "description": "Deep-inspect a running process by PID (architecture arm64 vs Rosetta, parent process, cwd, code signature, hardened runtime, and open sockets/files).",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": { "pid": { "type": "integer", "minimum": 2 } },
                            "required": ["pid"]
                        }
                    },
                    {
                        "name": "unload_ollama_model",
                        "description": "Unload a local LLM model from Ollama Unified Memory/VRAM (`ollama stop <name>`) to free RAM.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": { "name": { "type": "string" } },
                            "required": ["name"]
                        }
                    },
                    {
                        "name": "list_containers",
                        "description": "List running Docker / OrbStack containers with image, status, and mapped ports.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "get_prometheus_metrics",
                        "description": "Return live StatPulse hardware, thermal, memory, disk, network, and AI-agent telemetry formatted as Prometheus / OpenMetrics text.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "probe_http_ports",
                        "description": "Probe listening localhost TCP ports for HTTP status codes and page <title> metadata.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "ports": {
                                    "type": "array",
                                    "items": { "type": "integer", "minimum": 1, "maximum": 65535 }
                                }
                            },
                            "required": ["ports"]
                        }
                    },
                    {
                        "name": "get_devices_health",
                        "description": "Get Bluetooth devices (battery & RSSI), USB tree, AC charger wattage, and battery health vitals.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "set_thermal_mode",
                        "description": "Switch StatPulse Thermal policy between system_auto, quiet, and performance.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "mode": { "type": "string", "enum": ["system_auto", "quiet", "performance"] }
                            },
                            "required": ["mode"]
                        }
                    },
                    {
                        "name": "get_ai_token_usage",
                        "description": "Get local AI coding agent token usage (5h/24h windows, estimated API cost), active agent sessions, and loaded local LLM models. A cost of null is unknown, not zero; each cost leaves out the unpriced_tokens of its window, whose price StatPulse cannot tell.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "export_telemetry_csv",
                        "description": "Return a CSV snapshot of live hardware temperatures, fan RPM, Apple Silicon power/clock rails, memory, disk, and network rates.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "set_process_paused",
                        "description": "Freeze (SIGSTOP) or resume (SIGCONT) a user-owned process by PID to curb background CPU/heat without losing state.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "pid": { "type": "integer", "minimum": 2 },
                                "paused": { "type": "boolean" }
                            },
                            "required": ["pid", "paused"]
                        }
                    },
                    {
                        "name": "list_audio_devices",
                        "description": "List available CoreAudio output and input devices with current default flags.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "set_audio_device",
                        "description": "Switch the macOS default CoreAudio output or input device by ID.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "device_id": { "type": "integer", "minimum": 1 },
                                "kind": { "type": "string", "enum": ["output", "input"] }
                            },
                            "required": ["device_id", "kind"]
                        }
                    },
                    {
                        "name": "toggle_mic_mute",
                        "description": "Toggle the default microphone input mute state.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    },
                    {
                        "name": "clean_stale_caches",
                        "description": "Safely clean rebuildable developer/AI caches older than min_age_days (minimum 7 days).",
                        "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "min_age_days": {
                                    "type": "integer",
                                    "minimum": MIN_CACHE_AGE_DAYS,
                                    "maximum": u32::MAX
                                }
                            },
                            "required": ["min_age_days"]
                        }
                    },
                    {
                        "name": "set_charge_limit",
                        "description": "Configure battery hardware charge limit preferences (requires privileged helper for SMC actuation).",
                        "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "enabled": { "type": "boolean" },
                                "limit_percent": { "type": "integer", "minimum": 50, "maximum": 100 },
                                "sailing_mode": { "type": "boolean" },
                                "heat_protection": { "type": "boolean" }
                            },
                            "required": ["enabled"]
                        }
                    },
                    {
                        "name": "get_container_logs",
                        "description": "Fetch recent stdout/stderr log lines from a Docker or OrbStack container by ID.",
                        "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "tail": { "type": "integer", "minimum": 10, "maximum": 500 }
                            },
                            "required": ["id"]
                        }
                    },
                    {
                        "name": "thin_apfs_snapshots",
                        "description": "Reclaim purgeable disk space by thinning local Time Machine APFS snapshots.",
                        "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
                        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
                    }
                ]
            }
        })),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            let tool_result = match tool_name {
                "get_system_status" => {
                    let telemetry = crate::telemetry_snapshot();
                    let extras = system_extras::collect_system_extras();
                    let sleep_assertions = awake::read_sleep_assertions();
                    Ok(json!({
                        "telemetry": telemetry,
                        "extras": extras,
                        "sleep_assertions": sleep_assertions
                    }))
                }
                "list_ports" => ports::list_listening_ports().map(|p| json!({ "ports": p })),
                "kill_port" => {
                    let port_num = args
                        .get("port")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| u16::try_from(n).ok());
                    match port_num {
                        Some(p) => {
                            ports::kill_listening_port(p).map(|msg| json!({ "message": msg }))
                        }
                        None => Err("Missing or invalid integer 'port' argument".into()),
                    }
                }
                "cleanup_orphans" => system_extras::cleanup_orphaned_dev_servers()
                    .map(|count| json!({ "terminated_count": count })),
                "inspect_process" => {
                    let pid = args
                        .get("pid")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| u32::try_from(n).ok());
                    match pid {
                        Some(p) => system_extras::inspect_process_details(p)
                            .and_then(|info| serde_json::to_value(info).map_err(|e| e.to_string())),
                        None => Err("Missing or invalid integer 'pid' argument".into()),
                    }
                }
                "unload_ollama_model" => {
                    let model_name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    system_extras::unload_ollama_model(model_name)
                        .map(|models| json!({ "remaining_models": models }))
                }
                "list_containers" => Ok(json!({
                    "containers": system_extras::collect_containers()
                })),
                "get_prometheus_metrics" => Ok(json!({ "metrics": format_prometheus_metrics() })),
                "probe_http_ports" => {
                    let port_list: Vec<u16> = args
                        .get("ports")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_u64().and_then(|n| u16::try_from(n).ok()))
                                .collect()
                        })
                        .unwrap_or_default();
                    if port_list.is_empty() {
                        Err("Missing or empty 'ports' integer array argument".into())
                    } else {
                        Ok(json!({ "probes": system_extras::probe_localhost_ports(&port_list) }))
                    }
                }
                "get_devices_health" => {
                    let devices = system_extras::collect_devices_snapshot();
                    serde_json::to_value(devices).map_err(|e| e.to_string())
                }
                "set_thermal_mode" => {
                    let mode_str = args.get("mode").and_then(|v| v.as_str()).unwrap_or("");
                    apply_cli_thermal_mode(mode_str).map(|msg| json!({ "message": msg }))
                }
                "get_ai_token_usage" => {
                    let (ai_token_usage, agents, local_models) =
                        system_extras::collect_ai_usage_snapshot();
                    Ok(json!({
                        "ai_token_usage": ai_token_usage,
                        "agents": agents,
                        "local_models": local_models,
                    }))
                }
                "export_telemetry_csv" => Ok(json!({ "csv": format_telemetry_csv() })),
                "set_process_paused" => {
                    let pid = args
                        .get("pid")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| u32::try_from(n).ok());
                    let paused = args.get("paused").and_then(|v| v.as_bool());
                    match (pid, paused) {
                        (Some(p), Some(flag)) => system_extras::set_process_paused(p, flag)
                            .map(|()| json!({ "pid": p, "paused": flag })),
                        _ => Err("Missing or invalid 'pid' (integer) or 'paused' (boolean)".into()),
                    }
                }
                "list_audio_devices" => {
                    let (output_devices, input_devices) = system_extras::list_audio_devices();
                    Ok(json!({
                        "output_devices": output_devices,
                        "input_devices": input_devices
                    }))
                }
                "set_audio_device" => {
                    let dev_id = args
                        .get("device_id")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| u32::try_from(n).ok());
                    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                    match dev_id {
                        Some(id) => system_extras::set_audio_device(id, kind)
                            .and_then(|a| serde_json::to_value(a).map_err(|e| e.to_string())),
                        None => Err("Missing or invalid integer 'device_id' argument".into()),
                    }
                }
                "toggle_mic_mute" => system_extras::toggle_mic_mute()
                    .and_then(|a| serde_json::to_value(a).map_err(|e| e.to_string())),
                "clean_stale_caches" => crate::profile_files::default_macos_app_data_dir()
                    .and_then(|dir| {
                        clean_stale_caches(
                            &args,
                            &crate::profile_files::ProfileFiles::new(dir),
                            system_extras::set_workspace_roots,
                            system_extras::clean_stale_rebuildable_caches,
                        )
                    })
                    .map(|(cleaned_count, remaining)| {
                        json!({ "cleaned_count": cleaned_count, "remaining": remaining })
                    }),
                "set_charge_limit" => crate::profile_files::default_macos_app_data_dir()
                    .map(crate::profile_files::ProfileFiles::new)
                    .and_then(|files| apply_mcp_charge_limit(&args, files)),
                "get_container_logs" => {
                    let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    let tail = args
                        .get("tail")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| u32::try_from(n).ok())
                        .unwrap_or(100);
                    system_extras::fetch_container_logs(id, tail)
                        .map(|logs| json!({ "logs": logs }))
                }
                "thin_apfs_snapshots" => system_extras::thin_apfs_snapshots()
                    .map(|freed| json!({ "freed_snapshots": freed })),
                _ => Err(format!("Unknown tool: {tool_name}")),
            };

            match tool_result {
                Ok(val) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string())
                        }]
                    }
                })),
                Err(err_msg) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{ "type": "text", "text": err_msg }]
                    }
                })),
            }
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        })),
    }
}

// An argument that is present but of the wrong type must fail the call, not
// fall back to a default the caller did not ask for.
fn optional_arg<T>(
    args: &Value,
    key: &str,
    parse: fn(&Value) -> Option<T>,
) -> Result<Option<T>, String> {
    match args.get(key) {
        None => Ok(None),
        Some(value) => parse(value)
            .map(Some)
            .ok_or_else(|| format!("Invalid `{key}` argument: {value}")),
    }
}

// JSON Schema counts 90.0 as an integer.
fn whole_number(value: &Value) -> Option<u32> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&number))
        .then_some(number as u32)
}

fn min_cache_age_days(args: &Value) -> Result<u32, String> {
    let days = optional_arg(args, "min_age_days", whole_number)?
        .ok_or("Missing integer `min_age_days` argument")?;
    if days < MIN_CACHE_AGE_DAYS {
        return Err(format!(
            "`min_age_days` must be at least {MIN_CACHE_AGE_DAYS}"
        ));
    }
    Ok(days)
}

fn clean_stale_caches<T>(
    args: &Value,
    files: &crate::profile_files::ProfileFiles,
    set_roots: impl FnOnce(Vec<String>),
    clean: impl FnOnce(u32) -> Result<T, String>,
) -> Result<T, String> {
    let days = min_cache_age_days(args)?;
    // The app may have saved other roots since this server started.
    let prefs = crate::application_preferences::preferences::PreferencesStore::load(files)?;
    set_roots(prefs.unwrap_or_default().workspace_roots);
    clean(days)
}

fn apply_mcp_charge_limit(
    args: &Value,
    mut files: crate::profile_files::ProfileFiles,
) -> Result<Value, String> {
    use crate::application_preferences::preferences::{validate, PreferencesStore};

    let enabled = args
        .get("enabled")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "Missing `enabled` boolean".to_string())?;
    let limit = optional_arg(args, "limit_percent", |v| {
        whole_number(v).and_then(|n| u8::try_from(n).ok())
    })?;
    let sailing = optional_arg(args, "sailing_mode", Value::as_bool)?;
    let heat = optional_arg(args, "heat_protection", Value::as_bool)?;
    // Changes only the charge limit of what is stored: the app may save meanwhile.
    let updated = files.modify(|stored| {
        let mut next = stored.unwrap_or_default();
        next.charge_limit.enabled = enabled;
        if let Some(limit) = limit {
            next.charge_limit.limit_percent = limit;
        }
        if let Some(sailing) = sailing {
            next.charge_limit.sailing_enabled = sailing;
        }
        if let Some(heat) = heat {
            next.charge_limit.heat_protection_enabled = heat;
        }
        validate(&next)?;
        Ok(next)
    })?;
    Ok(json!({ "charge_limit": updated.charge_limit }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_cleanup_rejects_an_age_it_cannot_read() {
        for missing in [json!({}), json!([45]), json!("45"), Value::Null] {
            assert!(min_cache_age_days(&missing).is_err(), "{missing}");
        }
        for (given, days) in [
            (json!(7), 7),
            (json!(90), 90),
            (json!(90.0), 90),
            (json!(u32::MAX), u32::MAX),
        ] {
            assert_eq!(
                min_cache_age_days(&json!({ "min_age_days": given })),
                Ok(days)
            );
        }
        for bad in [
            Value::Null,
            json!("90"),
            json!(90.5),
            json!(-1),
            json!(3),
            json!(6.0),
            json!(1e300),
            json!(1_u64 << 32),
        ] {
            assert!(min_cache_age_days(&json!({ "min_age_days": bad })).is_err());
        }
    }

    fn no_readings() -> HardwareTelemetrySnapshot {
        HardwareTelemetrySnapshot {
            captured_at_unix_ms: 0,
            temperatures: Availability::NotPresent,
            fans: Availability::NotPresent,
            battery: Availability::NotPresent,
            top_processes: Availability::NotPresent,
            fan_actuation_status:
                crate::hardware_telemetry::contract::FanActuationStatus::NotRegistered,
        }
    }

    #[test]
    fn thermal_mode_is_saved_but_not_applied_while_the_fans_feature_is_off() {
        struct NoFans;
        impl FanActuation for NoFans {
            fn set_target(&mut self, _: usize, _: i32) -> Result<(), String> {
                unreachable!()
            }
            fn system_auto(&mut self, _: usize) -> Result<(), String> {
                unreachable!()
            }
            fn restore_all(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn heartbeat(&mut self) -> Result<(), String> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let files = crate::profile_files::ProfileFiles::new(dir.path().to_path_buf());
        for fans_enabled in [true, false] {
            let mut state = ThermalPolicyState::load(files.clone(), NoFans);
            let mut applied = false;
            select_thermal_mode(&mut state, ThermalPolicyMode::Quiet, fans_enabled, || {
                applied = true;
                no_readings()
            })
            .unwrap();
            assert_eq!(applied, fans_enabled);
            assert_eq!(state.current().mode, ThermalPolicyMode::Quiet);
        }
    }

    #[test]
    fn cleanup_uses_the_workspace_roots_saved_last() {
        use crate::application_preferences::contract::ApplicationPreferences;
        use crate::application_preferences::preferences::PreferencesStore;

        let dir = tempfile::tempdir().unwrap();
        let mut files = crate::profile_files::ProfileFiles::new(dir.path().to_path_buf());
        let args = json!({ "min_age_days": 30 });
        for root in ["Work", "Other"] {
            let prefs = ApplicationPreferences {
                workspace_roots: vec![root.into()],
                ..Default::default()
            };
            PreferencesStore::save(&mut files, &prefs).unwrap();
            let roots = std::cell::RefCell::new(vec![]);
            let cleaned = clean_stale_caches(
                &args,
                &files,
                |saved| *roots.borrow_mut() = saved,
                |days| Ok((days, roots.borrow().clone())),
            );
            assert_eq!(cleaned, Ok((30, vec![root.to_string()])));
        }

        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "json") {
                std::fs::write(path, "not json").unwrap();
            }
        }
        let cleaned = clean_stale_caches(&args, &files, |_| (), |_| Ok(()));
        assert!(cleaned.is_err(), "cleaned without knowing the roots");
    }

    #[test]
    fn charge_limit_keeps_the_login_state_the_app_saves_meanwhile() {
        use crate::application_preferences::preferences::PreferencesStore;

        let dir = tempfile::tempdir().unwrap();
        let files = crate::profile_files::ProfileFiles::new(dir.path().to_path_buf());
        let mut app = files.clone();
        let app = std::thread::spawn(move || {
            let mut saved = false;
            for _ in 0..100 {
                PreferencesStore::modify(&mut app, |stored| {
                    let mut next = stored.unwrap_or_default();
                    assert_eq!(next.launch_at_login, saved, "an older state was saved");
                    saved = !saved;
                    next.launch_at_login = saved;
                    Ok(next)
                })
                .unwrap();
            }
        });
        for limit in (60..=90).cycle() {
            let args = json!({ "enabled": true, "limit_percent": limit });
            let set = apply_mcp_charge_limit(&args, files.clone()).unwrap();
            assert_eq!(set["charge_limit"]["limit_percent"], limit);
            if app.is_finished() {
                break;
            }
        }
        app.join().unwrap();
    }

    #[test]
    fn charge_limit_that_is_invalid_is_not_saved() {
        use crate::application_preferences::preferences::PreferencesStore;

        let dir = tempfile::tempdir().unwrap();
        let files = crate::profile_files::ProfileFiles::new(dir.path().to_path_buf());
        let args = json!({ "enabled": true, "limit_percent": 45 });
        assert!(apply_mcp_charge_limit(&args, files.clone()).is_err());
        assert!(PreferencesStore::load(&files).unwrap().is_none());
    }

    #[test]
    fn cleanup_schema_publishes_the_range_the_parser_accepts() {
        let tools = handle_mcp_request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .expect("tools/list returns tools");
        let tool = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "clean_stale_caches")
            .unwrap();
        let age = &tool["inputSchema"]["properties"]["min_age_days"];
        assert_eq!(age["minimum"], MIN_CACHE_AGE_DAYS);
        assert_eq!(age["maximum"], u32::MAX);
    }

    #[test]
    fn mcp_handles_initialize_notification_and_tools_list() {
        let init =
            handle_mcp_request(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
                .expect("initialize returns result");
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["serverInfo"]["name"], "statpulse-mcp");

        assert!(
            handle_mcp_request(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );

        let tools = handle_mcp_request(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .expect("tools/list returns tools");
        let list = tools["result"]["tools"].as_array().unwrap();
        // The protocol does not guarantee tool list order, so compare sorted sets.
        let mut names: Vec<&str> = list
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "clean_stale_caches",
                "cleanup_orphans",
                "export_telemetry_csv",
                "get_ai_token_usage",
                "get_container_logs",
                "get_devices_health",
                "get_prometheus_metrics",
                "get_system_status",
                "inspect_process",
                "kill_port",
                "list_audio_devices",
                "list_containers",
                "list_ports",
                "probe_http_ports",
                "set_audio_device",
                "set_charge_limit",
                "set_process_paused",
                "set_thermal_mode",
                "thin_apfs_snapshots",
                "toggle_mic_mute",
                "unload_ollama_model",
            ]
        );
    }

    #[test]
    fn mcp_tools_declare_readonly_and_destructive_annotations() {
        let tools = handle_mcp_request(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
            .expect("tools/list returns tools");
        let list = tools["result"]["tools"].as_array().unwrap();
        let mut destructive: Vec<&str> = Vec::new();
        let mut open_world: Vec<&str> = Vec::new();
        for tool in list {
            let name = tool["name"].as_str().unwrap();
            let ann = tool
                .get("annotations")
                .unwrap_or_else(|| panic!("{name} missing annotations"));
            let read_only = ann["readOnlyHint"]
                .as_bool()
                .unwrap_or_else(|| panic!("{name} missing boolean readOnlyHint"));
            let is_destructive = ann["destructiveHint"]
                .as_bool()
                .unwrap_or_else(|| panic!("{name} missing boolean destructiveHint"));
            assert!(
                !(read_only && is_destructive),
                "{name} cannot be both read-only and destructive"
            );
            if is_destructive {
                destructive.push(name);
            }
            if ann["openWorldHint"]
                .as_bool()
                .unwrap_or_else(|| panic!("{name} missing boolean openWorldHint"))
            {
                open_world.push(name);
            }
        }
        destructive.sort_unstable();
        assert_eq!(
            destructive,
            [
                "clean_stale_caches",
                "cleanup_orphans",
                "kill_port",
                "set_process_paused",
                "thin_apfs_snapshots",
                "unload_ollama_model",
            ]
        );
        // The full status snapshot pings 1.1.1.1 and runs `brew outdated`.
        assert_eq!(open_world, ["get_system_status"]);
    }
}
