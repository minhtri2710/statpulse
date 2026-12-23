use crate::application_preferences::contract::ChargeLimitPreferences;
use crate::fan_actuation::client;
use crate::hardware_telemetry::contract::BatteryReading;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChargeControlState {
    pub supported: bool,
    pub backend: String,
    pub helper_ready: bool,
    pub charging_enabled: Option<bool>,
    pub holding_reason: Option<String>,
    pub top_up_active: bool,
    pub power_mode: String,
}

#[derive(Debug, Clone, Default)]
pub struct ChargePolicyRuntime {
    pub holding: bool,
    pub heat_inhibited: bool,
    pub top_up_active: bool,
    pub top_up_charging_seen: bool,
    pub last_applied_enabled: Option<bool>,
    pub last_reason: Option<String>,
}

/// Pure policy evaluator returning `(desired_charging_enabled, holding_reason)`
/// when hardware charge control should be enforced or restored.
pub fn evaluate_charge_policy(
    prefs: &ChargeLimitPreferences,
    runtime: &mut ChargePolicyRuntime,
    battery: &BatteryReading,
) -> (bool, Option<String>) {
    let pct = battery.charge_percent;
    let temp = battery.temperature_celsius;

    // 1. Critical safety floor: never inhibit charging below 15%.
    if pct.is_some_and(|p| p < 15) {
        runtime.holding = false;
        runtime.heat_inhibited = false;
        runtime.last_reason = None;
        return (true, None);
    }

    // 2. One-shot Top Up to 100%: clears automatically once charged or unplugged.
    if runtime.top_up_active {
        // macOS reports charging only some time after the hold is released, so
        // "not charging" means unplugged only once charging has been seen.
        runtime.top_up_charging_seen |= battery.is_charging == Some(true);
        if pct.is_some_and(|p| p >= 99)
            || (battery.is_charging == Some(false) && runtime.top_up_charging_seen)
        {
            runtime.top_up_active = false;
            runtime.top_up_charging_seen = false;
        } else {
            let reason = Some("Top Up to 100%".to_string());
            runtime.holding = false;
            runtime.last_reason = reason.clone();
            return (true, reason);
        }
    }

    // 3. Battery Heat Protection with 3°C hysteresis.
    if prefs.heat_protection_enabled {
        let limit_c = f64::from(prefs.heat_protection_celsius);
        if let Some(t) = temp {
            if t >= limit_c {
                runtime.heat_inhibited = true;
            } else if t <= limit_c - 3.0 {
                runtime.heat_inhibited = false;
            }
        }
        if runtime.heat_inhibited {
            let reason = Some(format!(
                "Heat Protection (≥{}°C)",
                prefs.heat_protection_celsius
            ));
            runtime.last_reason = reason.clone();
            return (false, reason);
        }
    } else {
        runtime.heat_inhibited = false;
    }

    // 4. Charge Limit + Sailing Mode band.
    if prefs.enabled && prefs.limit_percent < 100 {
        let ceiling = i32::from(prefs.limit_percent);
        let floor = if prefs.sailing_enabled {
            ceiling.saturating_sub(i32::from(prefs.sailing_delta_percent))
        } else {
            ceiling - 1
        };

        if let Some(p) = pct {
            if p >= ceiling {
                runtime.holding = true;
            } else if p <= floor {
                runtime.holding = false;
            }
        }

        if runtime.holding {
            let reason = if prefs.sailing_enabled {
                Some(format!("Sailing ({floor}–{ceiling}%)"))
            } else {
                Some(format!("Holding at {ceiling}%"))
            };
            runtime.last_reason = reason.clone();
            return (false, reason);
        }
    } else {
        runtime.holding = false;
    }

    runtime.last_reason = None;
    (true, None)
}

/// Enforces the policy on the hardware. An inhibited hold is re-asserted on
/// every call: the helper's fail-safe lease releases it after 5s without a
/// heartbeat, and any fan `RestoreAll` (fan mode change, sleep) re-enables
/// charging without this runtime knowing.
pub fn enforce_charge_policy(
    prefs: &ChargeLimitPreferences,
    battery: &BatteryReading,
    runtime: &mut ChargePolicyRuntime,
) {
    // A tick already running when sleep begins must not inhibit charging again
    // after the sleep restore: nothing would release it until wake.
    crate::power_management::while_awake(|| {
        enforce_with(prefs, battery, runtime, client::set_charging_enabled);
    });
}

