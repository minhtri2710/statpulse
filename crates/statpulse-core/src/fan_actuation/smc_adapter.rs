use super::protocol::{FanEnvelope, FanHardware};
use crate::smc::{
    getFanCount, getFanMaxSpeed, getFanMinSpeed, probeChargeControl, readBatteryChargingEnabled,
    restoreBatteryCharging, setAllFansAuto, setBatteryChargingEnabled, setFanAuto, setFanSpeed,
    with_smc_connection,
};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// The daemon serves one command at a time, so a tool that never exits would
// also stop lease expiry. Stay below the client's 12 s socket timeout.
const TOOL_TIMEOUT: Duration = Duration::from_secs(10);
// The part of the time limit kept for restoring the earlier power mode: this
// long for each of battery, power adapter and UPS, so that a restore that hangs
// leaves time for the others.
const POWER_MODE_UNDO_TIME: Duration = Duration::from_secs(1);

/// Run a system tool until `deadline`, returning its stderr if it failed.
fn run_tool(program: &str, args: &[&str], deadline: Instant) -> Result<Result<(), String>, String> {
    Ok(run_with_stdout(program, args, Stdio::null(), deadline)?.map(|_| ()))
}

/// Like `run_tool`, returning stdout, which must fit in a pipe.
fn read_tool(
    program: &str,
    args: &[&str],
    deadline: Instant,
) -> Result<Result<String, String>, String> {
    run_with_stdout(program, args, Stdio::piped(), deadline)
}

fn run_with_stdout(
    program: &str,
    args: &[&str],
    stdout: Stdio,
    deadline: Instant,
) -> Result<Result<String, String>, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("failed to run {program}: {error}"))?;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            if status.success() {
                return Ok(Ok(child
                    .stdout
                    .take()
                    .map(read_written)
                    .unwrap_or_default()));
            }
            let message = child.stderr.take().map(read_written).unwrap_or_default();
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

/// What an exited tool left in `pipe`. Does not wait for more, because a child
/// of the tool may still hold the pipe open.
fn read_written(mut pipe: impl Read + AsRawFd) -> String {
    let mut written = Vec::new();
    if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == 0 {
        let _ = pipe.read_to_end(&mut written);
    }
    String::from_utf8_lossy(&written).into_owned()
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
        set_power_mode_with(&["/usr/bin/pmset"], mode, TOOL_TIMEOUT)
    }

    fn purge_ram(&mut self) -> Result<(), String> {
        run_tool("/usr/sbin/purge", &[], Instant::now() + TOOL_TIMEOUT)?
    }
}

/// `pmset` is the program and any arguments that come before those of pmset.
fn set_power_mode_with(pmset: &[&str], mode: &str, limit: Duration) -> Result<(), String> {
    let (program, first_args) = (pmset[0], &pmset[1..]);
    let deadline = Instant::now() + limit;
    let change_deadline = deadline - 3 * POWER_MODE_UNDO_TIME;
    apply_power_mode(
        mode,
        || {
            read_tool(
                program,
                &[first_args, &["-g", "custom"]].concat(),
                change_deadline,
            )
        },
        |source, key, val| {
            // Only undoing a change addresses a single power source.
            let deadline = if source == "-a" {
                change_deadline
            } else {
                deadline.min(Instant::now() + POWER_MODE_UNDO_TIME)
            };
            run_tool(
                program,
                &[first_args, &[source, key, val]].concat(),
                deadline,
            )
        },
    )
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
    let mut changed = false;
    for &(key, val, required) in pairs {
        let outcome = run("-a", key, val);
        // A write that timed out may still have taken effect.
        let timed_out = outcome.is_err();
        changed |= timed_out || outcome == Ok(Ok(()));
        let error = match outcome {
            Err(error) => error,
            Ok(Err(error)) if required => error,
            Ok(_) => continue,
        };
        return Err(match &before {
            Some(before) if changed => {
                let high_may_be_on = timed_out && key == "powermode";
                undo_high_power_mode(error, before, high_may_be_on, run)
            }
            _ => error,
        });
    }
    Ok(())
}

