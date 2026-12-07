import type { HardwareTelemetrySnapshot } from "../../types";
import type { HistorySample } from "../../services/thermalHistory";

export function extractHistorySample(snapshot: HardwareTelemetrySnapshot): HistorySample | null {
  const temps = snapshot.temperatures.status === "available" ? snapshot.temperatures.value : null;
  const cpu = temps?.cpu_celsius ?? null;
  if (cpu === null) return null;

  const fanList = snapshot.fans.status === "available" ? snapshot.fans.value : [];
  const bat = snapshot.battery.status === "available" ? snapshot.battery.value : null;

  return {
    time: snapshot.captured_at_unix_ms,
    cpu,
    gpu: temps?.gpu_celsius ?? null,
    fan1Rpm: fanList[0]?.speed_rpm ?? null,
    fan2Rpm: fanList[1]?.speed_rpm ?? null,
    powerWatts: bat?.power_watts ?? null,
    batteryPct: bat?.charge_percent ?? null,
  };
}