fn enforce_with(
    prefs: &ChargeLimitPreferences,
    battery: &BatteryReading,
    runtime: &mut ChargePolicyRuntime,
    mut set_charging_enabled: impl FnMut(bool) -> Result<(), String>,
) {
    let (desired, _) = evaluate_charge_policy(prefs, runtime, battery);
    let applied = if desired {
        runtime.last_applied_enabled == Some(false) && set_charging_enabled(true).is_ok()
    } else {
        set_charging_enabled(false).is_ok()
    };
    if applied {
        runtime.last_applied_enabled = Some(desired);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power_management::PowerState;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    fn bat(pct: i32, temp: f64, charging: bool) -> BatteryReading {
        BatteryReading {
            charge_percent: Some(pct),
            temperature_celsius: Some(temp),
            is_charging: Some(charging),
            cycle_count: Some(50),
            power_watts: Some(12.0),
        }
    }

    #[test]
    fn enforces_cap_and_sailing_band_hysteresis() {
        let prefs = ChargeLimitPreferences {
            enabled: true,
            limit_percent: 80,
            sailing_enabled: true,
            sailing_delta_percent: 5,
            heat_protection_enabled: true,
            heat_protection_celsius: 38,
        };
        let mut rt = ChargePolicyRuntime::default();

        // Below cap: charging allowed.
        assert_eq!(
            evaluate_charge_policy(&prefs, &mut rt, &bat(78, 30.0, true)),
            (true, None)
        );
        // Reaches 80%: inhibits and enters Sailing (75-80%).
        let (enabled, reason) = evaluate_charge_policy(&prefs, &mut rt, &bat(80, 30.0, true));
        assert!(!enabled);
        assert_eq!(reason.as_deref(), Some("Sailing (75–80%)"));

        // Drifts down to 76%: stays inhibited inside sailing band.
        assert!(!evaluate_charge_policy(&prefs, &mut rt, &bat(76, 30.0, false)).0);
        // Hits 75% floor: resumes charging.
        assert_eq!(
            evaluate_charge_policy(&prefs, &mut rt, &bat(75, 30.0, false)),
            (true, None)
        );
    }

    #[test]
    fn top_up_survives_the_delay_before_charging_is_reported() {
        let prefs = ChargeLimitPreferences {
            enabled: true,
            limit_percent: 80,
            sailing_enabled: false,
            ..Default::default()
        };
        let mut rt = ChargePolicyRuntime::default();
        let mut writes = Vec::new();
        let mut tick = |rt: &mut ChargePolicyRuntime, charging| {
            enforce_with(&prefs, &bat(80, 30.0, charging), rt, |on| {
                writes.push(on);
                Ok(())
            });
        };
        tick(&mut rt, false);
        rt.top_up_active = true;
        // macOS still reports "not charging" on the first tick after release.
        tick(&mut rt, false);
        tick(&mut rt, false);
        assert!(rt.top_up_active);
        tick(&mut rt, true);
        // Unplugged after charging began: the top up is over.
        tick(&mut rt, false);
        assert!(!rt.top_up_active);
        assert_eq!(writes, vec![false, true, false]);
    }

    #[test]
    fn hold_is_reasserted_every_tick_but_never_while_going_to_sleep() {
        let prefs = ChargeLimitPreferences {
            enabled: true,
            limit_percent: 80,
            sailing_enabled: false,
            ..Default::default()
        };
        let mut rt = ChargePolicyRuntime::default();
        let mut writes = Vec::new();
        let power = PowerState::new();
        for is_sleeping in [false, false, true, false] {
            if is_sleeping {
                power.on_will_sleep(|| ());
            } else {
                power.on_did_wake();
            }
            power.while_awake(|| {
                enforce_with(&prefs, &bat(85, 30.0, false), &mut rt, |on| {
                    writes.push((is_sleeping, on));
                    Ok(())
                });
            });
        }
        assert_eq!(writes, vec![(false, false); 3]);
    }

    #[test]
    fn sleep_restore_waits_for_an_inhibit_already_past_its_awake_check() {
        let prefs = ChargeLimitPreferences {
            enabled: true,
            limit_percent: 80,
            sailing_enabled: false,
            ..Default::default()
        };
        let power = PowerState::new();
        let charging = AtomicBool::new(true);
        let (paused, worker_paused) = mpsc::channel();
        let (resume, resumed) = mpsc::channel::<()>();
        let (restored, restore_ran) = mpsc::channel();
        let (power_ref, prefs, charging_ref) = (&power, &prefs, &charging);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                power_ref.while_awake(|| {
                    let mut rt = ChargePolicyRuntime::default();
                    enforce_with(prefs, &bat(85, 30.0, false), &mut rt, |on| {
                        paused.send(()).unwrap();
                        resumed.recv().unwrap();
                        charging_ref.store(on, Ordering::SeqCst);
                        Ok(())
                    });
                });
            });
            worker_paused.recv().unwrap();
            scope.spawn(move || {
                power_ref.on_will_sleep(|| {
                    charging_ref.store(true, Ordering::SeqCst);
                    restored.send(()).unwrap();
                });
            });
            let early = restore_ran.recv_timeout(Duration::from_millis(100));
            resume.send(()).unwrap();
            assert!(early.is_err(), "restored before the pending inhibit landed");
            restore_ran.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        assert!(charging.load(Ordering::SeqCst));
    }

    #[test]
    fn enforces_heat_protection_critical_floor_and_top_up() {
        let prefs = ChargeLimitPreferences {
            enabled: true,
            limit_percent: 80,
            sailing_enabled: false,
            sailing_delta_percent: 5,
            heat_protection_enabled: true,
            heat_protection_celsius: 38,
        };
        let mut rt = ChargePolicyRuntime::default();

        // Heat protection pauses charging at 38°C even at 60% SoC.
        let (enabled, reason) = evaluate_charge_policy(&prefs, &mut rt, &bat(60, 38.5, true));
        assert!(!enabled);
        assert!(reason.unwrap().contains("Heat Protection"));
        // Hysteresis keeps inhibited at 36°C, resumes at 35°C.
        assert!(!evaluate_charge_policy(&prefs, &mut rt, &bat(60, 36.0, false)).0);
        assert!(evaluate_charge_policy(&prefs, &mut rt, &bat(60, 35.0, false)).0);

        // Critical <15% overrides even heat protection.
        assert!(evaluate_charge_policy(&prefs, &mut rt, &bat(12, 40.0, false)).0);

        // Top Up allows charging past 80% and clears at 99%.
        rt.top_up_active = true;
        let (enabled, reason) = evaluate_charge_policy(&prefs, &mut rt, &bat(85, 32.0, true));
        assert!(enabled);
        assert_eq!(reason.as_deref(), Some("Top Up to 100%"));
        let (enabled, _) = evaluate_charge_policy(&prefs, &mut rt, &bat(99, 32.0, true));
        assert!(!enabled);
        assert!(!rt.top_up_active);
    }
}
