use crate::hardware_telemetry::contract::{BatteryReading, FanMode, FanReading};
use crate::proc_info::round1;
use std::os::raw::c_int;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TRAY_CHASSIS_TTL: Duration = Duration::from_millis(4500);
const TRAY_BATTERY_TTL: Duration = Duration::from_millis(4500);

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct BatteryInfoC {
    pub percentage: c_int,
    pub is_charging: c_int,
    pub cycle_count: c_int,
    pub temperature: f64,
    pub power_watts: f64,
    pub has_percentage: c_int,
    pub has_charging: c_int,
    pub has_cycle_count: c_int,
    pub has_temperature: c_int,
    pub has_power_watts: c_int,
}

extern "C" {
    pub fn SMCOpen(conn: *mut u32) -> c_int;
    pub fn SMCReadFloatKey(key: u32, conn: u32, out_val: *mut f32) -> c_int;
    pub fn SMCReadFloatBatch(
        keys: *const u32,
        out_vals: *mut f32,
        out_ok: *mut u8,
        count: c_int,
        conn: u32,
    ) -> c_int;
    pub fn getFanCount(conn: u32) -> c_int;
    pub fn getFanMinSpeed(fan_num: c_int, conn: u32) -> f32;
    pub fn getFanMaxSpeed(fan_num: c_int, conn: u32) -> f32;
    pub fn setFanSpeed(fan_num: c_int, speed: c_int, conn: u32) -> c_int;
    pub fn setFanAuto(fan_num: c_int, conn: u32) -> c_int;
    pub fn setAllFansAuto(conn: u32) -> c_int;
    pub fn probeChargeControl(conn: u32) -> c_int;
    pub fn readBatteryChargingEnabled(conn: u32) -> c_int;
    pub fn setBatteryChargingEnabled(enabled: c_int, conn: u32) -> c_int;
    pub fn restoreBatteryCharging(conn: u32) -> c_int;
    pub fn fetch_battery_info(info: *mut BatteryInfoC) -> c_int;
}

static SMC_CONNECTION: Mutex<u32> = Mutex::new(0);
static CACHED_SMC_CONN: AtomicU32 = AtomicU32::new(0);

fn smc_connection() -> Option<u32> {
    let cached = CACHED_SMC_CONN.load(Ordering::Acquire);
    if cached != 0 {
        return Some(cached);
    }
    let mut conn = SMC_CONNECTION.lock().unwrap();
    if *conn != 0 {
        CACHED_SMC_CONN.store(*conn, Ordering::Release);
        return Some(*conn);
    }
    let mut new_conn: u32 = 0;
    let res = unsafe { SMCOpen(&mut new_conn) };
    if res == 0 && new_conn != 0 {
        *conn = new_conn;
        CACHED_SMC_CONN.store(new_conn, Ordering::Release);
        Some(new_conn)
    } else {
        None
    }
}

pub fn ensure_smc_open() -> bool {
    smc_connection().is_some()
}

pub fn with_smc_connection<T>(
    operation: impl FnOnce(u32) -> Result<T, String>,
) -> Result<T, String> {
    let conn = smc_connection().ok_or_else(|| "SMC access is unavailable".to_string())?;
    operation(conn)
}

#[inline]
const fn fourcc(key: &str) -> u32 {
    let b = key.as_bytes();
    ((b[0] as u32) << 24) | ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | (b[3] as u32)
}

#[inline]
fn read_smc_fourcc(key: u32, conn: u32) -> Option<f32> {
    let mut fval: f32 = 0.0;
    if unsafe { SMCReadFloatKey(key, conn, &mut fval) } != 0 && (0.0..65535.0).contains(&fval) {
        Some(fval)
    } else {
        None
    }
}

pub fn read_smc_key(key_str: &str) -> Option<f32> {
    if key_str.len() != 4 || !key_str.is_ascii() {
        return None;
    }
    let conn = smc_connection()?;
    read_smc_fourcc(fourcc(key_str), conn)
}

const CPU_INTEL_KEYS: &[&str] = &[
    "TC0P", "TCXC", "TC0E", "TC0F", "TC0D", "TC1C", "TC2C", "TC3C", "TC4C",
];
const GPU_INTEL_KEYS: &[&str] = &["TGDD", "TG0P", "TG0D", "TG0E", "TG0F"];

