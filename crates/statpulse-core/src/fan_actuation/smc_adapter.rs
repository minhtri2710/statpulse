use super::protocol::{FanEnvelope, FanHardware};
use crate::smc::{
    getFanCount, getFanMaxSpeed, getFanMinSpeed, probeChargeControl, readBatteryChargingEnabled,
    restoreBatteryCharging, setAllFansAuto, setBatteryChargingEnabled, setFanAuto, setFanSpeed,
    with_smc_connection,
};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// The daemon serves one command at a time, so a tool that never exits would
// also stop lease expiry. Stay below the client's 12 s socket timeout.
const TOOL_TIMEOUT: Duration = Duration::from_secs(10);

/// Run a system tool until `deadline`, returning its stderr if it failed.
fn run_tool(program: &str, args: &[&str], deadline: Instant) -> Result<Result<(), String>, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("failed to run {program}: {error}"))?;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            if status.success() {
                return Ok(Ok(()));
            }
            let mut message = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut message);
            }
            let message = message.trim();
            return Ok(Err(if message.is_empty() {
                format!("{program} failed")
            } else {
                message.to_string()
            }));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            // Reap elsewhere: a child stuck in the kernel may not die at once.
            std::thread::spawn(move || child.wait());
            return Err(format!("{program} timed out"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub struct SmcFanHardware;

impl FanHardware for SmcFanHardware {
    fn envelopes(&self) -> Result<Vec<FanEnvelope>, String> {
        with_smc_connection(|connection| {
            let count = unsafe { getFanCount(connection) };
            if count <= 0 {
                return Err("no hardware fans are available".into());
            }

            let mut fans = Vec::with_capacity(count as usize);
            for id in 0..count {
                let min_rpm = unsafe { getFanMinSpeed(id, connection) };
                let max_rpm = unsafe { getFanMaxSpeed(id, connection) };
                if min_rpm <= 0.0 || max_rpm <= min_rpm {
                    return Err(format!("fan {id} has an invalid hardware range"));
                }
                fans.push(FanEnvelope {
                    id: id as usize,
                    min_rpm: min_rpm.round() as i32,
                    max_rpm: max_rpm.round() as i32,
                });
            }
            Ok(fans)
        })
    }

    fn fan_ids(&self) -> Result<Vec<usize>, String> {
        with_smc_connection(|connection| {
            let count = unsafe { getFanCount(connection) };
            if count < 0 {
                return Err("hardware fan count is unavailable".into());
            }
            Ok((0..count as usize).collect())
        })
    }

    fn set_target(&mut self, fan_id: usize, rpm: i32) -> Result<(), String> {
        with_smc_connection(|connection| {
            let result = unsafe { setFanSpeed(fan_id as i32, rpm, connection) };
            if result == 0 {
                Ok(())
            } else {
                Err(format!("SMC rejected target for fan {fan_id}: {result:#x}"))
            }
        })
    }

    fn system_auto(&mut self, fan_id: usize) -> Result<(), String> {
        with_smc_connection(|connection| {
            let result = unsafe { setFanAuto(fan_id as i32, connection) };
            if result == 0 {
                Ok(())
            } else {
                Err(format!("SMC could not restore fan {fan_id}: {result:#x}"))
            }
        })
    }

    fn restore_all(&mut self) -> Result<(), String> {
        with_smc_connection(|connection| {
            let result = unsafe { setAllFansAuto(connection) };
            let charge_restore = unsafe { restoreBatteryCharging(connection) };
            if result != 0 {
                Err(format!("SMC could not restore all fans: {result:#x}"))
            } else if charge_restore != 0 {
                Err(format!(
                    "SMC could not restore battery charging: {charge_restore:#x}"
                ))
            } else {
                Ok(())
            }
        })
    }

    fn charge_control_status(&self) -> Result<(bool, Option<bool>, String), String> {
        with_smc_connection(|connection| {
            let kind = unsafe { probeChargeControl(connection) };
            let backend = match kind {
                1 => "CHTE".to_string(),
                2 => "CH0B".to_string(),
                _ => "unsupported".to_string(),
            };
            if kind == 0 {
                return Ok((false, None, backend));
            }
            let enabled = match unsafe { readBatteryChargingEnabled(connection) } {
                1 => Some(true),
                0 => Some(false),
                _ => None,
            };
            Ok((true, enabled, backend))
        })
    }

    fn set_charging_enabled(&mut self, enabled: bool) -> Result<(), String> {
        with_smc_connection(|connection| {
            let rc = unsafe { setBatteryChargingEnabled(if enabled { 1 } else { 0 }, connection) };
            if rc == 0 {
                Ok(())
            } else {
                Err(format!(
                    "SMC rejected battery charge-control write ({rc:#x}); firmware may require native macOS Battery Charging limit"
                ))
            }
        })
    }

    fn set_power_mode(&mut self, mode: &str) -> Result<(), String> {
        let deadline = Instant::now() + TOOL_TIMEOUT;
        apply_power_mode(mode, |key, val| {
            run_tool("/usr/bin/pmset", &["-a", key, val], deadline)
        })
    }

    fn purge_ram(&mut self) -> Result<(), String> {
        run_tool("/usr/sbin/purge", &[], Instant::now() + TOOL_TIMEOUT)?
    }
}

fn apply_power_mode(
    mode: &str,
    mut run: impl FnMut(&str, &str) -> Result<Result<(), String>, String>,
) -> Result<(), String> {
    // Each entry is (pmset_key, value, required).
    // - "low": `lowpowermode 1` must succeed.
    // - "auto": `lowpowermode 0` must succeed; `powermode 0` is best-effort
    //   because Intel Macs and Macs without High Power Mode do not expose the
    //   `powermode` key.
    // - "high": both `lowpowermode 0` and `powermode 2` must succeed so a Mac
    //   that rejects High Power Mode returns an error instead of false Ok.
    let pairs: &[(&str, &str, bool)] = match mode {
        "low" => &[("lowpowermode", "1", true)],
        "auto" => &[("lowpowermode", "0", true), ("powermode", "0", false)],
        "high" => &[("lowpowermode", "0", true), ("powermode", "2", true)],
        _ => return Err("power mode must be 'low', 'auto', or 'high'".into()),
    };
    for &(key, val, required) in pairs {
        let outcome = run(key, val)?;
        if required {
            outcome?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{apply_power_mode, run_tool};
    use std::time::{Duration, Instant};

    #[test]
    fn power_mode_high_propagates_powermode_failure() {
        let mut calls = Vec::new();
        let err = apply_power_mode("high", |key, val| {
            calls.push((key.to_string(), val.to_string()));
            if key == "powermode" {
                Ok(Err("powermode is not supported on this Mac".into()))
            } else {
                Ok(Ok(()))
            }
        })
        .unwrap_err();
        assert_eq!(
            calls,
            vec![
                ("lowpowermode".into(), "0".into()),
                ("powermode".into(), "2".into()),
            ]
        );
        assert!(err.contains("not supported"));
    }

    #[test]
    fn power_mode_auto_tolerates_unsupported_powermode_key() {
        let result = apply_power_mode("auto", |key, _val| {
            if key == "powermode" {
                Ok(Err("Error: unsupported key powermode".into()))
            } else {
                Ok(Ok(()))
            }
        });
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn power_mode_propagates_lowpowermode_and_runner_failures() {
        let err = apply_power_mode("low", |_key, _val| Ok(Err("denied".into()))).unwrap_err();
        assert_eq!(err, "denied");

        let err = apply_power_mode("auto", |key, _val| {
            if key == "powermode" {
                Err("/usr/bin/pmset timed out".into())
            } else {
                Ok(Ok(()))
            }
        })
        .unwrap_err();
        assert!(err.contains("timed out"));

        assert!(apply_power_mode("turbo", |_, _| Ok(Ok(()))).is_err());
    }

    #[test]
    fn hung_tool_is_abandoned_at_the_deadline() {
        let started = Instant::now();
        let deadline = started + Duration::from_millis(100);
        assert!(run_tool("/bin/sleep", &["30"], deadline)
            .unwrap_err()
            .contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn tool_exit_status_and_stderr_are_reported() {
        let deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(run_tool("/usr/bin/true", &[], deadline), Ok(Ok(())));
        assert_eq!(
            run_tool("/bin/sh", &["-c", "echo denied >&2; exit 3"], deadline),
            Ok(Err("denied".into()))
        );
        assert_eq!(
            run_tool("/usr/bin/false", &[], deadline),
            Ok(Err("/usr/bin/false failed".into()))
        );
        assert!(run_tool("/nonexistent-tool", &[], deadline).is_err());
    }
}
