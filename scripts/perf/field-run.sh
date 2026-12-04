#!/usr/bin/env bash
# Field measurement of the real GUI with an isolated HOME (never touches the real profile).
# Usage: scripts/perf/field-run.sh <path/to/StatPulse.app> <collapsed|expanded> <secs> [--memgrowth]
set -euo pipefail
APP_ARG="${1:?path to StatPulse.app}"
APP="$(cd "$APP_ARG" && pwd)"
MODE="${2:?collapsed|expanded}"
SECS="${3:-120}"
MEMGROWTH="${4:-}"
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

before_pids="$(pgrep -f com.apple.WebKit.WebContent | sort || true)"
HOME="$FAKE_HOME" "$BIN" >"$TMP/sp-perf.log" 2>&1 &
APP_PID=$!
sleep 20
kill -0 "$APP_PID" 2>/dev/null || { echo "app exited early; see $TMP/sp-perf.log" >&2; exit 1; }
after_pids="$(pgrep -f com.apple.WebKit.WebContent | sort || true)"
WEB_PIDS="$(comm -13 <(echo "$before_pids") <(echo "$after_pids") | tr '\n' ' ')"

if [ "$MODE" = "expanded" ]; then
  HOME="$FAKE_HOME" open -a "$APP" 'statpulse://open/home' || true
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
footprint_mb() { # pid... -> MB
  python3 - "$@" <<'EOF'
import re, subprocess, sys
tot = 0.0
for pid in sys.argv[1:]:
    out = subprocess.run(["vmmap", "--summary", pid], capture_output=True, text=True).stdout
    m = re.search(r"Physical footprint:\s+([\d.]+)([KMGT])", out)
    if m:
        v = float(m.group(1)); u = m.group(2)
        tot += v / 1024 if u == "K" else v * 1024 if u == "G" else v * 1024 * 1024 if u == "T" else v
        continue
    out = subprocess.run(["footprint", "-p", pid], capture_output=True, text=True).stdout
    m = re.search(r"Footprint:\s+([\d.]+)\s*(KB|MB|GB)", out) or re.search(r"phys_footprint:\s+([\d.]+)\s*(KB|MB|GB)", out)
    if m:
        v = float(m.group(1)); u = m.group(2)
        tot += v / 1024 if u == "KB" else v * 1024 if u == "GB" else v
print(f"{tot:.1f}")
EOF
}

sleep 30 # warm-up
a0=$(cputime "$APP_PID"); w0=$(cputime $WEB_PIDS)
fa0=$(footprint_mb "$APP_PID"); fw0=$(footprint_mb $WEB_PIDS)
t0=$(python3 -c 'import time;print(time.time())')
if [ "$MEMGROWTH" = "--memgrowth" ]; then
  sleep 100 # reach ~2 min after launch
  m2a=$(footprint_mb "$APP_PID"); m2w=$(footprint_mb $WEB_PIDS)
  sleep $((SECS - 100))
else
  sleep "$SECS"
fi
t1=$(python3 -c 'import time;print(time.time())')
a1=$(cputime "$APP_PID"); w1=$(cputime $WEB_PIDS)
fa1=$(footprint_mb "$APP_PID"); fw1=$(footprint_mb $WEB_PIDS)

python3 - <<EOF
import json
wall = $t1 - $t0
da = $a1 - $a0; dw = $w1 - $w0
print("FIELD_JSON " + json.dumps({
  "app": "$APP", "mode": "$MODE", "wall_s": round(wall, 1),
  "statpulse_cpu_s": round(da, 3), "statpulse_cpu_pct": round(da / wall * 100, 2),
  "webcontent_cpu_s": round(dw, 3), "webcontent_cpu_pct": round(dw / wall * 100, 2),
  "statpulse_footprint_mb": [$fa0, $fa1], "webcontent_footprint_mb": [$fw0, $fw1],
  "web_pids": "$WEB_PIDS".split(),
  "memgrowth_2min_mb": [${m2a:-0}, ${m2w:-0}],
}))
EOF

kill -TERM "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
echo "isolated profile files in $FAKE:" >&2
ls -1 "$FAKE" >&2 || true
rm -rf "$FAKE_HOME"