const CPU_APPLE_SILICON_KEYS: &[&str] = &[
    "Te04", "Te05", "Te09", "Te0H", "Te0L", "Te0P", "Te0S", "Tf04", "Tf09", "Tf0A", "Tf0B", "Tf0D",
    "Tf0E", "Tf14", "Tf18", "Tf19", "Tf1A", "Tf24", "Tf28", "Tf29", "Tf2A", "Tf44", "Tf49", "Tf4A",
    "Tf4B", "Tf4D", "Tf4E", "Tp01", "Tp05", "Tp09", "Tp0D", "Tp0H", "Tp0L", "Tp0P", "Tp0T", "Tp0X",
    "Tp0b", "Tp0f", "Tp0j", "Tp0n", "Tp0r", "Tp0v", "Tp0z", "Tp19", "Tp1d", "Tp1f", "Tp1h", "Tp1n",
    "Tp1p", "Tp1t", "Tp1v", "Tp2a", "Tp2f", "Tp2h",
];
const GPU_APPLE_SILICON_KEYS: &[&str] = &[
    "Tg04", "Tg05", "Tg0D", "Tg0G", "Tg0H", "Tg0K", "Tg0L", "Tg0T", "Tg0U", "Tg0V", "Tg0X", "Tg0d",
    "Tg0f", "Tg0g", "Tg0j", "Tg0k", "Tg1U", "Tg1Y", "Tg1c", "Tg1f", "Tg1g", "Tg1j", "Tg1k",
];
const CHASSIS_SMC_KEYS: &[(&str, &str)] = &[
    ("TH0a", "SSD NAND A"),
    ("TH0b", "SSD NAND B"),
    ("TH0F", "SSD NAND C"),
    ("TH0x", "SSD Controller"),
    ("Ts0P", "Palm Rest L"),
    ("Ts1P", "Palm Rest R"),
    ("Ta0P", "Airflow Intake"),
    ("TaLP", "Airflow Left"),
    ("TaSP", "Airflow System"),
    ("TaRF", "Airflow Rear"),
    ("TB0T", "Battery Cell 1"),
    ("TB1T", "Battery Cell 2"),
    ("Tm0P", "Logic Board"),
    ("TW0P", "Wi-Fi Module"),
    ("TW0p", "Wi-Fi Proximity"),
];
const POWER_SMC_KEYS: &[&str] = &["PSTR", "PDTR", "PCPT", "PCPC"];

#[derive(Clone)]
struct DiscoveredTempSensor {
    key: &'static str,
    fourcc: u32,
    label: String,
    min_temp: f32,
}

static SUPPORTED_CPU_SENSORS: OnceLock<Vec<DiscoveredTempSensor>> = OnceLock::new();
static SUPPORTED_GPU_SENSORS: OnceLock<Vec<DiscoveredTempSensor>> = OnceLock::new();
static SUPPORTED_CHASSIS_SENSORS: OnceLock<Vec<DiscoveredTempSensor>> = OnceLock::new();
type TrayChassisCache = Option<(Instant, Vec<(String, String, f64)>)>;
static TRAY_CHASSIS_CACHE: OnceLock<Mutex<TrayChassisCache>> = OnceLock::new();
type TrayBatteryCache = Option<(Instant, Option<BatteryReading>)>;
static TRAY_BATTERY_CACHE: OnceLock<Mutex<TrayBatteryCache>> = OnceLock::new();
static DISCOVERED_SYSTEM_POWER_KEY: OnceLock<Option<u32>> = OnceLock::new();
static DISCOVERED_CPU_POWER_KEY: OnceLock<Option<u32>> = OnceLock::new();
static CACHED_FAN_COUNT: OnceLock<i32> = OnceLock::new();
static FAN_STATIC_METADATA: OnceLock<Mutex<[FanStaticSlot; 10]>> = OnceLock::new();

#[derive(Clone, Copy, Default)]
struct FanStaticMetadata {
    min_speed_rpm: Option<i32>,
    max_speed_rpm: Option<i32>,
    mode_key_lowercase: Option<bool>,
}

#[derive(Clone, Copy, Default)]
struct FanStaticSlot {
    initialized: bool,
    meta: FanStaticMetadata,
}

fn arch_temp_key_order<'a>(
    apple_keys: &'a [&'a str],
    intel_keys: &'a [&'a str],
) -> (&'a [&'a str], &'a [&'a str]) {
    if cfg!(target_arch = "aarch64") {
        (apple_keys, intel_keys)
    } else {
        (intel_keys, apple_keys)
    }
}

