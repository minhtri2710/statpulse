---
status: accepted
---

# Extend privileged hardware actuation for battery charge limiting and system power modes

Extends ADR-0005. `com.statpulse.fan-actuation` retains its single-daemon Unix domain socket (`confirmed-actuation.sock`) authorized for the active console user via `getpeereid(3)`, and adds bounded hardware actuation commands:

- `ChargeControlStatus` / `SetChargingEnabled`: Probes Apple SMC keys (`CHTE` 4-byte `ui32` on newer Apple Silicon, falling back to `CH0B`/`CH0C` 1-byte switches) and verifies readback after every write. Unsupported or entitlement-locked firmware (`kIOReturnNotPrivileged` or zero-size placeholders) is reported cleanly without faking hardware limits.
- `SetPowerMode`: Executes bounded `/usr/bin/pmset -a` transitions between `low`, `auto`, and `high`.
- `PurgeRam`: Executes `/usr/sbin/purge` on user request.

## Fail-safe invariants

1. **Always restore charging enabled**: Daemon startup, shutdown, console-user transition, `RestoreAll`, and heartbeat lease expiry restore both all fans to **System Auto** and battery charging to enabled whenever charge control is supported and currently inhibited.
2. **Critical battery floor**: The Rust `charge_policy` evaluator unconditionally forces charging enabled if battery state of charge drops below 15%.
3. **Heartbeat lease**: While charging is inhibited by StatPulse, the client maintains the same 5-second heartbeat lease used for fan actuation; if the app crashes or exits unexpectedly, the daemon restores normal charging automatically.
