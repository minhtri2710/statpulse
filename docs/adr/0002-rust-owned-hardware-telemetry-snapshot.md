---
status: accepted
---

# Use a Rust-owned Hardware telemetry snapshot

StatPulse will expose one Rust-owned Hardware telemetry snapshot with unit-bearing fields and explicit `available`, `not_present`, or `unavailable` states. SMC, IOKit, and fixture adapters remain behind the telemetry module seam, TypeScript types are generated from the Rust contract, and fake display fallbacks are not permitted. This increases contract ceremony but improves locality, gives tests a hardware-independent interface, and prevents Thermal policy from acting on invented measurements.

With the replacement of the web UI by Rune, all app consumers use the Rust contract directly and no longer generate TypeScript types. The snapshot and availability decisions remain unchanged.