fn discover_temp_keys(
    primary: &[&'static str],
    secondary: &[&'static str],
    conn: u32,
) -> Vec<&'static str> {
    let scan = |keys: &[&'static str]| -> Vec<&'static str> {
        keys.iter()
            .copied()
            .filter(|k| read_smc_fourcc(fourcc(k), conn).is_some_and(|t| t > 15.0 && t < 125.0))
            .collect()
    };
    let found = scan(primary);
    if found.is_empty() {
        scan(secondary)
    } else {
        found
    }
}

fn supported_cpu_sensors(conn: u32) -> &'static [DiscoveredTempSensor] {
    SUPPORTED_CPU_SENSORS.get_or_init(|| {
        let (primary, secondary) = arch_temp_key_order(CPU_APPLE_SILICON_KEYS, CPU_INTEL_KEYS);
        let mut e_idx = 1;
        let mut p_idx = 1;
        let mut cpu_idx = 1;
        discover_temp_keys(primary, secondary, conn)
            .into_iter()
            .map(|key| {
                let label = if key.starts_with("Te") {
                    let l = format!("E-Core {e_idx}");
                    e_idx += 1;
                    l
                } else if key.starts_with("Tp") {
                    let l = format!("P-Core {p_idx}");
                    p_idx += 1;
                    l
                } else {
                    let l = format!("CPU Core {cpu_idx}");
                    cpu_idx += 1;
                    l
                };
                DiscoveredTempSensor {
                    key,
                    fourcc: fourcc(key),
                    label,
                    min_temp: 15.0,
                }
            })
            .collect()
    })
}

fn supported_gpu_sensors(conn: u32) -> &'static [DiscoveredTempSensor] {
    SUPPORTED_GPU_SENSORS.get_or_init(|| {
        let (primary, secondary) = arch_temp_key_order(GPU_APPLE_SILICON_KEYS, GPU_INTEL_KEYS);
        (1..)
            .zip(discover_temp_keys(primary, secondary, conn))
            .map(|(idx, key)| DiscoveredTempSensor {
                key,
                fourcc: fourcc(key),
                label: format!("GPU {idx}"),
                min_temp: 15.0,
            })
            .collect()
    })
}

fn supported_chassis_sensors(conn: u32) -> &'static [DiscoveredTempSensor] {
    SUPPORTED_CHASSIS_SENSORS.get_or_init(|| {
        CHASSIS_SMC_KEYS
            .iter()
            .copied()
            .filter(|&(k, _)| {
                read_smc_fourcc(fourcc(k), conn).is_some_and(|t| t > 10.0 && t < 125.0)
            })
            .map(|(key, label)| DiscoveredTempSensor {
                key,
                fourcc: fourcc(key),
                label: label.to_string(),
                min_temp: 10.0,
            })
            .collect()
    })
}

pub fn is_cpu_sensor_key(key: &str) -> bool {
    key.starts_with("Te") || key.starts_with("Tf") || key.starts_with("Tp") || key.starts_with("TC")
}

pub fn average_top_cpu_celsius(temps: impl IntoIterator<Item = f64>) -> Option<f64> {
    let mut valid: Vec<f64> = temps.into_iter().collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(|a, b| b.total_cmp(a));
    let top_count = std::cmp::min(4, valid.len());
    let sum: f64 = valid.iter().take(top_count).sum();
    Some(round1(sum / top_count as f64))
}

pub fn get_system_power_watts() -> Option<f64> {
    let conn = smc_connection()?;
    let key = *DISCOVERED_SYSTEM_POWER_KEY.get_or_init(|| {
        POWER_SMC_KEYS.iter().copied().find_map(|k| {
            let fcc = fourcc(k);
            let w = read_smc_fourcc(fcc, conn)?;
            (w > 0.2 && w < 500.0).then_some(fcc)
        })
    });
    let fcc = key?;
    read_smc_fourcc(fcc, conn)
        .filter(|&w| w > 0.2 && w < 500.0)
        .map(|w| round1(f64::from(w)))
}

pub fn get_dc_in_power_watts() -> Option<f64> {
    let conn = smc_connection()?;
    read_smc_fourcc(fourcc("PDTR"), conn)
        .filter(|&w| w > 0.2 && w < 500.0)
        .map(|w| round1(f64::from(w)))
}

pub fn get_smc_cpu_power_watts() -> Option<f64> {
    let conn = smc_connection()?;
    let key = *DISCOVERED_CPU_POWER_KEY.get_or_init(|| {
        ["PCPC", "PC0C", "PHPC"].iter().copied().find_map(|k| {
            let fcc = fourcc(k);
            let w = read_smc_fourcc(fcc, conn)?;
            (w > 0.05 && w < 300.0).then_some(fcc)
        })
    });
    let fcc = key?;
    read_smc_fourcc(fcc, conn)
        .filter(|&w| w > 0.05 && w < 300.0)
        .map(f64::from)
}

pub fn get_smc_dram_power_watts() -> Option<f64> {
    let conn = smc_connection()?;
    read_smc_fourcc(fourcc("PMVR"), conn)
        .filter(|&w| w > 0.05 && w < 150.0)
        .map(f64::from)
}

pub fn is_gpu_sensor_key(key: &str) -> bool {
    key.starts_with("Tg") || key.starts_with("TG") || key.starts_with("TCGC")
}