/// Give each power source the mode it had in `before` again, and add the outcome
/// to `error`.
fn undo_high_power_mode(
    mut error: String,
    before: &str,
    high_may_be_on: bool,
    mut run: impl FnMut(&str, &str, &str) -> Result<Result<(), String>, String>,
) -> String {
    let sources = power_mode_by_source(before);
    if sources.is_empty() {
        error.push_str("; the power mode may have changed, its earlier setting is unknown");
    }
    for (source, mode) in sources {
        let (flag, source) = match source {
            PowerSource::Battery => ("-b", "battery"),
            PowerSource::Adapter => ("-c", "the power adapter"),
            PowerSource::Ups => ("-u", "UPS"),
        };
        let (name, key, val) = match mode {
            Some(SourceMode::Low) => ("Low Power Mode", "lowpowermode", "1"),
            Some(SourceMode::High) => ("High Power Mode", "powermode", "2"),
            Some(SourceMode::Normal) if high_may_be_on => {
                ("the automatic power mode", "powermode", "0")
            }
            Some(SourceMode::Normal) => continue,
            Some(SourceMode::Unknown) | None => {
                error.push_str(&format!(
                    "; the power mode on {source} may have changed, its earlier setting is unknown"
                ));
                continue;
            }
        };
        error.push_str(&match run(flag, key, val).and_then(|outcome| outcome) {
            Ok(()) => format!("; restored {name} on {source}"),
            Err(undo_error) => format!("; could not restore {name} on {source}: {undo_error}"),
        });
    }
    error
}

#[derive(Clone, Copy)]
enum PowerSource {
    Battery,
    Adapter,
    Ups,
}

#[derive(Clone, Copy, PartialEq)]
enum SourceMode {
    Normal,
    Low,
    High,
    Unknown,
}

