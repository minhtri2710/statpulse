import { memo, useId, useMemo } from "react";
import { TrendingUp } from "lucide-react";
import type { HistorySample, HistoryWindow } from "../../services/thermalHistory";
import { buildTemperatureChartGeometry } from "./chartGeometry";
import { formatTempShort } from "./display";

interface TemperatureChartProps {
  history: HistorySample[];
  windowLabel: HistoryWindow;
  unit: "C" | "F";
}

const CHART_WIDTH = 340;
const CHART_HEIGHT = 64;

export const TemperatureChart = memo(function TemperatureChart({
  history,
  windowLabel,
  unit,
}: TemperatureChartProps) {
  const gradPrefix = useId();
  const cpuGradientId = `${gradPrefix}-cpu`;
  const gpuGradientId = `${gradPrefix}-gpu`;

  const geometry = useMemo(
    () => buildTemperatureChartGeometry(history, CHART_WIDTH, CHART_HEIGHT),
    [history],
  );
  if (!geometry) return null;

  const { cpuPoints, gpuPoints, latestCpu, latestGpu } = geometry;
  const width = CHART_WIDTH;
  const height = CHART_HEIGHT;

  return (
    <div className="glass-card p-2.5 rounded-xl flex flex-col gap-1.5">
      <div className="flex items-center justify-between gap-2 whitespace-nowrap">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-slate-300 shrink-0">
          <TrendingUp className="w-3.5 h-3.5 text-cyan-400" />
          Temp History ({windowLabel})
        </div>
        <div className="flex items-center gap-2.5 text-[10px] shrink-0">
          <span className="flex items-center gap-1 font-mono" style={{ color: "var(--acc)" }}>
            <span className="w-1.5 h-1.5 rounded-full inline-block" style={{ background: "var(--acc)" }} />
            CPU: {formatTempShort(latestCpu, unit)}
          </span>
          <span className="flex items-center gap-1 font-mono" style={{ color: "var(--warn)" }}>
            <span className="w-1.5 h-1.5 rounded-full inline-block" style={{ background: "var(--warn)" }} />
            GPU: {latestGpu === null ? "--" : formatTempShort(latestGpu, unit)}
          </span>
        </div>
      </div>

      <div className="relative w-full h-11 bg-slate-950/60 rounded-lg overflow-hidden border border-white/5 pt-0.5">
        <svg
          viewBox={`0 0 ${width} ${height}`}
          preserveAspectRatio="none"
          className="w-full h-full overflow-visible"
        >
          <defs>
            <linearGradient id={cpuGradientId} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--acc)" stopOpacity="0.3" />
              <stop offset="100%" stopColor="var(--acc)" stopOpacity="0.0" />
            </linearGradient>
            <linearGradient id={gpuGradientId} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--warn)" stopOpacity="0.25" />
              <stop offset="100%" stopColor="var(--warn)" stopOpacity="0.0" />
            </linearGradient>
          </defs>
          <line
            x1="0"
            y1={height * 0.25}
            x2={width}
            y2={height * 0.25}
            stroke="rgba(255,255,255,0.05)"
            strokeDasharray="3 3"
            vectorEffect="non-scaling-stroke"
          />
          <line
            x1="0"
            y1={height * 0.75}
            x2={width}
            y2={height * 0.75}
            stroke="rgba(255,255,255,0.05)"
            strokeDasharray="3 3"
            vectorEffect="non-scaling-stroke"
          />
          <polygon
            points={`0,${height} ${cpuPoints} ${width},${height}`}
            fill={`url(#${cpuGradientId})`}
          />
          <polyline
            fill="none"
            stroke="var(--acc)"
            strokeWidth="2"
            vectorEffect="non-scaling-stroke"
            strokeLinecap="round"
            strokeLinejoin="round"
            points={cpuPoints}
          />

          {gpuPoints && (
            <>
              <polygon
                points={`0,${height} ${gpuPoints} ${width},${height}`}
                fill={`url(#${gpuGradientId})`}
              />
              <polyline
                fill="none"
                stroke="var(--warn)"
                strokeWidth="1.5"
                vectorEffect="non-scaling-stroke"
                strokeLinecap="round"
                strokeLinejoin="round"
                points={gpuPoints}
              />
            </>
          )}
        </svg>
      </div>
    </div>
  );
});