fn read_sensor_batch(groups: &[&[DiscoveredTempSensor]], conn: u32) -> Vec<(String, String, f64)> {
    let total: usize = groups.iter().map(|g| g.len()).sum();
    if total == 0 {
        return Vec::new();
    }

    let mut keys = Vec::with_capacity(total);
    let mut vals = vec![0.0_f32; total];
    let mut ok = vec![0_u8; total];
    for group in groups {
        for s in *group {
            keys.push(s.fourcc);
        }
    }

    unsafe {
        SMCReadFloatBatch(
            keys.as_ptr(),
            vals.as_mut_ptr(),
            ok.as_mut_ptr(),
            total as c_int,
            conn,
        );
    }

    let mut sensors = Vec::with_capacity(total);
    let mut idx = 0;
    for group in groups {
        for s in *group {
            if ok[idx] != 0 {
                let t = vals[idx];
                if t > s.min_temp && t < 125.0 {
                    sensors.push((s.key.to_string(), s.label.clone(), round1(f64::from(t))));
                }
            }
            idx += 1;
        }
    }
    sensors
}

fn collect_sensors(include_chassis: bool) -> Vec<(String, String, f64)> {
    let Some(conn) = smc_connection() else {
        return Vec::new();
    };
    let cpu = supported_cpu_sensors(conn);
    let gpu = supported_gpu_sensors(conn);
    let chassis = if include_chassis {
        supported_chassis_sensors(conn)
    } else {
        &[]
    };
    read_sensor_batch(&[cpu, gpu, chassis], conn)
}

pub fn get_all_sensors() -> Vec<(String, String, f64)> {
    collect_sensors(true)
}

fn collect_tray_sensors_with_cache(
    cache: &Mutex<TrayChassisCache>,
    now: Instant,
    has_chassis: bool,
    read_core: impl FnOnce() -> Vec<(String, String, f64)>,
    read_all: impl FnOnce() -> Vec<(String, String, f64)>,
) -> Vec<(String, String, f64)> {
    if !has_chassis {
        return read_core();
    }
    let cached_chassis = cache.lock().ok().and_then(|guard| {
        let (at, readings) = guard.as_ref()?;
        (now.saturating_duration_since(*at) < TRAY_CHASSIS_TTL).then(|| readings.clone())
    });

    if let Some(mut chassis_readings) = cached_chassis {
        let mut sensors = read_core();
        sensors.append(&mut chassis_readings);
        return sensors;
    }

    let core_and_chassis = read_all();
    let core_len = core_and_chassis
        .iter()
        .position(|(k, _, _)| !is_cpu_sensor_key(k) && !is_gpu_sensor_key(k))
        .unwrap_or(core_and_chassis.len());
    let chassis_fresh = core_and_chassis[core_len..].to_vec();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((now, chassis_fresh));
    }
    core_and_chassis
}

/// Tray telemetry path: reads CPU and GPU die temperatures live on every call,
/// while reusing slow-changing chassis sensor readings within `TRAY_CHASSIS_TTL`
/// (<5 s policy staleness window) to reduce AppleSMC kernel calls.
pub fn get_tray_sensors() -> Vec<(String, String, f64)> {
    let Some(conn) = smc_connection() else {
        return Vec::new();
    };
    let cpu = supported_cpu_sensors(conn);
    let gpu = supported_gpu_sensors(conn);
    let chassis = supported_chassis_sensors(conn);
    let cache = TRAY_CHASSIS_CACHE.get_or_init(|| Mutex::new(None));
    collect_tray_sensors_with_cache(
        cache,
        Instant::now(),
        !chassis.is_empty(),
        || read_sensor_batch(&[cpu, gpu], conn),
        || read_sensor_batch(&[cpu, gpu, chassis], conn),
    )
}

/// Read only CPU and GPU temperature sensors (skipping chassis sensors for fast telemetry exports).
pub fn get_core_temperatures() -> Vec<(String, String, f64)> {
    collect_sensors(false)
}

fn fan_label(count: i32, index: i32) -> String {
    match (count, index) {
        (1, 0) => "Fan 1".into(),
        (_, 0) => "Fan 1 (Left)".into(),
        (_, 1) => "Fan 2 (Right)".into(),
        _ => format!("Fan {}", index + 1),
    }
}

fn cached_fan_count() -> Result<i32, String> {
    if let Some(&count) = CACHED_FAN_COUNT.get() {
        return Ok(count);
    }
    let count = with_smc_connection(|conn| Ok(unsafe { getFanCount(conn) }))?;
    if count >= 0 {
        let _ = CACHED_FAN_COUNT.set(count);
    }
    Ok(count)
}

#[inline]
fn fan_key_fourcc(index: i32, suffix: [u8; 2]) -> u32 {
    let digit = b'0' + (index as u8);
    ((b'F' as u32) << 24) | ((digit as u32) << 16) | ((suffix[0] as u32) << 8) | (suffix[1] as u32)
}

