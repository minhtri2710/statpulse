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
// The part of TOOL_TIMEOUT kept for restoring the earlier power mode.
const POWER_MODE_UNDO_TIME: Duration = Duration::from_secs(2);

/// Run a system tool until `deadline`, returning its stderr if it failed.
fn run_tool(program: &str, args: &[&str], deadline: Instant) -> Result<Result<(), String>, String> {
    Ok(read_tool(program, args, deadline)?.map(|_| ()))
}

/// Like `run_tool`, returning stdout. Only for tools with little output: it is
/// read after the tool has exited.
fn read_tool(
    program: &str,
    args: &[&str],
    deadline: Instant,
) -> Result<Result<String, String>, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("failed to run {program}: {error}"))?;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            let mut message = String::new();
            if status.success() {
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_string(&mut message);
                }
                return Ok(Ok(message));
            }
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
        let change_deadline = deadline - POWER_MODE_UNDO_TIME;
        apply_power_mode(
            mode,
            || read_tool("/usr/bin/pmset", &["-g", "custom"], change_deadline),
            |source, key, val| {
                // Only undoing a change addresses a single power source.
                let deadline = if source == "-a" {
                    change_deadline
                } else {
                    deadline
                };
                run_tool("/usr/bin/pmset", &[source, key, val], deadline)
            },
        )
    }

    fn purge_ram(&mut self) -> Result<(), String> {
        run_tool("/usr/sbin/purge", &[], Instant::now() + TOOL_TIMEOUT)?
    }
}

fn apply_power_mode(
    mode: &str,
    read_settings: impl FnOnce() -> Result<Result<String, String>, String>,
    mut run: impl FnMut(&str, &str, &str) -> Result<Result<(), String>, String>,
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
    // "high" turns Low Power Mode off before the step that can fail, so it has
    // to know what to turn back on.
    let before = match mode {
        "high" => Some(read_settings()??),
        _ => None,
    };
    let mut low_power_touched = false;
    for &(key, val, required) in pairs {
        let outcome = run("-a", key, val);
        // A write that timed out may still have taken effect.
        low_power_touched |= key == "lowpowermode" && !matches!(outcome, Ok(Err(_)));
        let error = match outcome {
            Err(error) => error,
            Ok(Err(error)) if required => error,
            Ok(_) => continue,
        };
        return Err(match &before {
            Some(before) if low_power_touched => undo_power_mode(error, before, run),
            _ => error,
        });
    }
    Ok(())
}

/// Turn Low and High Power Mode back on for the power sources that had them on,
/// and add the outcome to `error`.
fn undo_power_mode(
    mut error: String,
    before: &str,
    mut run: impl FnMut(&str, &str, &str) -> Result<Result<(), String>, String>,
) -> String {
    let sources = power_mode_by_source(before);
    if sources.is_empty() || sources.iter().any(|(_, mode)| mode.is_none()) {
        error.push_str(
            "; Low Power Mode may have been turned off, its earlier setting could not be read",
        );
    }
    for (mode, name, key, val) in [
        (SourceMode::Low, "Low Power Mode", "lowpowermode", "1"),
        (SourceMode::High, "High Power Mode", "powermode", "2"),
    ] {
        let mut restored = None;
        for (source, _) in sources.iter().filter(|(_, before)| *before == Some(mode)) {
            let outcome = run(source, key, val).and_then(|outcome| outcome);
            restored = Some(restored.unwrap_or(Ok(())).and(outcome));
        }
        match restored {
            Some(Ok(())) => error.push_str(&format!("; {name} was turned back on")),
            Some(Err(undo_error)) => error.push_str(&format!(
                "; {name} was turned off and could not be turned back on: {undo_error}"
            )),
            None => (),
        }
    }
    error
}

#[derive(Clone, Copy, PartialEq)]
enum SourceMode {
    Normal,
    Low,
    High,
}

