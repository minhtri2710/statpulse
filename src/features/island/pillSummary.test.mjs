import test from "node:test";
import assert from "node:assert/strict";
import {
  extractPillExtrasSummary,
  extractPillTelemetrySummary,
  pillExtrasEqual,
  pillTelemetryEqual,
  sameAwakeStatus,
  sameBackendHistoryPayload,
  samePortsList,
} from "./pillSummary.ts";

test("pillTelemetryEqual ignores sub-rounding telemetry jitter and detects visible changes", () => {
  const baseSnap = {
    captured_at_unix_ms: 1000,
    temperatures: {
      status: "available",
      value: { cpu_celsius: 52.1, gpu_celsius: 46.2, sensors: [] },
    },
    fans: {
      status: "available",
      value: [
        {
          id: 0,
          label: "Fan 1",
          speed_rpm: 1800,
          min_speed_rpm: 1200,
          max_speed_rpm: 5000,
          target_speed_rpm: null,
          mode: "system_auto",
        },
      ],
    },
    battery: {
      status: "available",
      value: {
        charge_percent: 80,
        is_charging: false,
        power_watts: 8.41,
        temperature_celsius: 31,
        cycle_count: 100,
      },
    },
    top_processes: { status: "available", value: [] },
    fan_actuation_status: "ready",
  };
  const jitterSnap = {
    ...baseSnap,
    captured_at_unix_ms: 2500,
    temperatures: {
      status: "available",
      value: { cpu_celsius: 52.4, gpu_celsius: 46.4, sensors: [] },
    },
    battery: {
      status: "available",
      value: {
        ...baseSnap.battery.value,
        power_watts: 8.44,
      },
    },
  };
  const changedSnap = {
    ...baseSnap,
    temperatures: {
      status: "available",
      value: { cpu_celsius: 55.2, gpu_celsius: 46.2, sensors: [] },
    },
  };

  const a = extractPillTelemetrySummary(baseSnap, "C");
  const b = extractPillTelemetrySummary(jitterSnap, "C");
  const c = extractPillTelemetrySummary(changedSnap, "C");

  assert.equal(pillTelemetryEqual(a, b), true);
  assert.equal(pillTelemetryEqual(a, c), false);
});

test("pillExtrasEqual ignores minor float jitter while catching visible rate or privacy changes", () => {
  const baseExtras = {
    silicon_power: { package_watts: 7.21, cpu_watts: 3, gpu_watts: 1, dram_watts: 1, ane_watts: 0 },
    memory: { used_gb: 14.21, total_gb: 32, pressure_level: "nominal", swap_used_mb: 0, page_ins_per_sec: 0, wired_gb: 2, active_gb: 8, compressed_gb: 1 },
    network: { rx_bytes_per_sec: 1200, tx_bytes_per_sec: 200, interface_name: "en0", local_ip: null, ssid: null, rssi_dbm: null, link_speed_mbps: null },
    agents: [],
    audio: {
      camera_in_use: false,
      mic_in_use_by: null,
      input_muted: false,
      output_volume: 50,
      input_volume: 50,
      now_playing: null,
      output_devices: [],
      input_devices: [],
      app_audio: [],
    },
  };
  const jitter = {
    ...baseExtras,
    silicon_power: { ...baseExtras.silicon_power, package_watts: 7.24 },
    memory: { ...baseExtras.memory, used_gb: 14.24 },
    network: { ...baseExtras.network, rx_bytes_per_sec: 1400 },
  };
  const micChanged = {
    ...baseExtras,
    audio: { ...baseExtras.audio, mic_in_use_by: "zoom.us" },
  };

  const a = extractPillExtrasSummary(baseExtras);
  const b = extractPillExtrasSummary(jitter);
  const c = extractPillExtrasSummary(micChanged);

  assert.equal(pillExtrasEqual(a, b), true);
  assert.equal(pillExtrasEqual(a, c), false);
});

test("samePortsList, sameAwakeStatus, and sameBackendHistoryPayload detect structural equality", () => {
  const port = {
    port: 3000,
    pid: 42,
    process_name: "node",
    bind_address: "127.0.0.1",
    protocol: "tcp",
    is_exposed: false,
    launcher: null,
    project_path: "/tmp/app",
  };
  assert.equal(samePortsList([port], [{ ...port }]), true);
  assert.equal(samePortsList([port], [{ ...port, port: 3001 }]), false);

  const awake = {
    keep_awake_active: true,
    duration_seconds: 1800,
    remaining_seconds: 1200,
    assertions: [{ pid: 10, process_name: "caffeinate", assertion_type: "PreventUserIdleDisplaySleep" }],
    rules: { while_on_ac: true, while_ports_active: false, while_ai_agents_active: false },
    auto_rule_reason: null,
  };
  assert.equal(sameAwakeStatus(awake, { ...awake, assertions: [{ ...awake.assertions[0] }], rules: { ...awake.rules } }), true);
  assert.equal(sameAwakeStatus(awake, { ...awake, remaining_seconds: 1199 }), false);

  const payload = {
    window: "2m",
    samples: [
      { ts_ms: 1000, temp: 50, gpu_pct: 10, fan_rpm: 1500, sys_power: 12 },
      { ts_ms: 2500, temp: 51, gpu_pct: 12, fan_rpm: 1500, sys_power: 12 },
    ],
    recording_active: false,
    active_recording_samples: 0,
    comparison: null,
  };
  assert.equal(sameBackendHistoryPayload(payload, { ...payload, samples: payload.samples.map((s) => ({ ...s })) }), true);
  assert.equal(
    sameBackendHistoryPayload(payload, {
      ...payload,
      samples: [...payload.samples, { ts_ms: 4000, temp: 52, gpu_pct: 12, fan_rpm: 1500, sys_power: 12 }],
    }),
    false,
  );
});