#[cfg_attr(not(test), allow(dead_code))]
fn collect_fan_readings_cached(
    count: i32,
    static_cache: &mut std::collections::HashMap<i32, FanStaticMetadata>,
    read: &impl Fn(&str) -> Option<f32>,
) -> Result<Vec<FanReading>, String> {
    if count < 0 {
        return Err("hardware fan count is unavailable".into());
    }
    let mut fans = Vec::with_capacity(count as usize);
    for i in 0..count {
        let speed_rpm = read(&format!("F{i}Ac"))
            .map(|v| v.round() as i32)
            .ok_or_else(|| format!("declared fan {i} reports no speed"))?;

        let meta = static_cache.entry(i).or_insert_with(|| FanStaticMetadata {
            min_speed_rpm: read(&format!("F{i}Mn")).map(|v| v.round() as i32),
            max_speed_rpm: read(&format!("F{i}Mx")).map(|v| v.round() as i32),
            mode_key_lowercase: None,
        });

        let target_speed_rpm = read(&format!("F{i}Tg")).map(|v| v.round() as i32);
        let raw_mode = match meta.mode_key_lowercase {
            Some(false) => read(&format!("F{i}Md")),
            Some(true) => read(&format!("F{i}md")),
            None => {
                if let Some(v) = read(&format!("F{i}Md")) {
                    meta.mode_key_lowercase = Some(false);
                    Some(v)
                } else if let Some(v) = read(&format!("F{i}md")) {
                    meta.mode_key_lowercase = Some(true);
                    Some(v)
                } else {
                    None
                }
            }
        };
        let mode = raw_mode.map(|v| {
            if (v as i32) == 1 {
                FanMode::Manual
            } else {
                FanMode::SystemAuto
            }
        });

        fans.push(FanReading {
            id: i as usize,
            label: fan_label(count, i),
            speed_rpm,
            min_speed_rpm: meta.min_speed_rpm,
            max_speed_rpm: meta.max_speed_rpm,
            target_speed_rpm,
            mode,
        });
    }
    Ok(fans)
}

// Reads the declared fans keyed by the checked hardware count. A fan that was
// counted but no longer reports a speed is an error, not a partial reading:
// the policy must never heartbeat a missing controlled fan.
#[cfg_attr(not(test), allow(dead_code))]
fn collect_fan_readings(
    count: i32,
    read: impl Fn(&str) -> Option<f32>,
) -> Result<Vec<FanReading>, String> {
    collect_fan_readings_cached(count, &mut std::collections::HashMap::new(), &read)
}

