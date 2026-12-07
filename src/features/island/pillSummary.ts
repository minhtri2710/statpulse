import type {
  AwakeStatus,
  HardwareTelemetrySnapshot,
  ListeningPort,
  SystemExtrasSnapshot,
  TelemetryHistoryPayload,
} from "../../types.ts";
import { formatRate } from "../../services/format.ts";
import { displayTemperature, unwrapTelemetry } from "../thermals/display.ts";

export interface PillTelemetrySummary {
  cpuCelsius: number | null;
  gpuCelsius: number | null;
  cpuRounded: number | null;
  gpuRounded: number | null;
  primaryFanRpm: number | null;
  batteryWattsTenths: number | null;
  batteryWatts: number | null;
  thermalTier: 0 | 1 | 2 | 3;
}

export interface PillExtrasSummary {
  packageWattsTenths: number | null;
  packageWatts: number;
  usedGbTenths: number | null;
  usedGb: number | null;
  rxBytesPerSec: number | null;
  rxRateLabel: string;
  agentCount: number;
  cameraActive: boolean;
  micInUseBy: string | null;
  micMuted: boolean;
}

function thermalTierFor(cpuCelsius: number | null): 0 | 1 | 2 | 3 {
  if (cpuCelsius === null || cpuCelsius < 55) return 0;
  if (cpuCelsius < 70) return 1;
  if (cpuCelsius < 85) return 2;
  return 3;
}

export function extractPillTelemetrySummary(
  snapshot: HardwareTelemetrySnapshot | null,
  unit: "C" | "F",
): PillTelemetrySummary {
  const temps = unwrapTelemetry(snapshot?.temperatures);
  const fans = unwrapTelemetry(snapshot?.fans) ?? [];
  const battery = unwrapTelemetry(snapshot?.battery);
  const cpuCelsius = temps?.cpu_celsius ?? null;
  const gpuCelsius = temps?.gpu_celsius ?? null;
  const batteryWatts = battery?.power_watts ?? null;

  return {
    cpuCelsius,
    gpuCelsius,
    cpuRounded: cpuCelsius !== null ? Math.round(displayTemperature(cpuCelsius, unit)) : null,
    gpuRounded: gpuCelsius !== null ? Math.round(displayTemperature(gpuCelsius, unit)) : null,
    primaryFanRpm: fans.length > 0 ? (fans[0]?.speed_rpm ?? 0) : null,
    batteryWattsTenths: batteryWatts !== null ? Math.round(batteryWatts * 10) : null,
    batteryWatts,
    thermalTier: thermalTierFor(cpuCelsius),
  };
}

export function pillTelemetryEqual(
  a: PillTelemetrySummary,
  b: PillTelemetrySummary,
): boolean {
  return (
    a.cpuRounded === b.cpuRounded &&
    a.gpuRounded === b.gpuRounded &&
    a.primaryFanRpm === b.primaryFanRpm &&
    a.batteryWattsTenths === b.batteryWattsTenths &&
    a.thermalTier === b.thermalTier
  );
}

export function extractPillExtrasSummary(
  extras: SystemExtrasSnapshot | null,
): PillExtrasSummary {
  if (!extras) {
    return {
      packageWattsTenths: null,
      packageWatts: 0,
      usedGbTenths: null,
      usedGb: null,
      rxBytesPerSec: null,
      rxRateLabel: "0B",
      agentCount: 0,
      cameraActive: false,
      micInUseBy: null,
      micMuted: false,
    };
  }
  const pkgW = extras.silicon_power.package_watts;
  const usedGb = extras.memory.used_gb;
  const rx = extras.network.rx_bytes_per_sec;
  return {
    packageWattsTenths: Math.round(pkgW * 10),
    packageWatts: pkgW,
    usedGbTenths: Math.round(usedGb * 10),
    usedGb,
    rxBytesPerSec: rx,
    rxRateLabel: formatRate(rx),
    agentCount: extras.agents.length,
    cameraActive: Boolean(extras.audio.camera_in_use),
    micInUseBy: extras.audio.mic_in_use_by ?? null,
    micMuted: extras.audio.input_muted ?? false,
  };
}

export function pillExtrasEqual(a: PillExtrasSummary, b: PillExtrasSummary): boolean {
  return (
    a.packageWattsTenths === b.packageWattsTenths &&
    a.usedGbTenths === b.usedGbTenths &&
    a.rxRateLabel === b.rxRateLabel &&
    a.agentCount === b.agentCount &&
    a.cameraActive === b.cameraActive &&
    a.micInUseBy === b.micInUseBy &&
    a.micMuted === b.micMuted
  );
}

export function samePortsList(
  a: readonly ListeningPort[],
  b: readonly ListeningPort[],
): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i];
    const y = b[i];
    if (
      x.port !== y.port ||
      x.pid !== y.pid ||
      x.bind_address !== y.bind_address ||
      x.is_exposed !== y.is_exposed ||
      x.process_name !== y.process_name ||
      x.launcher !== y.launcher ||
      x.project_path !== y.project_path
    ) {
      return false;
    }
  }
  return true;
}

export function sameAwakeStatus(a: AwakeStatus, b: AwakeStatus): boolean {
  if (a === b) return true;
  if (
    a.keep_awake_active !== b.keep_awake_active ||
    a.duration_seconds !== b.duration_seconds ||
    a.remaining_seconds !== b.remaining_seconds ||
    a.auto_rule_reason !== b.auto_rule_reason ||
    a.rules.while_on_ac !== b.rules.while_on_ac ||
    a.rules.while_ports_active !== b.rules.while_ports_active ||
    a.rules.while_ai_agents_active !== b.rules.while_ai_agents_active ||
    a.assertions.length !== b.assertions.length
  ) {
    return false;
  }
  for (let i = 0; i < a.assertions.length; i++) {
    if (
      a.assertions[i].pid !== b.assertions[i].pid ||
      a.assertions[i].process_name !== b.assertions[i].process_name ||
      a.assertions[i].assertion_type !== b.assertions[i].assertion_type
    ) {
      return false;
    }
  }
  return true;
}

export function sameBackendHistoryPayload(
  a: TelemetryHistoryPayload | null,
  b: TelemetryHistoryPayload,
): boolean {
  if (a === null) return false;
  if (a === b) return true;
  if (
    a.window !== b.window ||
    a.recording_active !== b.recording_active ||
    a.active_recording_samples !== b.active_recording_samples ||
    a.samples.length !== b.samples.length
  ) {
    return false;
  }
  const len = a.samples.length;
  if (len > 0) {
    const aFirst = a.samples[0];
    const bFirst = b.samples[0];
    const aLast = a.samples[len - 1];
    const bLast = b.samples[len - 1];
    if (
      aFirst.ts_ms !== bFirst.ts_ms ||
      aLast.ts_ms !== bLast.ts_ms ||
      aLast.temp !== bLast.temp ||
      aLast.fan_rpm !== bLast.fan_rpm
    ) {
      return false;
    }
  }
  const ac = a.comparison;
  const bc = b.comparison;
  if ((ac === null) !== (bc === null)) return false;
  if (ac && bc) {
    if (
      ac.current.label !== bc.current.label ||
      ac.current.duration_secs !== bc.current.duration_secs ||
      ac.baseline.label !== bc.baseline.label ||
      ac.delta_avg_temp !== bc.delta_avg_temp
    ) {
      return false;
    }
  }
  return true;
}
