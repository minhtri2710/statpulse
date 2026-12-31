use super::protocol::{handle_command, CommandError, FanCommand, FanHardware, FanResponse};
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const RESTORE_RETRY_DELAY: Duration = Duration::from_millis(250);

/// Current time for the lease. `Instant` stops while the Mac sleeps, so a hold
/// written just before sleep would still be valid at wake; this clock keeps
/// counting, so such a hold has expired by then.
pub fn lease_now() -> Instant {
    static BASE: OnceLock<(Instant, Duration)> = OnceLock::new();
    let (instant, continuous) = *BASE.get_or_init(|| (Instant::now(), continuous_time()));
    instant + continuous_time().saturating_sub(continuous)
}

// On macOS CLOCK_MONOTONIC_RAW is mach_continuous_time(), which includes sleep.
fn continuous_time() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &mut now) };
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

pub struct ActuationLease {
    timeout: Duration,
    last_heartbeat: Instant,
    manual_fans: BTreeSet<usize>,
    charge_inhibited: bool,
    retry_at: Option<Instant>,
}

impl ActuationLease {
    pub fn new(timeout: Duration, now: Instant) -> Self {
        Self {
            timeout,
            last_heartbeat: now,
            manual_fans: BTreeSet::new(),
            charge_inhibited: false,
            retry_at: None,
        }
    }

    pub fn execute(
        &mut self,
        command: FanCommand,
        hardware: &mut impl FanHardware,
        completed_at: impl FnOnce() -> Instant,
    ) -> FanResponse {
        if self.retry_at.is_some()
            && matches!(
                command,
                FanCommand::SetTarget { .. }
                    | FanCommand::Heartbeat
                    | FanCommand::Status
                    | FanCommand::SetChargingEnabled { enabled: false }
            )
        {
            return FanResponse::Error {
                message: "System Auto recovery is pending".into(),
            };
        }
        let outcome = handle_command(&command, hardware);
        // Retry and expiry windows start when the hardware operation finished,
        // not when the request arrived.
        let now = completed_at();
        match (&command, &outcome) {
            (FanCommand::RestoreAll, Ok(FanResponse::Ok)) => {
                self.retry_at = None;
                self.restored_all(now);
            }
            (FanCommand::RestoreAll, Err(_)) => {
                self.retry_at = Some(now + RESTORE_RETRY_DELAY);
            }
            (_, Err(CommandError::Unconfirmed(_))) => {
                self.retry_at = Some(now + RESTORE_RETRY_DELAY);
            }
            (FanCommand::Heartbeat, Ok(FanResponse::Ok)) => self.heartbeat(now),
            (FanCommand::SetTarget { fan_id, .. }, Ok(FanResponse::Ok)) => {
                self.set_manual(*fan_id, now)
            }
            (FanCommand::SystemAuto { fan_id }, Ok(FanResponse::Ok)) => {
                self.set_system_auto(*fan_id, now)
            }
            (FanCommand::SetChargingEnabled { enabled: false }, Ok(FanResponse::Ok)) => {
                self.charge_inhibited = true;
                self.heartbeat(now);
            }
            (FanCommand::SetChargingEnabled { enabled: true }, Ok(FanResponse::Ok)) => {
                self.charge_inhibited = false;
                self.heartbeat(now);
            }
            _ => (),
        }
        match outcome {
            Ok(response) => response,
            Err(error) => FanResponse::Error {
                message: error.message(),
            },
        }
    }

    pub fn should_restore(&self, now: Instant) -> bool {
        if let Some(retry_at) = self.retry_at {
            return now >= retry_at;
        }
        (!self.manual_fans.is_empty() || self.charge_inhibited)
            && now.saturating_duration_since(self.last_heartbeat) >= self.timeout
    }

    /// Nothing is held and no restore is pending, so no deadline is running.
    pub fn is_idle(&self) -> bool {
        self.manual_fans.is_empty() && !self.charge_inhibited && self.retry_at.is_none()
    }

    fn heartbeat(&mut self, now: Instant) {
        self.last_heartbeat = now;
    }

    fn set_manual(&mut self, fan_id: usize, now: Instant) {
        self.manual_fans.insert(fan_id);
        self.heartbeat(now);
    }

    fn set_system_auto(&mut self, fan_id: usize, now: Instant) {
        self.manual_fans.remove(&fan_id);
        self.heartbeat(now);
    }

    fn restored_all(&mut self, now: Instant) {
        self.manual_fans.clear();
        self.charge_inhibited = false;
        self.heartbeat(now);
    }
}

#[cfg(test)]
mod tests {
    use super::ActuationLease;
    use crate::fan_actuation::protocol::{FanCommand, FanEnvelope, FanHardware, FanResponse};
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct FixtureHardware {
        fans: BTreeMap<usize, (i32, i32)>,
        targets: BTreeMap<usize, i32>,
        write_count: Rc<Cell<usize>>,
        restored: Vec<usize>,
        auto_failures: BTreeSet<usize>,
        target_failures: BTreeSet<usize>,
        power_mode_attempts: usize,
    }

