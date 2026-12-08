#!/bin/bash
# Fast DX loop for StatPulse Rune UI: builds dev profile (with optimized deps)
# and launches with an isolated hook socket without touching /Applications/StatPulse.app.
set -euo pipefail

repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$repo_root"

pkill -f "target/debug/statpulse-rune" 2>/dev/null || true
STATPULSE_HOOK_SOCKET=/tmp/statpulse-rune-hooks.sock \
  exec cargo run --manifest-path "$repo_root/Cargo.toml" -p statpulse-rune -- --open "$@"
