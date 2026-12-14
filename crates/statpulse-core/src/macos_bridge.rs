#[derive(Debug, Clone, Copy, Default)]
pub struct AppleSiliconMetrics {
    pub gpu_watts: f64,
    pub cpu_watts: f64,
    pub ane_watts: f64,
    pub dram_watts: f64,
    pub e_mhz: u32,
    pub p_mhz: u32,
    pub gpu_mhz: u32,
    pub e_active_pct: u8,
    pub p_active_pct: u8,
    pub gpu_active_pct: u8,
    pub dram_read_gbps: f64,
    pub dram_write_gbps: f64,
    pub dram_bw_gbps: f64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NativeApfsSpace {
    pub total_bytes: u64,
    pub important_avail_bytes: u64,
    pub strict_avail_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct NativeWifiReading {
    pub channel: String,
    pub phy_mode: String,
    pub security: String,
    pub tx_rate_mbps: u32,
    pub rssi_dbm: i32,
    pub noise_dbm: i32,
    pub snr_db: i32,
}

#[derive(Debug, Clone, Default)]
pub struct NativeAudioDevice {
    pub id: u32,
    pub name: String,
    pub is_input: bool,
    pub is_output: bool,
    pub is_default_output: bool,
    pub is_default_input: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NativeProcRusage {
    pub phys_footprint_bytes: u64,
    pub billed_energy_nj: u64,
    #[allow(dead_code)]
    pub serviced_energy_nj: u64,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct NativeAudioProcess {
    pub pid: u32,
    pub object_id: u32,
    pub name: String,
    #[allow(dead_code)]
    pub bundle_id: String,
    #[allow(dead_code)]
    pub is_running_output: bool,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NativeNowPlaying {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NativeUidProc {
    pub pid: u32,
    pub ppid: u32,
    pub is_stopped: bool,
    pub start_sec: u64,
    pub total_cpu_ns: u64,
    pub rss_kb: u64,
    pub comm: String,
}

#[derive(Debug, Clone, Default)]
pub struct NativeBluetoothDevice {
    pub name: String,
    pub device_type: String,
    pub connected: bool,
    pub battery_percent: Option<u8>,
    pub rssi: Option<i32>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NativeQuickSwitchState {
    pub dark_mode: bool,
    pub show_hidden_files: bool,
    pub show_desktop_icons: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeSleepAssertion {
    pub pid: u32,
    pub created_for_pid: Option<u32>,
    pub is_audio_in: bool,
    pub process_name: String,
    pub assertion_type: String,
    pub reason: String,
}

#[cfg(target_os = "macos")]
mod native {
    use super::{AppleSiliconMetrics, NativeAudioDevice, NativeWifiReading};
    use std::ffi::CStr;
    use std::os::raw::{c_char, c_int};

    #[repr(C)]
    #[derive(Default)]
    struct AppleSiliconMetricsC {
        gpu_watts: f64,
        cpu_watts: f64,
        ane_watts: f64,
        dram_watts: f64,
        e_mhz: u32,
        p_mhz: u32,
        gpu_mhz: u32,
        e_active_pct: u8,
        p_active_pct: u8,
        gpu_active_pct: u8,
        valid: u8,
        dram_read_gbps: f64,
        dram_write_gbps: f64,
        dram_bw_gbps: f64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ApfsDiskSpaceC {
        total_bytes: u64,
        important_avail_bytes: u64,
        strict_avail_bytes: u64,
        valid: u8,
    }

    #[repr(C)]
    struct WifiNativeC {
        channel: [c_char; 48],
        phy_mode: [c_char; 24],
        security: [c_char; 32],
        tx_rate_mbps: u32,
        rssi_dbm: i32,
        noise_dbm: i32,
        snr_db: i32,
        connected: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioDeviceNativeC {
        id: u32,
        name: [c_char; 96],
        is_input: u8,
        is_output: u8,
        is_default_output: u8,
        is_default_input: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ProcRusageC {
        phys_footprint_bytes: u64,
        billed_energy_nj: u64,
        serviced_energy_nj: u64,
        disk_read_bytes: u64,
        disk_write_bytes: u64,
        valid: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioProcessNativeC {
        pid: i32,
        object_id: u32,
        name: [c_char; 96],
        bundle_id: [c_char; 128],
        is_running_output: u8,
        volume: f32,
        muted: u8,
    }

    #[repr(C)]
    struct NowPlayingNativeC {
        app: [c_char; 64],
        title: [c_char; 128],
        artist: [c_char; 128],
        playing: u8,
        valid: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NativeUidProcC {
        pid: u32,
        ppid: u32,
        is_stopped: u8,
        start_sec: u64,
        total_cpu_ns: u64,
        rss_kb: u64,
        comm: [c_char; 512],
    }

    impl Default for NativeUidProcC {
        fn default() -> Self {
            unsafe { std::mem::zeroed() }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NativeBluetoothDeviceC {
        name: [c_char; 128],
        device_type: [c_char; 32],
        connected: u8,
        has_battery: u8,
        battery_percent: u8,
        has_rssi: u8,
        rssi: i32,
    }

    impl Default for NativeBluetoothDeviceC {
        fn default() -> Self {
            unsafe { std::mem::zeroed() }
        }
    }

    #[repr(C)]
    #[derive(Default)]
    struct NativeQuickSwitchC {
        dark_mode: u8,
        show_hidden_files: u8,
        show_desktop_icons: u8,
        valid: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NativeSleepAssertionC {
        pid: u32,
        created_for_pid: u32,
        is_audio_in: u8,
        process_name: [c_char; 128],
        assertion_type: [c_char; 64],
        reason: [c_char; 256],
    }

    impl Default for NativeSleepAssertionC {
        fn default() -> Self {
            unsafe { std::mem::zeroed() }
        }
    }

    extern "C" {
        fn sp_sample_apple_silicon_metrics(out: *mut AppleSiliconMetricsC) -> c_int;
        fn sp_read_thermal_pressure_level() -> c_int;
        fn sp_read_wifi_native(out: *mut WifiNativeC) -> c_int;
        fn sp_get_audio_volume_native(out_vol: *mut u8, in_vol: *mut u8, muted: *mut u8) -> c_int;
        fn sp_set_audio_volume_native(out_vol: c_int, in_vol: c_int, muted: c_int) -> c_int;
        fn sp_list_audio_devices_native(out: *mut AudioDeviceNativeC, max_count: c_int) -> c_int;
        fn sp_set_default_audio_device_native(device_id: u32, is_input: c_int) -> c_int;
        fn sp_get_input_mute_native(muted: *mut u8) -> c_int;
        fn sp_set_input_mute_native(muted: c_int) -> c_int;
        fn sp_register_global_hotkey(
            enabled: c_int,
            key_code: u32,
            modifier_bits: u32,
            callback: extern "C" fn(),
        ) -> c_int;
        fn sp_register_mic_mute_hotkey(
            enabled: c_int,
            key_code: u32,
            modifier_bits: u32,
            callback: extern "C" fn(),
        ) -> c_int;
        fn sp_post_user_notification(title: *const c_char, subtitle: *const c_char) -> c_int;
        fn sp_read_apfs_disk_space(out: *mut ApfsDiskSpaceC) -> c_int;
        fn sp_read_proc_rusage(pid: i32, out: *mut ProcRusageC) -> c_int;
        fn sp_audio_mixer_supported() -> c_int;
        fn sp_list_audio_processes_native(out: *mut AudioProcessNativeC, max_count: c_int)
            -> c_int;
        fn sp_set_app_audio_volume_native(
            pid: i32,
            object_id: u32,
            volume: f32,
            muted: c_int,
        ) -> c_int;
        fn sp_cleanup_audio_taps();
        fn sp_rebind_audio_taps_to_default_output() -> c_int;
        fn sp_read_now_playing_mediaremote(out: *mut NowPlayingNativeC) -> c_int;
        fn sp_is_any_mic_active_native() -> c_int;
        fn sp_is_any_camera_active_native() -> c_int;
        fn sp_list_uid_processes_native(out: *mut NativeUidProcC, max_count: c_int) -> c_int;
        fn sp_list_bluetooth_devices_native(
            out: *mut NativeBluetoothDeviceC,
            max_count: c_int,
        ) -> c_int;
        fn sp_list_tunnel_process_args_native(out: *mut c_char, max_bytes: c_int) -> c_int;
        fn sp_read_quick_switch_state_native(out: *mut NativeQuickSwitchC) -> c_int;
        fn sp_list_sleep_assertions_native(
            out: *mut NativeSleepAssertionC,
            max_count: c_int,
        ) -> c_int;
        fn sp_is_display_asleep_or_locked() -> c_int;
        fn sp_release_heap_pressure();
    }

    pub fn sample_apple_silicon_metrics() -> Option<AppleSiliconMetrics> {
        let mut raw = AppleSiliconMetricsC::default();
        if unsafe { sp_sample_apple_silicon_metrics(&mut raw) } == 1 && raw.valid != 0 {
            Some(AppleSiliconMetrics {
                gpu_watts: raw.gpu_watts,
                cpu_watts: raw.cpu_watts,
                ane_watts: raw.ane_watts,
                dram_watts: raw.dram_watts,
                e_mhz: raw.e_mhz,
                p_mhz: raw.p_mhz,
                gpu_mhz: raw.gpu_mhz,
                e_active_pct: raw.e_active_pct,
                p_active_pct: raw.p_active_pct,
                gpu_active_pct: raw.gpu_active_pct,
                dram_read_gbps: raw.dram_read_gbps,
                dram_write_gbps: raw.dram_write_gbps,
                dram_bw_gbps: raw.dram_bw_gbps,
            })
        } else {
            None
        }
    }

    pub fn read_native_apfs_space() -> Option<super::NativeApfsSpace> {
        let mut raw = ApfsDiskSpaceC::default();
        if unsafe { sp_read_apfs_disk_space(&mut raw) } == 1 && raw.valid != 0 {
            Some(super::NativeApfsSpace {
                total_bytes: raw.total_bytes,
                important_avail_bytes: raw.important_avail_bytes,
                strict_avail_bytes: raw.strict_avail_bytes,
            })
        } else {
            None
        }
    }

    pub fn read_native_thermal_pressure() -> Option<&'static str> {
        match unsafe { sp_read_thermal_pressure_level() } {
            0 => Some("nominal"),
            1 => Some("moderate"),
            2 => Some("heavy"),
            3 => Some("critical"),
            _ => None,
        }
    }

    pub fn read_native_wifi() -> Option<NativeWifiReading> {
        let mut raw: WifiNativeC = unsafe { std::mem::zeroed() };
        if unsafe { sp_read_wifi_native(&mut raw) } != 1 || raw.connected == 0 {
            return None;
        }
        let cstr = |buf: &[c_char]| -> String {
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        };
        Some(NativeWifiReading {
            channel: cstr(&raw.channel),
            phy_mode: cstr(&raw.phy_mode),
            security: cstr(&raw.security),
            tx_rate_mbps: raw.tx_rate_mbps,
            rssi_dbm: raw.rssi_dbm,
            noise_dbm: raw.noise_dbm,
            snr_db: raw.snr_db,
        })
    }

    pub fn get_native_audio_volume() -> Option<(u8, u8, bool)> {
        let (mut out_v, mut in_v, mut muted) = (0_u8, 50_u8, 0_u8);
        if unsafe { sp_get_audio_volume_native(&mut out_v, &mut in_v, &mut muted) } == 1 {
            Some((out_v, in_v, muted != 0))
        } else {
            None
        }
    }

    pub fn set_native_audio_volume(
        out_vol: Option<u8>,
        in_vol: Option<u8>,
        muted: Option<bool>,
    ) -> bool {
        let o = out_vol.map(|v| i32::from(v.min(100))).unwrap_or(-1);
        let i = in_vol.map(|v| i32::from(v.min(100))).unwrap_or(-1);
        let m = muted.map(|b| if b { 1 } else { 0 }).unwrap_or(-1);
        unsafe { sp_set_audio_volume_native(o, i, m) == 1 }
    }

    pub fn register_global_hotkey(binding: Option<(u16, u8)>, callback: extern "C" fn()) {
        let (enabled, key_code, modifiers) = match binding {
            Some((k, m)) => (1, u32::from(k), u32::from(m)),
            None => (0, 0, 0),
        };
        unsafe {
            let _ = sp_register_global_hotkey(enabled, key_code, modifiers, callback);
        }
    }

    pub fn register_mic_mute_hotkey(binding: Option<(u16, u8)>, callback: extern "C" fn()) {
        let (enabled, key_code, modifiers) = match binding {
            Some((k, m)) => (1, u32::from(k), u32::from(m)),
            None => (0, 0, 0),
        };
        unsafe {
            let _ = sp_register_mic_mute_hotkey(enabled, key_code, modifiers, callback);
        }
    }

    pub fn list_audio_devices() -> Vec<NativeAudioDevice> {
        let mut buf: Vec<AudioDeviceNativeC> = vec![unsafe { std::mem::zeroed() }; 32];
        let n = unsafe { sp_list_audio_devices_native(buf.as_mut_ptr(), 32) };
        if n <= 0 {
            return Vec::new();
        }
        buf.into_iter()
            .take(n as usize)
            .map(|raw| {
                let name = unsafe { CStr::from_ptr(raw.name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                NativeAudioDevice {
                    id: raw.id,
                    name,
                    is_input: raw.is_input != 0,
                    is_output: raw.is_output != 0,
                    is_default_output: raw.is_default_output != 0,
                    is_default_input: raw.is_default_input != 0,
                }
            })
            .collect()
    }

    pub fn set_default_audio_device(device_id: u32, is_input: bool) -> bool {
        unsafe { sp_set_default_audio_device_native(device_id, if is_input { 1 } else { 0 }) == 1 }
    }

    pub fn get_input_mute_native() -> Option<bool> {
        let mut muted: u8 = 0;
        if unsafe { sp_get_input_mute_native(&mut muted) } == 1 {
            Some(muted != 0)
        } else {
            None
        }
    }

    pub fn set_input_mute_native(muted: bool) -> bool {
        unsafe { sp_set_input_mute_native(if muted { 1 } else { 0 }) == 1 }
    }

    pub fn post_user_notification(title: &str, subtitle: &str) {
        let Ok(c_title) = std::ffi::CString::new(title) else {
            return;
        };
        let Ok(c_sub) = std::ffi::CString::new(subtitle) else {
            return;
        };
        unsafe {
            let _ = sp_post_user_notification(c_title.as_ptr(), c_sub.as_ptr());
        }
    }

    pub fn read_proc_rusage(pid: u32) -> Option<super::NativeProcRusage> {
        let mut raw = ProcRusageC::default();
        if unsafe { sp_read_proc_rusage(pid as i32, &mut raw) } == 1 && raw.valid != 0 {
            Some(super::NativeProcRusage {
                phys_footprint_bytes: raw.phys_footprint_bytes,
                billed_energy_nj: raw.billed_energy_nj,
                serviced_energy_nj: raw.serviced_energy_nj,
                disk_read_bytes: raw.disk_read_bytes,
                disk_write_bytes: raw.disk_write_bytes,
            })
        } else {
            None
        }
    }

    pub fn audio_mixer_supported() -> bool {
        unsafe { sp_audio_mixer_supported() == 1 }
    }

    pub fn list_audio_processes() -> Vec<super::NativeAudioProcess> {
        let mut buf: Vec<AudioProcessNativeC> = vec![unsafe { std::mem::zeroed() }; 32];
        let n = unsafe { sp_list_audio_processes_native(buf.as_mut_ptr(), 32) };
        if n <= 0 {
            return Vec::new();
        }
        buf.into_iter()
            .take(n as usize)
            .map(|raw| {
                let name = unsafe { CStr::from_ptr(raw.name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                let bundle_id = unsafe { CStr::from_ptr(raw.bundle_id.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                super::NativeAudioProcess {
                    pid: raw.pid.max(0) as u32,
                    object_id: raw.object_id,
                    name,
                    bundle_id,
                    is_running_output: raw.is_running_output != 0,
                    volume: raw.volume,
                    muted: raw.muted != 0,
                }
            })
            .collect()
    }

    pub fn set_app_audio_volume(pid: u32, object_id: u32, volume: f32, muted: bool) -> bool {
        unsafe {
            sp_set_app_audio_volume_native(pid as i32, object_id, volume, if muted { 1 } else { 0 })
                == 1
        }
    }

    pub fn cleanup_audio_taps() {
        unsafe { sp_cleanup_audio_taps() }
    }

    pub fn rebind_audio_taps_to_default_output() -> usize {
        unsafe { sp_rebind_audio_taps_to_default_output().max(0) as usize }
    }

    pub fn read_now_playing_mediaremote() -> Option<super::NativeNowPlaying> {
        let mut raw: NowPlayingNativeC = unsafe { std::mem::zeroed() };
        if unsafe { sp_read_now_playing_mediaremote(&mut raw) } != 1 || raw.valid == 0 {
            return None;
        }
        let app = unsafe { CStr::from_ptr(raw.app.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let title = unsafe { CStr::from_ptr(raw.title.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let artist = unsafe { CStr::from_ptr(raw.artist.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        if title.is_empty() {
            None
        } else {
            Some(super::NativeNowPlaying {
                app,
                title,
                artist,
                playing: raw.playing != 0,
            })
        }
    }

    pub fn is_any_mic_active_native() -> Option<bool> {
        match unsafe { sp_is_any_mic_active_native() } {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }

    pub fn is_any_camera_active_native() -> Option<bool> {
        match unsafe { sp_is_any_camera_active_native() } {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }

    pub fn list_uid_processes_native() -> Option<Vec<super::NativeUidProc>> {
        let mut raw = vec![NativeUidProcC::default(); 2048];
        let count = unsafe { sp_list_uid_processes_native(raw.as_mut_ptr(), raw.len() as c_int) };
        if count < 0 {
            return None;
        }
        let n = (count as usize).min(raw.len());
        Some(
            raw.into_iter()
                .take(n)
                .map(|r| {
                    let comm = unsafe { CStr::from_ptr(r.comm.as_ptr()) }
                        .to_string_lossy()
                        .into_owned();
                    super::NativeUidProc {
                        pid: r.pid,
                        ppid: r.ppid,
                        is_stopped: r.is_stopped != 0,
                        start_sec: r.start_sec,
                        total_cpu_ns: r.total_cpu_ns,
                        rss_kb: r.rss_kb,
                        comm,
                    }
                })
                .collect(),
        )
    }

    pub fn list_bluetooth_devices_native() -> Option<Vec<super::NativeBluetoothDevice>> {
        let mut raw = vec![NativeBluetoothDeviceC::default(); 64];
        let count =
            unsafe { sp_list_bluetooth_devices_native(raw.as_mut_ptr(), raw.len() as c_int) };
        if count < 0 {
            return None;
        }
        let n = (count as usize).min(raw.len());
        Some(
            raw.into_iter()
                .take(n)
                .map(|r| {
                    let name = unsafe { CStr::from_ptr(r.name.as_ptr()) }
                        .to_string_lossy()
                        .into_owned();
                    let device_type = unsafe { CStr::from_ptr(r.device_type.as_ptr()) }
                        .to_string_lossy()
                        .into_owned();
                    super::NativeBluetoothDevice {
                        name,
                        device_type: if device_type.is_empty() {
                            "Bluetooth".to_string()
                        } else {
                            device_type
                        },
                        connected: r.connected != 0,
                        battery_percent: (r.has_battery != 0).then_some(r.battery_percent),
                        rssi: (r.has_rssi != 0).then_some(r.rssi),
                    }
                })
                .collect(),
        )
    }

    pub fn list_tunnel_process_args_native() -> Option<String> {
        let mut buf = vec![0_u8; 32 * 1024];
        let written = unsafe {
            sp_list_tunnel_process_args_native(buf.as_mut_ptr() as *mut c_char, buf.len() as c_int)
        };
        if written < 0 {
            return None;
        }
        let len = (written as usize).min(buf.len());
        Some(String::from_utf8_lossy(&buf[..len]).into_owned())
    }

    pub fn read_quick_switch_state_native() -> Option<super::NativeQuickSwitchState> {
        let mut raw = NativeQuickSwitchC::default();
        if unsafe { sp_read_quick_switch_state_native(&mut raw) } == 1 && raw.valid != 0 {
            Some(super::NativeQuickSwitchState {
                dark_mode: raw.dark_mode != 0,
                show_hidden_files: raw.show_hidden_files != 0,
                show_desktop_icons: raw.show_desktop_icons != 0,
            })
        } else {
            None
        }
    }

    pub fn list_sleep_assertions_native() -> Option<Vec<super::NativeSleepAssertion>> {
        let mut raw = vec![NativeSleepAssertionC::default(); 256];
        let count =
            unsafe { sp_list_sleep_assertions_native(raw.as_mut_ptr(), raw.len() as c_int) };
        if count < 0 {
            return None;
        }
        let n = (count as usize).min(raw.len());
        Some(
            raw.into_iter()
                .take(n)
                .map(|r| super::NativeSleepAssertion {
                    pid: r.pid,
                    created_for_pid: (r.created_for_pid > 0).then_some(r.created_for_pid),
                    is_audio_in: r.is_audio_in != 0,
                    process_name: unsafe { CStr::from_ptr(r.process_name.as_ptr()) }
                        .to_string_lossy()
                        .into_owned(),
                    assertion_type: unsafe { CStr::from_ptr(r.assertion_type.as_ptr()) }
                        .to_string_lossy()
                        .into_owned(),
                    reason: unsafe { CStr::from_ptr(r.reason.as_ptr()) }
                        .to_string_lossy()
                        .into_owned(),
                })
                .collect(),
        )
    }

    pub fn is_display_asleep_or_locked() -> bool {
        unsafe { sp_is_display_asleep_or_locked() != 0 }
    }

    pub fn release_heap_pressure() {
        unsafe { sp_release_heap_pressure() }
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    use super::{AppleSiliconMetrics, NativeAudioDevice, NativeWifiReading};

    pub fn sample_apple_silicon_metrics() -> Option<AppleSiliconMetrics> {
        None
    }

    pub fn read_native_thermal_pressure() -> Option<&'static str> {
        None
    }

    pub fn read_native_wifi() -> Option<NativeWifiReading> {
        None
    }

    pub fn get_native_audio_volume() -> Option<(u8, u8, bool)> {
        None
    }

    pub fn set_native_audio_volume(
        _out_vol: Option<u8>,
        _in_vol: Option<u8>,
        _muted: Option<bool>,
    ) -> bool {
        false
    }

    pub fn register_global_hotkey(_binding: Option<(u16, u8)>, _callback: extern "C" fn()) {}

    pub fn register_mic_mute_hotkey(_binding: Option<(u16, u8)>, _callback: extern "C" fn()) {}

    pub fn list_audio_devices() -> Vec<NativeAudioDevice> {
        Vec::new()
    }

    pub fn set_default_audio_device(_device_id: u32, _is_input: bool) -> bool {
        false
    }

    pub fn get_input_mute_native() -> Option<bool> {
        None
    }

    pub fn set_input_mute_native(_muted: bool) -> bool {
        false
    }

    pub fn post_user_notification(_title: &str, _subtitle: &str) {}

    pub fn read_native_apfs_space() -> Option<super::NativeApfsSpace> {
        None
    }

    pub fn read_proc_rusage(_pid: u32) -> Option<super::NativeProcRusage> {
        None
    }

    pub fn audio_mixer_supported() -> bool {
        false
    }

    pub fn list_audio_processes() -> Vec<super::NativeAudioProcess> {
        Vec::new()
    }

    pub fn set_app_audio_volume(_pid: u32, _object_id: u32, _volume: f32, _muted: bool) -> bool {
        false
    }

    pub fn cleanup_audio_taps() {}

    pub fn rebind_audio_taps_to_default_output() -> usize {
        0
    }

    pub fn read_now_playing_mediaremote() -> Option<super::NativeNowPlaying> {
        None
    }

    pub fn is_any_mic_active_native() -> Option<bool> {
        None
    }

    pub fn is_any_camera_active_native() -> Option<bool> {
        None
    }

    pub fn list_uid_processes_native() -> Option<Vec<super::NativeUidProc>> {
        None
    }

    pub fn list_bluetooth_devices_native() -> Option<Vec<super::NativeBluetoothDevice>> {
        None
    }

    pub fn list_tunnel_process_args_native() -> Option<String> {
        None
    }

    pub fn read_quick_switch_state_native() -> Option<super::NativeQuickSwitchState> {
        None
    }

    pub fn list_sleep_assertions_native() -> Option<Vec<super::NativeSleepAssertion>> {
        None
    }

    pub fn is_display_asleep_or_locked() -> bool {
        false
    }

    pub fn release_heap_pressure() {}
}

pub use native::{
    audio_mixer_supported, cleanup_audio_taps, get_input_mute_native, get_native_audio_volume,
    is_any_camera_active_native, is_any_mic_active_native, is_display_asleep_or_locked,
    list_audio_devices, list_audio_processes, list_bluetooth_devices_native,
    list_sleep_assertions_native, list_tunnel_process_args_native, list_uid_processes_native,
    post_user_notification, read_native_apfs_space, read_native_thermal_pressure, read_native_wifi,
    read_now_playing_mediaremote, read_proc_rusage, read_quick_switch_state_native,
    rebind_audio_taps_to_default_output, register_global_hotkey, register_mic_mute_hotkey,
    release_heap_pressure, sample_apple_silicon_metrics, set_app_audio_volume,
    set_default_audio_device, set_input_mute_native, set_native_audio_volume,
};
