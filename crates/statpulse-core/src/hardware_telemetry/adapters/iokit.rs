use crate::hardware_telemetry::contract::{Availability, BatteryReading};
use crate::hardware_telemetry::snapshot::IokitTelemetryAdapter;
use crate::smc;

#[derive(Clone, Copy, Default)]
pub struct IokitAdapter;

#[derive(Clone, Copy, Default)]
pub struct IokitTrayAdapter;

fn battery_from(reading: Result<Option<BatteryReading>, String>) -> Availability<BatteryReading> {
    match reading {
        Ok(Some(value)) => Availability::Available { value },
        Ok(None) => Availability::NotPresent,
        Err(reason) => Availability::Unavailable { reason },
    }
}

impl IokitTelemetryAdapter for IokitAdapter {
    fn battery(&self) -> Availability<BatteryReading> {
        battery_from(smc::get_battery_reading())
    }
}

impl IokitTelemetryAdapter for IokitTrayAdapter {
    fn battery(&self) -> Availability<BatteryReading> {
        battery_from(smc::get_tray_battery_reading())
    }
}
