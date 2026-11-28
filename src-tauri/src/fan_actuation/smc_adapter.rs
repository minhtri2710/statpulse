use super::protocol::{FanEnvelope, FanHardware};
use crate::smc::{
    getFanCount, getFanMaxSpeed, getFanMinSpeed, probeChargeControl, readBatteryChargingEnabled,
    setAllFansAuto, setBatteryChargingEnabled, setFanAuto, setFanSpeed, with_smc_connection,
};
use std::process::Command;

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
            let charge_restore = unsafe {
                if probeChargeControl(connection) != 0
                    && readBatteryChargingEnabled(connection) == 0
                {
                    setBatteryChargingEnabled(1, connection)
                } else {
                    0
                }
            };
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
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        match mode {
            "low" => {
                pairs.push(("lowpowermode", "1"));
            }
            "auto" => {
                pairs.push(("lowpowermode", "0"));
                pairs.push(("powermode", "0"));
            }
            "high" => {
                pairs.push(("lowpowermode", "0"));
                pairs.push(("powermode", "2"));
            }
            _ => return Err("power mode must be 'low', 'auto', or 'high'".into()),
        }
        for (key, val) in pairs {
            let out = Command::new("/usr/bin/pmset")
                .args(["-a", key, val])
                .output()
                .map_err(|e| format!("failed to run pmset: {e}"))?;
            if !out.status.success() && key == "lowpowermode" {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    format!("pmset -a {key} {val} failed")
                } else {
                    err
                });
            }
        }
        Ok(())
    }

    fn purge_ram(&mut self) -> Result<(), String> {
        let out = Command::new("/usr/sbin/purge")
            .output()
            .map_err(|e| format!("failed to invoke purge: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "purge exited with error".into()
            } else {
                err
            })
        }
    }
}