    impl FixtureHardware {
        fn with_fan(mut self, id: usize, min_rpm: i32, max_rpm: i32) -> Self {
            self.fans.insert(id, (min_rpm, max_rpm));
            self
        }

        fn failing_auto(mut self, id: usize) -> Self {
            self.auto_failures.insert(id);
            self
        }

        fn failing_target(mut self, id: usize) -> Self {
            self.target_failures.insert(id);
            self
        }
    }

    impl FanHardware for FixtureHardware {
        fn envelopes(&self) -> Result<Vec<FanEnvelope>, String> {
            Ok(self
                .fans
                .iter()
                .map(|(id, (min_rpm, max_rpm))| FanEnvelope {
                    id: *id,
                    min_rpm: *min_rpm,
                    max_rpm: *max_rpm,
                })
                .collect())
        }

        fn set_target(&mut self, fan_id: usize, rpm: i32) -> Result<(), String> {
            if self.target_failures.remove(&fan_id) {
                return Err(format!("fan {fan_id} target write failed"));
            }
            self.targets.insert(fan_id, rpm);
            self.write_count.set(self.write_count.get() + 1);
            Ok(())
        }

        fn system_auto(&mut self, fan_id: usize) -> Result<(), String> {
            self.restored.push(fan_id);
            if self.auto_failures.remove(&fan_id) {
                return Err(format!("fan {fan_id} restore failed"));
            }
            Ok(())
        }

        fn set_power_mode(&mut self, _mode: &str) -> Result<(), String> {
            self.power_mode_attempts += 1;
            Err("pmset failed".into())
        }
    }

    #[test]
    fn failed_power_mode_change_leaves_fan_control_alone() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let target = FanCommand::SetTarget {
            fan_id: 0,
            rpm: 3200,
        };
        lease.execute(target, &mut hardware, || started);

        let mode = "high".into();
        let response = lease.execute(FanCommand::SetPowerMode { mode }, &mut hardware, || started);
        assert!(matches!(response, FanResponse::Error { .. }));
        assert_eq!(hardware.power_mode_attempts, 1);