/// Read `pmset -g custom`: the mode of each power source, `None` if not listed.
/// Macs with High Power Mode list Low Power Mode as `powermode 1`, others as
/// `lowpowermode 1`.
fn power_mode_by_source(settings: &str) -> Vec<(PowerSource, Option<SourceMode>)> {
    let mut sources = Vec::new();
    let mut in_source = false;
    for line in settings.lines() {
        // Settings are indented below the name of their power source.
        if !line.starts_with(char::is_whitespace) {
            let source = match line.trim() {
                "Battery Power:" => Some(PowerSource::Battery),
                "AC Power:" => Some(PowerSource::Adapter),
                "UPS Power:" => Some(PowerSource::Ups),
                _ => None,
            };
            in_source = source.is_some();
            sources.extend(source.map(|source| (source, None)));
            continue;
        }
        let mut words = line.split_whitespace();
        let listed = match (words.next(), words.next()) {
            (Some("lowpowermode" | "powermode"), Some("0")) => SourceMode::Normal,
            (Some("lowpowermode" | "powermode"), Some("1")) => SourceMode::Low,
            (Some("powermode"), Some("2")) => SourceMode::High,
            (Some("lowpowermode" | "powermode"), _) => SourceMode::Unknown,
            _ => continue,
        };
        if let Some((_, mode)) = sources.last_mut().filter(|_| in_source) {
            *mode = Some(match *mode {
                None | Some(SourceMode::Normal) => listed,
                Some(mode) if listed == SourceMode::Normal || listed == mode => mode,
                Some(_) => SourceMode::Unknown,
            });
        }
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::{apply_power_mode, run_tool, set_power_mode_with};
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
            assert!(err.contains("restored Low Power Mode on"), "{err}");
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
        assert!(err.contains("could not restore"), "{err}");
        assert!(err.contains("denied"), "{err}");
    }

    #[test]
    fn unknown_previous_low_power_state_is_reported_and_not_guessed() {
        for settings in ["", "Battery Power:\n sleep 1\nAC Power:\n lowpowermode 0\n"] {
            let (err, calls) = failed_high(settings, reject_high);
            assert_eq!(calls.len(), 2);
            assert!(err.contains("earlier setting is unknown"), "{err}");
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

    /// Switch to high through a fake pmset, a script run with the arguments of
    /// each call. Returns the result, the calls in order and the time taken.
    fn high_with_fake_pmset(script: &str) -> (Result<(), String>, Vec<String>, Duration) {
        let dir = tempfile::tempdir().unwrap();
        let pmset = dir.path().join("pmset");
        let log = dir.path().join("log");
        let script = format!("echo \"$*\" >> '{}'\n{script}\n", log.display());
        std::fs::write(&pmset, script).unwrap();
        // Not run as an executable itself: macOS checks a new one before it
        // starts, which can take longer than the time limit.
        let pmset = ["/bin/sh", pmset.to_str().unwrap()];
        let started = Instant::now();
        let result = set_power_mode_with(&pmset, "high", Duration::from_secs(6));
        let calls = std::fs::read_to_string(log).unwrap();
        let calls = calls.lines().map(str::to_string).collect();
        (result, calls, started.elapsed())
    }

    #[test]
    fn timed_out_high_power_mode_is_taken_back_from_normal_sources() {
        let settings = "Battery Power:\n powermode 1\nAC Power:\n powermode 0\n";
        let (_, calls) = failed_high(settings, |call| {
            if call == "-a powermode 2" {
                Err("timed out".into())
            } else {
                Ok(Ok(()))
            }
        });
        assert_eq!(calls[2..], ["-b lowpowermode 1", "-c powermode 0"]);
    }

    #[test]
    fn restore_message_names_each_power_source() {
        let settings = "Battery Power:\n powermode 1\nAC Power:\n powermode 1\n";
        let (err, _) = failed_high(settings, |call| {
            if call == "-c lowpowermode 1" {
                Ok(Err("denied".into()))
            } else {
                reject_high(call)
            }
        });
        assert!(err.contains("restored Low Power Mode on battery"), "{err}");
        assert!(
            err.contains("could not restore Low Power Mode on the power adapter: denied"),
            "{err}"
        );
    }

    #[test]
    fn hung_restore_does_not_stop_the_next_power_source() {
        let (result, calls, elapsed) = high_with_fake_pmset(
            r#"case "$*" in
"-g custom") printf 'Battery Power:\n powermode 1\nAC Power:\n powermode 1\n' ;;
"-a powermode 2") echo unsupported >&2; exit 1 ;;
"-b lowpowermode 1") exec sleep 30 ;;
esac"#,
        );
        let err = result.unwrap_err();
        assert_eq!(calls.last().unwrap(), "-c lowpowermode 1");
        assert!(
            err.contains("restored Low Power Mode on the power adapter"),
            "{err}"
        );
        assert!(elapsed < Duration::from_secs(7), "{elapsed:?}");
    }

    #[test]
    fn pmset_output_never_blocks_the_helper() {
        // A child of pmset that keeps its stdout open.
        let (result, _, elapsed) = high_with_fake_pmset(r#"[ "$1" = -g ] && sleep 20 & exit 0"#);
        assert_eq!(result, Ok(()));
        assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
        // A write with more output than a pipe holds.
        let (result, ..) = high_with_fake_pmset(
            r#"[ "$1" = -g ] && echo "AC Power:" || head -c 200000 /dev/zero"#,
        );
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn ambiguous_settings_are_unknown_and_never_restored() {
        for settings in [
            "AC Power:\n lowpowermode 1\n powermode 2\n",
            "AC Power:\n powermode 2\n lowpowermode 1\n",
            "AC Power:\n lowpowermode 0\n powermode 3\n",
        ] {
            let (err, calls) = failed_high(settings, reject_high);
            assert_eq!(calls.len(), 2, "{settings}");
            assert!(err.contains("earlier setting is unknown"), "{err}");
        }
        // Settings of an unknown section do not belong to the one before.
        let (_, calls) = failed_high(
            "AC Power:\n powermode 0\nDock Power:\n powermode 1\n",
            reject_high,
        );
        assert_eq!(calls.len(), 2);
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