pub fn get_fan_readings() -> Result<Vec<FanReading>, String> {
    let count = cached_fan_count()?;
    if count < 0 {
        return Err("hardware fan count is unavailable".into());
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let conn = smc_connection().ok_or_else(|| "SMC access is unavailable".to_string())?;
    let n = (count as usize).min(10);

    let cache = FAN_STATIC_METADATA.get_or_init(|| Mutex::new([FanStaticSlot::default(); 10]));
    let mut slots = { *cache.lock().unwrap() };

    let mut keys = Vec::with_capacity(n * 3);
    let mut need_probe_mode = false;
    for (i, slot) in slots.iter_mut().enumerate().take(n) {
        let idx = i as i32;
        if !slot.initialized {
            slot.meta.min_speed_rpm =
                read_smc_fourcc(fan_key_fourcc(idx, *b"Mn"), conn).map(|v| v.round() as i32);
            slot.meta.max_speed_rpm =
                read_smc_fourcc(fan_key_fourcc(idx, *b"Mx"), conn).map(|v| v.round() as i32);
            if read_smc_fourcc(fan_key_fourcc(idx, *b"Md"), conn).is_some() {
                slot.meta.mode_key_lowercase = Some(false);
            } else if read_smc_fourcc(fan_key_fourcc(idx, *b"md"), conn).is_some() {
                slot.meta.mode_key_lowercase = Some(true);
            } else {
                need_probe_mode = true;
            }
            slot.initialized = true;
        } else if slot.meta.mode_key_lowercase.is_none() {
            need_probe_mode = true;
        }
        keys.push(fan_key_fourcc(idx, *b"Ac"));
        keys.push(fan_key_fourcc(idx, *b"Tg"));
        let mode_suffix = match slot.meta.mode_key_lowercase {
            Some(true) => *b"md",
            _ => *b"Md",
        };
        keys.push(fan_key_fourcc(idx, mode_suffix));
    }

    let total = keys.len();
    let mut vals = vec![0.0_f32; total];
    let mut ok = vec![0_u8; total];
    unsafe {
        SMCReadFloatBatch(
            keys.as_ptr(),
            vals.as_mut_ptr(),
            ok.as_mut_ptr(),
            total as c_int,
            conn,
        );
    }

    let mut fans = Vec::with_capacity(n);
    for (i, slot) in slots.iter_mut().enumerate().take(n) {
        let idx = i as i32;
        let base = i * 3;
        if ok[base] == 0 || !(0.0..65535.0).contains(&vals[base]) {
            return Err(format!("declared fan {i} reports no speed"));
        }
        let speed_rpm = vals[base].round() as i32;
        let target_speed_rpm = (ok[base + 1] != 0 && (0.0..65535.0).contains(&vals[base + 1]))
            .then(|| vals[base + 1].round() as i32);

        let raw_mode = if ok[base + 2] != 0 && (0.0..65535.0).contains(&vals[base + 2]) {
            if slot.meta.mode_key_lowercase.is_none() {
                slot.meta.mode_key_lowercase = Some(false);
            }
            Some(vals[base + 2])
        } else if need_probe_mode && slot.meta.mode_key_lowercase.is_none() {
            read_smc_fourcc(fan_key_fourcc(idx, *b"md"), conn).inspect(|_| {
                slot.meta.mode_key_lowercase = Some(true);
            })
        } else {
            None
        };
        let mode = raw_mode.map(|v| {
            if (v as i32) == 1 {
                FanMode::Manual
            } else {
                FanMode::SystemAuto
            }
        });

        fans.push(FanReading {
            id: i,
            label: fan_label(count, idx),
            speed_rpm,
            min_speed_rpm: slot.meta.min_speed_rpm,
            max_speed_rpm: slot.meta.max_speed_rpm,
            target_speed_rpm,
            mode,
        });
    }

    if let Ok(mut guard) = cache.lock() {
        *guard = slots;
    }
    Ok(fans)
}

/// Read only live RPM (`F{i}Ac`) per fan for telemetry export paths.
pub fn get_fan_speeds_fast() -> Result<Vec<FanReading>, String> {
    let count = cached_fan_count()?;
    if count < 0 {
        return Err("hardware fan count is unavailable".into());
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let conn = smc_connection().ok_or_else(|| "SMC access is unavailable".to_string())?;
    let n = (count as usize).min(10);
    let mut keys = [0_u32; 10];
    let mut vals = [0.0_f32; 10];
    let mut ok = [0_u8; 10];
    for (i, key) in keys.iter_mut().enumerate().take(n) {
        *key = fan_key_fourcc(i as i32, *b"Ac");
    }
    unsafe {
        SMCReadFloatBatch(
            keys.as_ptr(),
            vals.as_mut_ptr(),
            ok.as_mut_ptr(),
            n as c_int,
            conn,
        );
    }
    let mut fans = Vec::with_capacity(n);
    for i in 0..n {
        if ok[i] == 0 || !(0.0..65535.0).contains(&vals[i]) {
            return Err(format!("declared fan {i} reports no speed"));
        }
        fans.push(FanReading {
            id: i,
            label: fan_label(count, i as i32),
            speed_rpm: vals[i].round() as i32,
            min_speed_rpm: None,
            max_speed_rpm: None,
            target_speed_rpm: None,
            mode: None,
        });
    }
    Ok(fans)
}

pub fn get_battery_reading() -> Result<Option<BatteryReading>, String> {
    let mut c_info: BatteryInfoC = unsafe { std::mem::zeroed() };
    let status = unsafe { fetch_battery_info(&mut c_info) };

    match status {
        1 => {
            let battery_watts = (c_info.has_power_watts != 0).then_some(c_info.power_watts);
            let power_watts = match battery_watts {
                Some(w) if w >= 0.2 => Some(w),
                _ => get_system_power_watts().or(battery_watts),
            };
            Ok(Some(BatteryReading {
                charge_percent: (c_info.has_percentage != 0).then_some(c_info.percentage),
                temperature_celsius: (c_info.has_temperature != 0)
                    .then_some(round1(c_info.temperature)),
                is_charging: (c_info.has_charging != 0).then_some(c_info.is_charging != 0),
                cycle_count: (c_info.has_cycle_count != 0).then_some(c_info.cycle_count),
                power_watts,
            }))
        }
        0 => Ok(None),
        _ => Err("IOKit battery access is unavailable".into()),
    }
}

pub fn invalidate_tray_battery_cache() {
    if let Some(cache) = TRAY_BATTERY_CACHE.get() {
        if let Ok(mut guard) = cache.lock() {
            *guard = None;
        }
    }
}

fn collect_tray_battery_with_cache(
    cache: &Mutex<TrayBatteryCache>,
    now: Instant,
    read_live: impl FnOnce() -> Result<Option<BatteryReading>, String>,
) -> Result<Option<BatteryReading>, String> {
    let cached = cache.lock().ok().and_then(|guard| {
        let (at, reading) = guard.as_ref()?;
        (now.saturating_duration_since(*at) < TRAY_BATTERY_TTL).then(|| reading.clone())
    });
    if let Some(reading) = cached {
        return Ok(reading);
    }

    let reading = read_live()?;
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((now, reading.clone()));
    }
    Ok(reading)
}

/// Tray telemetry path: reuses recent `BatteryReading` within `TRAY_BATTERY_TTL`
/// (invalidated immediately on charge-control writes) to avoid querying
/// `IOPSCopyPowerSourcesInfo()` + `IORegistryEntryCreateCFProperties` every 1.5s.
pub fn get_tray_battery_reading() -> Result<Option<BatteryReading>, String> {
    let cache = TRAY_BATTERY_CACHE.get_or_init(|| Mutex::new(None));
    collect_tray_battery_with_cache(cache, Instant::now(), get_battery_reading)
}

#[cfg(test)]
mod tests {
    use super::collect_fan_readings;

    #[test]
    fn negative_fan_count_is_unavailable() {
        assert!(collect_fan_readings(-1, |_| None).is_err());
    }

    #[test]
    fn zero_fan_count_probes_no_fan_keys() {
        let fans =
            collect_fan_readings(0, |_| panic!("fan key probed without a declared fan")).unwrap();
        assert!(fans.is_empty());
    }

    #[test]
    fn missing_declared_speed_fails_instead_of_returning_partial() {
        let result = collect_fan_readings(2, |key| if key == "F0Ac" { Some(2100.0) } else { None });
        assert!(result.is_err());
    }

    #[test]
    fn all_declared_speeds_produce_readings() {
        let fans = collect_fan_readings(2, |key| match key {
            "F0Ac" | "F1Ac" => Some(2100.0),
            _ => None,
        })
        .unwrap();
        assert_eq!(fans.len(), 2);
        assert_eq!(fans[0].speed_rpm, 2100);
    }

    #[test]
    fn static_fan_metadata_and_mode_key_are_cached_after_first_probe() {
        use super::{collect_fan_readings_cached, FanStaticMetadata};
        use crate::hardware_telemetry::contract::FanMode;
        use std::cell::Cell;
        use std::collections::HashMap;

        let mut cache: HashMap<i32, FanStaticMetadata> = HashMap::new();
        let calls = Cell::new(0_usize);
        let first = collect_fan_readings_cached(1, &mut cache, &|key| {
            calls.set(calls.get() + 1);
            match key {
                "F0Ac" => Some(2400.0),
                "F0Mn" => Some(1200.0),
                "F0Mx" => Some(5800.0),
                "F0Tg" => Some(2400.0),
                "F0md" => Some(1.0),
                _ => None,
            }
        })
        .unwrap();
        assert_eq!(first[0].min_speed_rpm, Some(1200));
        assert_eq!(first[0].max_speed_rpm, Some(5800));
        assert_eq!(first[0].mode, Some(FanMode::Manual));
        assert_eq!(calls.get(), 6); // Ac, Mn, Mx, Tg, Md(miss), md(hit)

        calls.set(0);
        let second = collect_fan_readings_cached(1, &mut cache, &|key| {
            calls.set(calls.get() + 1);
            match key {
                "F0Ac" => Some(2500.0),
                "F0Tg" => Some(2500.0),
                "F0md" => Some(0.0),
                other => panic!("unexpected static key re-probe: {other}"),
            }
        })
        .unwrap();
        assert_eq!(second[0].speed_rpm, 2500);
        assert_eq!(second[0].min_speed_rpm, Some(1200));
        assert_eq!(second[0].mode, Some(FanMode::SystemAuto));
        assert_eq!(calls.get(), 3); // Only Ac, Tg, md
    }

    #[test]
    fn fourcc_helpers_encode_expected_big_endian_tags() {
        assert_eq!(super::fourcc("Tp01"), 0x5470_3031);
        assert_eq!(super::fan_key_fourcc(0, *b"Ac"), super::fourcc("F0Ac"));
        assert_eq!(super::fan_key_fourcc(1, *b"md"), super::fourcc("F1md"));
    }

    #[test]
    fn tray_chassis_cache_reuses_chassis_within_ttl_and_keeps_core_live() {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};

        let cache = Mutex::new(None);
        let t0 = Instant::now();
        let first = super::collect_tray_sensors_with_cache(
            &cache,
            t0,
            true,
            || panic!("cold cache should read all sensors"),
            || {
                vec![
                    ("Tp01".into(), "P-Core 1".into(), 60.0),
                    ("Tg04".into(), "GPU 1".into(), 52.0),
                    ("TH0a".into(), "SSD NAND A".into(), 35.0),
                ]
            },
        );
        assert_eq!(first.len(), 3);

        // Within TTL: core temps are read live, chassis comes from cache.
        let second = super::collect_tray_sensors_with_cache(
            &cache,
            t0 + Duration::from_secs(2),
            true,
            || {
                vec![
                    ("Tp01".into(), "P-Core 1".into(), 65.0),
                    ("Tg04".into(), "GPU 1".into(), 54.0),
                ]
            },
            || panic!("warm cache should not re-read chassis"),
        );
        assert_eq!(second[0].2, 65.0);
        assert_eq!(second[2], ("TH0a".into(), "SSD NAND A".into(), 35.0));

        // After TTL: refreshes all sensors.
        let third = super::collect_tray_sensors_with_cache(
            &cache,
            t0 + Duration::from_secs(5),
            true,
            || panic!("expired cache should refresh chassis"),
            || {
                vec![
                    ("Tp01".into(), "P-Core 1".into(), 63.0),
                    ("Tg04".into(), "GPU 1".into(), 53.0),
                    ("TH0a".into(), "SSD NAND A".into(), 36.0),
                ]
            },
        );
        assert_eq!(third[2].2, 36.0);
    }

    #[test]
    #[ignore = "live host smc timing diagnostic"]
    fn live_host_smc_timing() {
        use std::time::Instant;
        // Warm up discovery caches
        let _ = super::get_all_sensors();
        let _ = super::get_tray_sensors();
        let _ = super::get_fan_readings();
        let _ = super::get_battery_reading();
        let _ = super::get_system_power_watts();

        let n = 20;
        let mut t_temp = Vec::with_capacity(n);
        let mut t_tray = Vec::with_capacity(n);
        let mut t_fan = Vec::with_capacity(n);
        let mut t_bat = Vec::with_capacity(n);
        let mut t_pwr = Vec::with_capacity(n);
        let mut t_tray_total = Vec::with_capacity(n);

        for _ in 0..n {
            let s0 = Instant::now();
            let s_t = super::get_all_sensors();
            let d_temp = s0.elapsed().as_secs_f64() * 1000.0;

            let st = Instant::now();
            let s_tr = super::get_tray_sensors();
            let d_tray = st.elapsed().as_secs_f64() * 1000.0;

            let s1 = Instant::now();
            let _ = super::get_fan_readings();
            let d_fan = s1.elapsed().as_secs_f64() * 1000.0;

            let s2 = Instant::now();
            let _ = super::get_battery_reading();
            let d_bat = s2.elapsed().as_secs_f64() * 1000.0;

            let d_tray_total = d_tray + d_fan + d_bat;

            let s3 = Instant::now();
            let _ = super::get_system_power_watts();
            let d_pwr = s3.elapsed().as_secs_f64() * 1000.0;

            t_temp.push(d_temp);
            t_tray.push(d_tray);
            t_fan.push(d_fan);
            t_bat.push(d_bat);
            t_pwr.push(d_pwr);
            t_tray_total.push(d_tray_total);
            assert!(!s_t.is_empty());
            assert_eq!(s_tr.len(), s_t.len());
        }
        for v in [
            &mut t_temp,
            &mut t_tray,
            &mut t_fan,
            &mut t_bat,
            &mut t_pwr,
            &mut t_tray_total,
        ] {
            v.sort_by(f64::total_cmp);
        }
        println!(
            "SMC warm p50 (n={n}): all_temps={:.2}ms tray_temps={:.2}ms fans={:.2}ms battery={:.2}ms tray_total={:.2}ms sys_power={:.2}ms",
            t_temp[n / 2],
            t_tray[n / 2],
            t_fan[n / 2],
            t_bat[n / 2],
            t_tray_total[n / 2],
            t_pwr[n / 2],
        );
    }

    #[test]
    fn tray_battery_cache_reuses_within_ttl_and_refreshes_on_expiry() {
        use super::{collect_tray_battery_with_cache, TrayBatteryCache, TRAY_BATTERY_TTL};
        use crate::hardware_telemetry::contract::BatteryReading;
        use std::sync::Mutex;
        use std::time::Instant;

        let cache: Mutex<TrayBatteryCache> = Mutex::new(None);
        let t0 = Instant::now();
        let mut calls = 0_usize;
        let sample = |pct: i32| BatteryReading {
            charge_percent: Some(pct),
            temperature_celsius: Some(31.0),
            is_charging: Some(false),
            cycle_count: Some(114),
            power_watts: Some(12.0),
        };

        let r1 = collect_tray_battery_with_cache(&cache, t0, || {
            calls += 1;
            Ok(Some(sample(95)))
        })
        .unwrap()
        .unwrap();
        assert_eq!(r1.charge_percent, Some(95));
        assert_eq!(calls, 1);

        let r2 = collect_tray_battery_with_cache(&cache, t0 + TRAY_BATTERY_TTL / 2, || {
            calls += 1;
            Ok(Some(sample(94)))
        })
        .unwrap()
        .unwrap();
        assert_eq!(r2.charge_percent, Some(95));
        assert_eq!(calls, 1);

        let r3 = collect_tray_battery_with_cache(&cache, t0 + TRAY_BATTERY_TTL, || {
            calls += 1;
            Ok(Some(sample(94)))
        })
        .unwrap()
        .unwrap();
        assert_eq!(r3.charge_percent, Some(94));
        assert_eq!(calls, 2);
    }
}