        assert!(!lease.should_restore(started + Duration::from_secs(4)));
        let response = lease.execute(FanCommand::Heartbeat, &mut hardware, || started);
        assert_eq!(response, FanResponse::Ok);
        assert!(hardware.restored.is_empty());
    }

    #[test]
    fn expires_manual_control_without_heartbeat() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            || started,
        );

        assert!(lease.should_restore(started + Duration::from_secs(5)));
    }

    #[test]
    fn lease_clock_counts_time_spent_asleep() {
        // mach_continuous_time() includes sleep and mach_absolute_time() (the
        // clock behind Instant) does not; the lease must follow the former.
        extern "C" {
            fn mach_continuous_time() -> u64;
            fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
        }
        let mut timebase = [0u32; 2];
        assert_eq!(unsafe { mach_timebase_info(&mut timebase) }, 0);
        let ticks = u128::from(unsafe { mach_continuous_time() });
        let expected = ticks * u128::from(timebase[0]) / u128::from(timebase[1]);
        let drift = super::continuous_time().as_nanos().abs_diff(expected);
        assert!(drift < 1_000_000_000, "off by {drift} ns");

        let first = super::lease_now();
        assert!(super::lease_now() >= first);
        assert!(first.saturating_duration_since(Instant::now()) < Duration::from_secs(1));
    }

    #[test]
    fn heartbeat_keeps_manual_control_active() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            || started,
        );
        lease.execute(FanCommand::Heartbeat, &mut hardware, || {
            started + Duration::from_secs(4)
        });

        assert!(!lease.should_restore(started + Duration::from_secs(8)));
    }

    #[test]
    fn system_auto_clears_the_manual_lease() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            || started,
        );
        lease.execute(FanCommand::SystemAuto { fan_id: 0 }, &mut hardware, || {
            started + Duration::from_secs(1)
        });

        assert!(!lease.should_restore(started + Duration::from_secs(10)));
    }

    #[test]
    fn failed_restore_attempts_every_fan_and_retries_until_confirmed() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default()
            .with_fan(0, 1200, 6000)
            .with_fan(1, 1200, 6000)
            .failing_auto(0);
        lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            || started,
        );

        let response = lease.execute(FanCommand::RestoreAll, &mut hardware, || {
            started + Duration::from_secs(6)
        });

        assert!(matches!(response, FanResponse::Error { .. }));
        assert_eq!(hardware.restored, vec![0, 1]);
        assert!(!lease.should_restore(started + Duration::from_secs(6)));

        let retry = started + Duration::from_secs(6) + Duration::from_millis(250);
        assert!(lease.should_restore(retry));
        assert!(matches!(
            lease.execute(
                FanCommand::SetTarget {
                    fan_id: 1,
                    rpm: 3200,
                },
                &mut hardware,
                || retry,
            ),
            FanResponse::Error { .. }
        ));
        assert!(matches!(
            lease.execute(FanCommand::Heartbeat, &mut hardware, || retry),
            FanResponse::Error { .. }
        ));
        assert!(!hardware.targets.contains_key(&1));

        let response = lease.execute(FanCommand::RestoreAll, &mut hardware, || retry);
        assert_eq!(response, FanResponse::Ok);
        assert_eq!(hardware.restored, vec![0, 1, 0, 1]);
        assert!(!lease.should_restore(retry + Duration::from_secs(60)));
    }

    #[test]
    fn failed_target_arms_recovery_until_restore_confirms() {
        // setFanSpeed unlocks manual control before the RPM write, so a failed
        // write must arm recovery even with no prior manual lease.
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default()
            .with_fan(0, 1200, 6000)
            .failing_target(0);

        let response = lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            || started,
        );
        assert!(matches!(response, FanResponse::Error { .. }));
        assert!(lease.should_restore(started + Duration::from_millis(250)));

        assert!(matches!(
            lease.execute(FanCommand::Heartbeat, &mut hardware, || started
                + Duration::from_millis(250),),
            FanResponse::Error { .. }
        ));

        let response = lease.execute(FanCommand::RestoreAll, &mut hardware, || {
            started + Duration::from_millis(250)
        });
        assert_eq!(response, FanResponse::Ok);
        assert_eq!(hardware.restored, vec![0]);

        assert!(matches!(
            lease.execute(FanCommand::Heartbeat, &mut hardware, || started
                + Duration::from_millis(500),),
            FanResponse::Ok
        ));
    }

    #[test]
    fn rejected_target_does_not_arm_recovery() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);

        let response = lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 6100,
            },
            &mut hardware,
            || started,
        );
        assert!(matches!(response, FanResponse::Error { .. }));
        assert!(!lease.should_restore(started + Duration::from_secs(60)));
    }

    #[test]
    fn failed_system_auto_and_status_do_not_clear_or_extend_manual_lease() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default()
            .with_fan(0, 1200, 6000)
            .failing_auto(0);
        lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            || started,
        );

        let response = lease.execute(FanCommand::SystemAuto { fan_id: 0 }, &mut hardware, || {
            started + Duration::from_secs(4)
        });
        assert!(matches!(response, FanResponse::Error { .. }));
        // While restore is pending, Status must not report Ready.
        let response = lease.execute(FanCommand::Status, &mut hardware, || {
            started + Duration::from_secs(4)
        });
        assert!(matches!(response, FanResponse::Error { .. }));

        assert!(lease.should_restore(started + Duration::from_secs(5)));

        // A confirmed restore clears the gate; Status then reports Ready and
        // still never extends the lease.
        let confirmed = started + Duration::from_secs(4) + Duration::from_millis(250);
        let response = lease.execute(FanCommand::RestoreAll, &mut hardware, || confirmed);
        assert_eq!(response, FanResponse::Ok);
        let response = lease.execute(FanCommand::Status, &mut hardware, || {
            started + Duration::from_secs(5)
        });
        assert!(matches!(response, FanResponse::Ready { .. }));
        assert!(!lease.should_restore(started + Duration::from_secs(60)));
    }

    #[test]
    fn lease_expiry_starts_when_the_write_completes() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hardware = FixtureHardware::default().with_fan(0, 1200, 6000);
        let writes = hardware.write_count.clone();

        lease.execute(
            FanCommand::SetTarget {
                fan_id: 0,
                rpm: 3200,
            },
            &mut hardware,
            move || {
                // The clock is sampled only after the hardware write lands.
                assert_eq!(writes.get(), 1);
                started + Duration::from_secs(6)
            },
        );

        assert!(!lease.should_restore(started + Duration::from_secs(10)));
        assert!(lease.should_restore(started + Duration::from_secs(11)));
    }

    #[derive(Default)]
    struct ChargeFixture {
        charging_enabled: bool,
        restored: bool,
        // The inhibit is refused, or lands without being confirmed.
        reject_inhibit: bool,
        unconfirmed_inhibit: bool,
        // Charge control reads as unsupported, always or once inhibited.
        unsupported: bool,
        lost_after_inhibit: bool,
        inhibit_attempts: usize,
    }
    impl FanHardware for ChargeFixture {
        fn envelopes(&self) -> Result<Vec<FanEnvelope>, String> {
            Ok(Vec::new())
        }
        fn set_target(&mut self, _fan_id: usize, _rpm: i32) -> Result<(), String> {
            Ok(())
        }
        fn system_auto(&mut self, _fan_id: usize) -> Result<(), String> {
            Ok(())
        }
        fn restore_all(&mut self) -> Result<(), String> {
            self.restored = true;
            self.charging_enabled = true;
            Ok(())
        }
        fn set_charging_enabled(&mut self, enabled: bool) -> Result<(), String> {
            self.inhibit_attempts += usize::from(!enabled);
            if !enabled && self.reject_inhibit {
                return Err("inhibit rejected".into());
            }
            self.charging_enabled = enabled;
            if !enabled && self.unconfirmed_inhibit {
                return Err("inhibit readback failed".into());
            }
            Ok(())
        }
        fn charge_control_status(&self) -> Result<(bool, Option<bool>, String), String> {
            if self.unsupported || (self.lost_after_inhibit && !self.charging_enabled) {
                return Ok((false, None, "unsupported".into()));
            }
            Ok((true, Some(self.charging_enabled), "fixture".into()))
        }
    }

    #[test]
    fn inhibit_that_becomes_unreadable_arms_recovery() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hw = ChargeFixture {
            charging_enabled: true,
            unconfirmed_inhibit: true,
            lost_after_inhibit: true,
            ..Default::default()
        };
        let inhibit = FanCommand::SetChargingEnabled { enabled: false };
        let response = lease.execute(inhibit, &mut hw, || started);
        assert!(matches!(response, FanResponse::Error { .. }));
        assert!(!hw.charging_enabled);
        assert!(lease.should_restore(started + Duration::from_secs(5)));
    }

    #[test]
    fn unsupported_charge_control_is_refused_without_a_write() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hw = ChargeFixture {
            charging_enabled: true,
            unsupported: true,
            ..Default::default()
        };
        let inhibit = FanCommand::SetChargingEnabled { enabled: false };
        let response = lease.execute(inhibit, &mut hw, || started);
        assert!(matches!(response, FanResponse::Error { .. }));
        assert_eq!(hw.inhibit_attempts, 0);
        assert!(!lease.should_restore(started + Duration::from_secs(5)));
    }

    #[test]
    fn unconfirmed_charge_inhibit_arms_recovery_but_a_rejected_one_does_not() {
        for rejected in [false, true] {
            let started = Instant::now();
            let mut lease = ActuationLease::new(Duration::from_secs(5), started);
            let mut hw = ChargeFixture {
                charging_enabled: true,
                reject_inhibit: rejected,
                unconfirmed_inhibit: !rejected,
                ..Default::default()
            };
            let response = lease.execute(
                FanCommand::SetChargingEnabled { enabled: false },
                &mut hw,
                || started,
            );
            assert!(matches!(response, FanResponse::Error { .. }));
            // An inhibit that may be in force must not outlive its client.
            assert_eq!(
                lease.should_restore(started + Duration::from_secs(5)),
                !rejected
            );
        }
    }

    #[test]
    fn charge_inhibit_triggers_lease_restore_and_clears_on_enable() {
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hw = ChargeFixture {
            charging_enabled: true,
            ..Default::default()
        };
        assert_eq!(
            lease.execute(
                FanCommand::SetChargingEnabled { enabled: false },
                &mut hw,
                || started
            ),
            FanResponse::Ok
        );
        assert!(!hw.charging_enabled);
        assert!(!lease.should_restore(started + Duration::from_secs(4)));
        assert!(lease.should_restore(started + Duration::from_secs(5)));

        assert_eq!(
            lease.execute(FanCommand::RestoreAll, &mut hw, || {
                started + Duration::from_secs(5)
            }),
            FanResponse::Ok
        );
        assert!(hw.restored);
        assert!(hw.charging_enabled);
        assert!(!lease.should_restore(started + Duration::from_secs(20)));
    }

    #[test]
    fn reasserting_charge_inhibit_keeps_the_lease_alive() {
        // The app loop re-asserts SetChargingEnabled(false) every telemetry
        // tick; each write is also the heartbeat the fail-safe lease needs.
        let started = Instant::now();
        let mut lease = ActuationLease::new(Duration::from_secs(5), started);
        let mut hw = ChargeFixture {
            charging_enabled: true,
            ..Default::default()
        };
        let mut now = started;
        lease.execute(
            FanCommand::SetChargingEnabled { enabled: false },
            &mut hw,
            || now,
        );
        for _ in 0..10 {
            now += Duration::from_secs(2);
            assert!(!lease.should_restore(now));
            lease.execute(
                FanCommand::SetChargingEnabled { enabled: false },
                &mut hw,
                || now,
            );
        }
        assert!(!lease.should_restore(now + Duration::from_secs(4)));
        assert!(lease.should_restore(now + Duration::from_secs(5)));
    }
}
