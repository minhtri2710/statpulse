use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Availability<T> {
    Available { value: T },
    NotPresent,
    Unavailable { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TemperatureReading {
    pub key: String,
    pub label: String,
    pub celsius: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TemperatureReadings {
    pub cpu_celsius: Option<f64>,
    pub gpu_celsius: Option<f64>,
    pub sensors: Vec<TemperatureReading>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FanMode {
    SystemAuto,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FanReading {
    pub id: usize,
    pub label: String,
    pub speed_rpm: i32,
    pub min_speed_rpm: Option<i32>,
    pub max_speed_rpm: Option<i32>,
    pub target_speed_rpm: Option<i32>,
    pub mode: Option<FanMode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BatteryReading {
    pub charge_percent: Option<i32>,
    pub temperature_celsius: Option<f64>,
    pub is_charging: Option<bool>,
    pub cycle_count: Option<i32>,
    pub power_watts: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProcessReading {
    pub name: String,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub process_count: u32,
    #[serde(default)]
    pub primary_pid: u32,
    /// Identifies the process behind primary_pid; 0 when it is unknown.
    #[serde(skip)]
    pub start_sec: u64,
    /// Whether every process of the app is paused.
    #[serde(default)]
    pub is_paused: bool,
    /// PID and start time of a paused process, also while others still run.
    #[serde(skip)]
    pub paused_process: Option<(u32, u64)>,
    #[serde(default)]
    pub energy_mw: Option<f64>,
    #[serde(default)]
    pub disk_io_bps: f64,
    #[serde(default)]
    pub phys_footprint_mb: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FanActuationStatus {
    NotRegistered,
    Ready,
    Unavailable,
}

fn default_not_present_processes() -> Availability<Vec<ProcessReading>> {
    Availability::NotPresent
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HardwareTelemetrySnapshot {
    pub temperatures: Availability<TemperatureReadings>,
    pub fans: Availability<Vec<FanReading>>,
    pub battery: Availability<BatteryReading>,
    #[serde(default = "default_not_present_processes")]
    pub top_processes: Availability<Vec<ProcessReading>>,
    pub fan_actuation_status: FanActuationStatus,
    pub captured_at_unix_ms: u64,
}

#[cfg(test)]
impl HardwareTelemetrySnapshot {
    fn fixture() -> Self {
        Self {
            temperatures: Availability::Available {
                value: TemperatureReadings {
                    cpu_celsius: Some(62.5),
                    gpu_celsius: Some(58.0),
                    sensors: vec![TemperatureReading {
                        key: "Tp01".into(),
                        label: "P-Core 1".into(),
                        celsius: 62.5,
                    }],
                },
            },
            fans: Availability::Available {
                value: vec![FanReading {
                    id: 0,
                    label: "Fan 1".into(),
                    speed_rpm: 2400,
                    min_speed_rpm: Some(1200),
                    max_speed_rpm: Some(6000),
                    target_speed_rpm: Some(2400),
                    mode: Some(FanMode::SystemAuto),
                }],
            },
            battery: Availability::Available {
                value: BatteryReading {
                    charge_percent: Some(78),
                    temperature_celsius: Some(31.2),
                    is_charging: Some(false),
                    cycle_count: Some(142),
                    power_watts: Some(18.4),
                },
            },
            top_processes: Availability::Available {
                value: vec![ProcessReading {
                    name: "Cursor".into(),
                    cpu_percent: 18.5,
                    memory_mb: 1420.0,
                    process_count: 6,
                    primary_pid: 4242,
                    start_sec: 0,
                    is_paused: false,
                    paused_process: None,
                    energy_mw: Some(1250.0),
                    disk_io_bps: 0.0,
                    phys_footprint_mb: Some(1420.0),
                }],
            },
            fan_actuation_status: FanActuationStatus::Ready,
            captured_at_unix_ms: 1_700_000_000_000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_serialization_names_units_explicitly() {
        let snapshot = HardwareTelemetrySnapshot::fixture();

        let value = serde_json::to_value(snapshot).expect("snapshot should serialize");
        assert_eq!(value["temperatures"]["value"]["cpu_celsius"], 62.5);
        assert_eq!(value["fans"]["value"][0]["speed_rpm"], 2400);
        assert_eq!(value["battery"]["value"]["charge_percent"], 78);
        assert_eq!(value["battery"]["value"]["power_watts"], 18.4);
        assert_eq!(value["top_processes"]["value"][0]["name"], "Cursor");
        assert_eq!(value["top_processes"]["value"][0]["cpu_percent"], 18.5);
    }

    #[test]
    fn unreadable_optional_measurements_serialize_as_null() {
        let mut snapshot = HardwareTelemetrySnapshot::fixture();
        snapshot.fans = Availability::Available {
            value: vec![FanReading {
                id: 0,
                label: "Fan 1".into(),
                speed_rpm: 2400,
                min_speed_rpm: None,
                max_speed_rpm: None,
                target_speed_rpm: None,
                mode: None,
            }],
        };
        snapshot.battery = Availability::Available {
            value: BatteryReading {
                charge_percent: None,
                temperature_celsius: None,
                is_charging: None,
                cycle_count: None,
                power_watts: None,
            },
        };

        let value = serde_json::to_value(snapshot).expect("snapshot should serialize");
        assert!(value["fans"]["value"][0]["min_speed_rpm"].is_null());
        assert!(value["fans"]["value"][0]["mode"].is_null());
        assert!(value["battery"]["value"]["charge_percent"].is_null());
        assert!(value["battery"]["value"]["is_charging"].is_null());
    }

    #[test]
    fn availability_is_explicit_for_missing_hardware_and_failed_access() {
        let fans: Availability<Vec<FanReading>> = Availability::Unavailable {
            reason: "SMC access denied".into(),
        };
        let battery: Availability<BatteryReading> = Availability::NotPresent;

        let fans_value = serde_json::to_value(fans).expect("fans should serialize");
        let battery_value = serde_json::to_value(battery).expect("battery should serialize");

        assert_eq!(fans_value["status"], "unavailable");
        assert_eq!(fans_value["reason"], "SMC access denied");
        assert_eq!(battery_value["status"], "not_present");
        assert!(battery_value.get("value").is_none());
    }

    #[test]
    fn missing_top_processes_deserializes_as_not_present() {
        let mut value =
            serde_json::to_value(HardwareTelemetrySnapshot::fixture()).expect("serialize");
        value.as_object_mut().unwrap().remove("top_processes");
        let parsed: HardwareTelemetrySnapshot =
            serde_json::from_value(value).expect("deserialize without top_processes");
        assert_eq!(parsed.top_processes, Availability::NotPresent);
    }
}
