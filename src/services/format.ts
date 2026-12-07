/**
 * Builds an SVG `<polyline points="..." />` string directly from an item array
 * without allocating intermediate mapped or filtered arrays.
 */
export function sparkPointsFrom<T>(
  items: readonly T[],
  pick: (item: T) => number | null | undefined,
  minFloor?: number,
  width = 100,
  height = 14,
): string {
  const padY = Math.min(2, height / 4);
  const baseline = height - padY;

  let count = 0;
  let firstVal = 0;
  let dataMin = Infinity;
  let dataMax = -Infinity;
  for (let i = 0; i < items.length; i++) {
    const v = pick(items[i]);
    if (v === null || v === undefined) continue;
    if (count === 0) firstVal = v;
    if (v < dataMin) dataMin = v;
    if (v > dataMax) dataMax = v;
    count += 1;
  }

  if (count === 0) return `0,${baseline} ${width},${baseline}`;

  const minVal = minFloor !== undefined ? Math.min(minFloor, dataMin) : dataMin - 2;
  const maxVal = dataMax + 2;
  const span = Math.max(maxVal - minVal, 1);
  const plotH = Math.max(height - padY * 2, 1);

  if (count === 1) {
    const y = (baseline - ((firstVal - minVal) / span) * plotH).toFixed(1);
    return `0.0,${y} ${width.toFixed(1)},${y}`;
  }

  const parts: string[] = [];
  const denom = count - 1;
  let seen = 0;
  for (let i = 0; i < items.length; i++) {
    const v = pick(items[i]);
    if (v === null || v === undefined) continue;
    const x = (seen / denom) * width;
    const y = baseline - ((v - minVal) / span) * plotH;
    parts.push(`${x.toFixed(1)},${y.toFixed(1)}`);
    seen += 1;
  }
  return parts.join(" ");
}

export function sparkPoints(
  values: number[],
  minFloor?: number,
  width = 100,
  height = 14,
): string {
  return sparkPointsFrom(values, (v) => v, minFloor, width, height);
}

export function formatMemory(mb: number): string {
  if (mb >= 1024) return `${(mb / 1024).toFixed(1)}G`;
  return `${Math.round(mb)}M`;
}

export function formatRate(bytesPerSec: number): string {
  if (bytesPerSec >= 1024 * 1024) return `${(bytesPerSec / (1024 * 1024)).toFixed(1)}M`;
  if (bytesPerSec >= 1024) return `${Math.round(bytesPerSec / 1024)}K`;
  return `${Math.round(bytesPerSec)}B`;
}

export function formatDuration(secs: number): string {
  const hrs = Math.floor(secs / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  if (hrs > 0) return mins > 0 ? `${hrs}h ${mins}m` : `${hrs}h`;
  if (mins > 0) return `${mins}m`;
  return `${secs}s`;
}

export function unavailableReason(
  availability:
    | { status: "available" }
    | { status: "not_present" }
    | { status: "unavailable"; reason: string },
  notPresentMessage: string,
) {
  return availability.status === "unavailable" ? availability.reason : notPresentMessage;
}
