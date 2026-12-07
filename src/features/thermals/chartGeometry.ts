import type { HistorySample } from "../../services/thermalHistory.ts";

export interface TemperatureChartGeometry {
  cpuPoints: string;
  gpuPoints: string;
  latestCpu: number;
  latestGpu: number | null;
}

/**
 * Computes SVG polyline coordinates and latest readings for the temperature
 * history chart in two linear passes without intermediate array allocations.
 */
export function buildTemperatureChartGeometry(
  history: readonly HistorySample[],
  width = 340,
  height = 64,
): TemperatureChartGeometry | null {
  if (history.length < 2) return null;

  let dataMin = Infinity;
  let dataMax = -Infinity;
  for (let i = 0; i < history.length; i++) {
    const sample = history[i];
    if (sample.cpu < dataMin) dataMin = sample.cpu;
    if (sample.cpu > dataMax) dataMax = sample.cpu;
    if (sample.gpu !== null) {
      if (sample.gpu < dataMin) dataMin = sample.gpu;
      if (sample.gpu > dataMax) dataMax = sample.gpu;
    }
  }

  const minTemp = dataMin - 5;
  const maxTemp = dataMax + 5;
  const range = maxTemp - minTemp || 1;
  const firstTime = history[0].time;
  const lastSample = history[history.length - 1];
  const duration = Math.max(1, lastSample.time - firstTime);
  const plotH = height - 8;

  const cpuParts: string[] = [];
  const gpuParts: string[] = [];
  for (let i = 0; i < history.length; i++) {
    const sample = history[i];
    const x = ((sample.time - firstTime) / duration) * width;
    const cpuY = height - ((sample.cpu - minTemp) / range) * plotH - 4;
    cpuParts.push(`${x},${cpuY}`);
    if (sample.gpu !== null) {
      const gpuY = height - ((sample.gpu - minTemp) / range) * plotH - 4;
      gpuParts.push(`${x},${gpuY}`);
    }
  }

  return {
    cpuPoints: cpuParts.join(" "),
    gpuPoints: gpuParts.join(" "),
    latestCpu: lastSample.cpu,
    latestGpu: lastSample.gpu,
  };
}