/// Read `pmset -g custom`: each power source's flag and its mode (`None` if not
/// listed). Macs with High Power Mode list Low Power Mode as `powermode 1`,
/// others as `lowpowermode 1`.
fn power_mode_by_source(settings: &str) -> Vec<(&'static str, Option<SourceMode>)> {
    let mut sources: Vec<(&'static str, Option<SourceMode>)> = Vec::new();
    for line in settings.lines() {
        let flag = match line.trim() {
            "Battery Power:" => Some("-b"),
            "AC Power:" => Some("-c"),
            "UPS Power:" => Some("-u"),
            _ => None,
        };
        if let Some(flag) = flag {
            sources.push((flag, None));
            continue;
        }
        let mut words = line.split_whitespace();
        if let (Some(key @ ("lowpowermode" | "powermode")), Some(value), Some((_, mode))) =
            (words.next(), words.next(), sources.last_mut())
        {
            match (key, value) {
                (_, "1") => *mode = Some(SourceMode::Low),
                ("powermode", "2") => *mode = Some(SourceMode::High),
                (_, "0") => *mode = mode.or(Some(SourceMode::Normal)),
                _ => (),
            }
        }
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::{apply_power_mode, run_tool};
    use std::time::{Duration, Instant};

    const LOW_POWER_OFF: &str = "Battery Power:\n lowpowermode 0\nAC Power:\n lowpowermode 0\n";

    // Switch to high with `settings` as the state before, answering each write
    // from `reply`. Returns the error and the writes made.
    fn failed_high(
        settings: &str,
        mut reply: impl FnMut(&str) -> Result<Result<(), String>, String>,
    ) -> (String, Vec<String>) {
        let mut calls = Vec::new();
        let err = apply_power_mode(
            "high",
            || Ok(Ok(settings.into())),
            |source, key, val| {
                let call = format!("{source} {key} {val}");
                let outcome = reply(&call);
                calls.push(call);
                outcome
            },
        )
        .unwrap_err();
        (err, calls)
    }

    fn reject_high(call: &str) -> Result<Result<(), String>, String> {
        Ok(if call == "-a powermode 2" {
            Err("powermode is not supported on this Mac".into())
        } else {
            Ok(())
        })
    }

    #[test]
    fn power_mode_high_propagates_powermode_failure() {
        let (err, calls) = failed_high(LOW_POWER_OFF, reject_high);
        assert_eq!(calls, ["-a lowpowermode 0", "-a powermode 2"]);
        assert_eq!(err, "powermode is not supported on this Mac");
    }

    #[test]
    fn failed_high_power_mode_restores_low_power_only_where_it_was_on() {
        for (settings, restored) in [
            (
                "Battery Power:\n lowpowermode 1\n sleep 1\nAC Power:\n lowpowermode 0\n",
                vec!["-b lowpowermode 1"],
            ),
            (
                "Battery Power:\n powermode            1\nAC Power:\n powermode            1\n",
                vec!["-b lowpowermode 1", "-c lowpowermode 1"],
            ),
            (
                "AC Power:\n powermode 0\nUPS Power:\n powermode 1\n",
                vec!["-u lowpowermode 1"],
            ),
        ] {
            let (err, calls) = failed_high(settings, reject_high);
            assert_eq!(calls[2..], restored);
            assert!(err.contains("not supported"), "{err}");
            assert!(err.contains("Low Power Mode was turned back on"), "{err}");
        }
    }

    #[test]
    fn failed_high_power_mode_restores_high_power_where_it_was_on() {
        for (settings, restored) in [
            (
                "Battery Power:\n powermode 0\nAC Power:\n powermode 2\n",
                vec!["-c powermode 2"],
            ),
            (
                "Battery Power:\n powermode 1\nAC Power:\n lowpowermode 0\n powermode 2\n",
                vec!["-b lowpowermode 1", "-c powermode 2"],
            ),
        ] {
            let (err, calls) = failed_high(settings, |call| {
                Ok(if call == "-a powermode 2" {
                    Err("not supported on battery".into())
                } else {
                    Ok(())
                })
            });
            assert_eq!(calls[2..], restored);
            assert!(err.contains("not supported on battery"), "{err}");
        }
    }

    #[test]
    fn timed_out_high_power_mode_restores_low_power() {
        for hung in ["-a lowpowermode 0", "-a powermode 2"] {
            let (err, calls) = failed_high("Battery Power:\n lowpowermode 1\n", |call| {
                if call == hung {
                    Err("/usr/bin/pmset timed out".into())
                } else {
                    Ok(Ok(()))
                }
            });
            assert_eq!(calls.last().unwrap(), "-b lowpowermode 1");
            assert!(err.contains("timed out"), "{err}");
        }
    }

    #[test]
    fn low_power_that_cannot_be_restored_is_reported() {
        let (err, _) = failed_high("Battery Power:\n lowpowermode 1\n", |call| {
            if call == "-b lowpowermode 1" {
                Ok(Err("denied".into()))
            } else {
                reject_high(call)
            }
        });
        assert!(err.contains("not supported"), "{err}");
        assert!(err.contains("could not be turned back on"), "{err}");
        assert!(err.contains("denied"), "{err}");
    }

    #[test]
    fn unknown_previous_low_power_state_is_reported_and_not_guessed() {
        for settings in ["", "Battery Power:\n sleep 1\nAC Power:\n lowpowermode 0\n"] {
            let (err, calls) = failed_high(settings, reject_high);
            assert_eq!(calls.len(), 2);
            assert!(
                err.contains("Low Power Mode may have been turned off"),
                "{err}"
            );
        }
    }

    #[test]
    fn high_power_mode_changes_nothing_when_settings_cannot_be_read() {
        for reply in [Ok(Err("denied".into())), Err("timed out".into())] {
            let mut writes = 0;
            let result = apply_power_mode(
                "high",
                || reply,
                |_, _, _| {
                    writes += 1;
                    Ok(Ok(()))
                },
            );
            assert!(result.is_err());
            assert_eq!(writes, 0);
        }
    }

    #[test]
    fn rejected_low_power_write_needs_no_restore() {
        let (err, calls) = failed_high("Battery Power:\n lowpowermode 1\n", |_| {
            Ok(Err("denied".into()))
        });
        assert_eq!(calls, ["-a lowpowermode 0"]);
        assert_eq!(err, "denied");
    }

    // Only switching to high needs the previous settings.
    fn unread() -> Result<Result<String, String>, String> {
        panic!("settings were read")
    }

    #[test]
    fn power_mode_auto_tolerates_unsupported_powermode_key() {
        let result = apply_power_mode("auto", unread, |_, key, _| {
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
        let err = apply_power_mode("low", unread, |_, _, _| Ok(Err("denied".into()))).unwrap_err();
        assert_eq!(err, "denied");

        let err = apply_power_mode("auto", unread, |_, key, _| {
            if key == "powermode" {
                Err("/usr/bin/pmset timed out".into())
            } else {
                Ok(Ok(()))
            }
        })
        .unwrap_err();
        assert!(err.contains("timed out"));

        assert!(apply_power_mode("turbo", unread, |_, _, _| Ok(Ok(()))).is_err());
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
