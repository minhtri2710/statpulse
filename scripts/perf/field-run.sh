#!/usr/bin/env bash
# Field measurement of the real GUI with an isolated HOME (never touches the real profile).
# Usage: scripts/perf/field-run.sh <path/to/StatPulse.app> <collapsed|expanded> <secs> [--memgrowth] [--max-cpu-pct N] [--max-footprint-mb N]
set -euo pipefail
APP_ARG="${1:?path to StatPulse.app}"
APP="$(cd "$APP_ARG" && pwd)"
MODE="${2:?collapsed|expanded}"
SECS="${3:-120}"
shift 3 || shift $#
MEMGROWTH=""
MAX_CPU_PCT=""
MAX_FOOTPRINT_MB=""
while [ $# -gt 0 ]; do
  case "$1" in
    --memgrowth) MEMGROWTH="--memgrowth"; shift ;;
    --max-cpu-pct) MAX_CPU_PCT="${2:?missing --max-cpu-pct value}"; shift 2 ;;
    --max-footprint-mb) MAX_FOOTPRINT_MB="${2:?missing --max-footprint-mb value}"; shift 2 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done
BIN="$APP/Contents/MacOS/statpulse"
REAL="$HOME/Library/Application Support/com.statpulse.app"
TMP="${TMPDIR:-/tmp}"
FAKE_HOME="$TMP/statpulse-perf-home"
FAKE="$FAKE_HOME/Library/Application Support/com.statpulse.app"

if pgrep -f /Applications/StatPulse.app/Contents/MacOS/statpulse >/dev/null; then
  echo "refusing to run: /Applications/StatPulse.app is running (quit it first)" >&2
  exit 1
fi
if pgrep -f "$BIN" >/dev/null; then
  echo "refusing to run: $BIN already running" >&2
  exit 1
fi

rm -rf "$FAKE_HOME"
mkdir -p "$FAKE"
cp "$REAL/thermal-policy.json" "$FAKE/" 2>/dev/null || true
python3 - "$REAL/application-preferences.json" "$FAKE/application-preferences.json" "$MODE" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1]))
p = d.get("preferences", d)
p["launch_at_login"] = False
p["layout_density"] = "comfortable" if sys.argv[3] == "expanded" else "dynamic_island"
p["telemetry_interval_ms"] = 1500
json.dump(d, open(sys.argv[2], "w"), indent=2)
EOF

args=()
if [ "$MODE" = "expanded" ]; then
  args+=(--open)
fi
HOME="$FAKE_HOME" "$BIN" ${args[@]+"${args[@]}"} >"$TMP/sp-perf.log" 2>&1 &
APP_PID=$!
sleep 20
kill -0 "$APP_PID" 2>/dev/null || { echo "app exited early; see $TMP/sp-perf.log" >&2; exit 1; }

if [ "$MODE" = "expanded" ]; then
  sleep 5
  PROC_COUNT="$(pgrep -f "$BIN" | wc -l | tr -d ' ')"
  if [ "$PROC_COUNT" -ne 1 ]; then
    echo "expected 1 running $BIN process, found $PROC_COUNT" >&2
  fi
  screencapture -x "$TMP/sp-expanded.png" || true
fi

cputime() { # pid... -> total seconds
  python3 - "$@" <<'EOF'
import subprocess, sys
tot = 0.0
for pid in sys.argv[1:]:
    out = subprocess.run(["ps", "-o", "time=", "-p", pid], capture_output=True, text=True).stdout.strip()
    if not out:
        continue
    parts = out.split(":")
    secs = 0.0
    for p in parts:
        secs = secs * 60 + float(p)
    tot += secs
print(f"{tot:.3f}")
EOF
}
footprint_mb() { # pid... -> "current_mb peak_mb"
  python3 - "$@" <<'EOF'
import re, subprocess, sys
tot = 0.0
peak_tot = 0.0
def to_mb(val, unit):
    v = float(val)
    if unit in ("K", "KB"): return v / 1024.0
    if unit in ("G", "GB"): return v * 1024.0
    if unit in ("T", "TB"): return v * 1024.0 * 1024.0
    return v
for pid in sys.argv[1:]:
    out = subprocess.run(["vmmap", "--summary", pid], capture_output=True, text=True).stdout
    m = re.search(r"Physical footprint:\s+([\d.]+)([KMGT])", out)
    mp = re.search(r"Physical footprint \(peak\):\s+([\d.]+)([KMGT])", out)
    if m:
        cur = to_mb(m.group(1), m.group(2))
        tot += cur
        peak_tot += to_mb(mp.group(1), mp.group(2)) if mp else cur
        continue
    out = subprocess.run(["footprint", "-p", pid], capture_output=True, text=True).stdout
    m = re.search(r"Footprint:\s+([\d.]+)\s*(KB|MB|GB)", out) or re.search(r"phys_footprint:\s+([\d.]+)\s*(KB|MB|GB)", out)
    if m:
        cur = to_mb(m.group(1), m.group(2))
        tot += cur
        peak_tot += cur
print(f"{tot:.1f} {peak_tot:.1f}")
EOF
}

sleep 30 # warm-up
a0=$(cputime "$APP_PID")
read -r fa0 _ < <(footprint_mb "$APP_PID")
t0=$(python3 -c 'import time;print(time.time())')
if [ "$MEMGROWTH" = "--memgrowth" ]; then
  sleep 100 # reach ~2 min after launch
  read -r m2a _ < <(footprint_mb "$APP_PID")
  sleep $((SECS - 100))
else
  sleep "$SECS"
fi
t1=$(python3 -c 'import time;print(time.time())')
a1=$(cputime "$APP_PID")
read -r fa1 peak_mb < <(footprint_mb "$APP_PID")

kill -TERM "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
echo "isolated profile files in $FAKE:" >&2
ls -1 "$FAKE" >&2 || true
rm -rf "$FAKE_HOME"

python3 - <<EOF
import json, sys
wall = $t1 - $t0
da = $a1 - $a0
cpu_pct = round(da / wall * 100, 2)
end_mb = float("$fa1")
peak_mb = float("$peak_mb")
print("FIELD_JSON " + json.dumps({
  "app": "$APP", "mode": "$MODE", "wall_s": round(wall, 1),
  "statpulse_cpu_s": round(da, 3), "statpulse_cpu_pct": cpu_pct,
  "statpulse_footprint_mb": [float("$fa0"), end_mb],
  "statpulse_peak_footprint_mb": peak_mb,
  "memgrowth_2min_mb": ${m2a:-0},
}))
max_cpu = "${MAX_CPU_PCT}"
max_fp = "${MAX_FOOTPRINT_MB}"
failed = False
if max_cpu and cpu_pct > float(max_cpu):
    print(f"FAIL: statpulse_cpu_pct {cpu_pct}% > max {max_cpu}%", file=sys.stderr)
    failed = True
if max_fp and end_mb > float(max_fp):
    print(f"FAIL: statpulse_footprint_mb {end_mb} MB > max {max_fp} MB", file=sys.stderr)
    failed = True
if failed:
    sys.exit(1)
EOF
