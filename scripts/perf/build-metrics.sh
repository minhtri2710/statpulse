#!/usr/bin/env bash
# Build-time and binary-size metrics.
# Usage: scripts/perf/build-metrics.sh [--runs N] [--skip-dev] [--budget-bytes N]
set -euo pipefail
cd "$(dirname "$0")/../.."
RUNS=3
SKIP_DEV=0
BUDGET=""
while [ $# -gt 0 ]; do
  case "$1" in
    --runs) RUNS="$2"; shift 2 ;;
    --skip-dev) SKIP_DEV=1; shift ;;
    --budget-bytes) BUDGET="$2"; shift 2 ;;
    *) echo "unknown arg $1" >&2; exit 2 ;;
  esac
done
MANIFEST=src-tauri/Cargo.toml
TARGET_DIR="$(cargo metadata --manifest-path "$MANIFEST" --format-version 1 --no-deps | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')"

time_builds() { # label, cargo args...
  local label="$1"; shift
  cargo build --manifest-path "$MANIFEST" "$@" >/dev/null 2>&1 # warm
  local times=()
  for _ in $(seq 1 "$RUNS"); do
    touch src-tauri/src/lib.rs
    local s e
    s=$(python3 -c 'import time;print(time.time())')
    cargo build --manifest-path "$MANIFEST" "$@" >/dev/null 2>&1
    e=$(python3 -c 'import time;print(time.time())')
    times+=("$(python3 -c "print(round($e-$s,1))")")
  done
  python3 - "$label" "${times[@]}" <<'EOF'
import statistics, sys
label, vals = sys.argv[1], [float(v) for v in sys.argv[2:]]
print(f"{label}: median {statistics.median(vals):.1f}s  min-max [{min(vals):.1f}-{max(vals):.1f}]  runs={vals}")
EOF
}

time_builds "release rebuild (--release --bins)" --release --bins
SIZE=$(stat -f%z "$TARGET_DIR/release/statpulse")
echo "size statpulse (release): $SIZE bytes"
# fan-actuation-daemon needs the daemon-bin feature
cargo build --manifest-path "$MANIFEST" --release --features daemon-bin --bin fan-actuation-daemon >/dev/null 2>&1 || true
[ -f "$TARGET_DIR/release/fan-actuation-daemon" ] && echo "size fan-actuation-daemon (release): $(stat -f%z "$TARGET_DIR/release/fan-actuation-daemon") bytes"
if [ "$SKIP_DEV" -eq 0 ]; then
  time_builds "dev rebuild (--bins)" --bins
fi
if [ -n "$BUDGET" ] && [ "$SIZE" -gt "$BUDGET" ]; then
  echo "FAIL: statpulse $SIZE > budget $BUDGET" >&2
  exit 1
fi
