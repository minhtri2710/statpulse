#!/usr/bin/env bash
# Runs the ignored perf probe 3 times and prints median and min-max per scenario.
# Usage: scripts/perf/probe.sh [runs]   (PERF_PROBE_SECS controls measured seconds, default 60)
set -euo pipefail
cd "$(dirname "$0")/../.."
RUNS="${1:-3}"
OUT="$(mktemp)"
trap 'rm -f "$OUT"' EXIT

for i in $(seq 1 "$RUNS"); do
  echo "== probe run $i/$RUNS" >&2
  cargo test --release --manifest-path src-tauri/Cargo.toml --lib perf_probe::scenario \
    -- --ignored --nocapture --test-threads=1 2>/dev/null | sed -n 's/.*PERF_JSON //p' >>"$OUT"
done

python3 - "$OUT" <<'EOF'
import json, statistics, sys, collections
rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
by = collections.defaultdict(list)
for r in rows:
    by[r["scenario"]].append(r)

def span(vals):
    return f"{statistics.median(vals):.3f} [{min(vals):.3f}-{max(vals):.3f}]"

for scen, rs in by.items():
    print(f"\n### {scen}  (runs={len(rs)}, median [min-max])")
    for k in ("cpu_self_s", "cpu_children_s", "cpu_total_s", "cpu_pct_one_core"):
        print(f"  {k:18s} {span([r[k] for r in rs])}")
    names = sorted({n for r in rs for n in r["collectors"]})
    for n in names:
        p50 = [r["collectors"][n]["p50_ms"] for r in rs if n in r["collectors"]]
        p95 = [r["collectors"][n]["p95_ms"] for r in rs if n in r["collectors"]]
        calls = [r["collectors"][n]["calls"] for r in rs if n in r["collectors"]]
        print(f"  {n:34s} calls~{int(statistics.median(calls)):3d} p50={statistics.median(p50):8.2f}ms p95={statistics.median(p95):8.2f}ms")
EOF
