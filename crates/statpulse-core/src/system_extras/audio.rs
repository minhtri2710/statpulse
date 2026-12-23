use super::{cmd_stdout, cmd_stdout_within, parse_ps_rows, PsRow, SwrCache};
use crate::proc_info::canonical_process_name;
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioDeviceItem {
    pub id: u32,
    pub name: String,
    pub is_input: bool,
    pub is_output: bool,
    pub is_default_output: bool,
    pub is_default_input: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NowPlayingItem {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AppAudioItem {
    pub pid: u32,
    pub object_id: u32,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioSnapshot {
    pub output_volume: u8,
    pub input_volume: u8,
    pub output_muted: bool,
    #[serde(default)]
    pub input_muted: bool,
    pub mic_in_use_by: Option<String>,
    #[serde(default)]
    pub camera_in_use: bool,
    #[serde(default)]
    pub now_playing: Option<NowPlayingItem>,
    #[serde(default)]
    pub output_devices: Vec<AudioDeviceItem>,
    #[serde(default)]
    pub input_devices: Vec<AudioDeviceItem>,
    #[serde(default)]
    pub app_sessions: Vec<AppAudioItem>,
    #[serde(default)]
    pub mixer_supported: bool,
}

static AUDIO_VOLUME_CACHE: SwrCache<Option<(u8, u8, bool, bool)>> = SwrCache::new();

static AUDIO_DEVICES_CACHE: SwrCache<(Vec<AudioDeviceItem>, Vec<AudioDeviceItem>)> =
    SwrCache::new();

static AV_PRIVACY_CACHE: SwrCache<(Option<String>, bool)> = SwrCache::new();

static NOW_PLAYING_CACHE: SwrCache<Option<NowPlayingItem>> = SwrCache::new();

static AUDIO_MIXER_CACHE: SwrCache<Vec<AppAudioItem>> = SwrCache::new();

pub(super) fn clear_expanded_caches() {
    AUDIO_DEVICES_CACHE.clear();
    AUDIO_MIXER_CACHE.clear();
    NOW_PLAYING_CACHE.clear();
}

static SAVED_INPUT_GAIN: Mutex<u8> = Mutex::new(75);
static DUCKED_APP_VOLUMES: Mutex<Vec<(u32, u32, f32)>> = Mutex::new(Vec::new());

pub fn parse_osascript_volume(raw: &str) -> (u8, u8, bool) {
    let mut out_vol = 50_u8;
    let mut in_vol = 50_u8;
    let mut muted = false;

    for part in raw.split(',') {
        let trimmed = part.trim();
        if let Some(v) = trimmed.strip_prefix("output volume:") {
            out_vol = v.trim().parse::<u8>().unwrap_or(50).min(100);
        } else if let Some(v) = trimmed.strip_prefix("input volume:") {
            in_vol = v.trim().parse::<u8>().unwrap_or(50).min(100);
        } else if let Some(v) = trimmed.strip_prefix("output muted:") {
            muted = v.trim() == "true";
        }
    }
    (out_vol, in_vol, muted)
}

fn detect_mic_user(ps_raw: &str, pmset_raw: &str) -> Option<String> {
    let mut in_mic_block = false;

    for line in pmset_raw.lines() {
        let trimmed = line.trim();
        if trimmed.contains("BuiltInMicrophoneDevice") || trimmed.contains("audio-in") {
            in_mic_block = true;
        }
        if in_mic_block {
            if let Some((_, after)) = trimmed.split_once("Created for PID:") {
                let digits: String = after
                    .trim()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(pid) = digits.parse::<u32>() {
                    let rows = parse_ps_rows(ps_raw);
                    if let Some(row) = rows.iter().find(|r| r.pid == pid) {
                        return Some(canonical_process_name(&row.comm));
                    }
                    return Some(format!("PID {pid}"));
                }
                in_mic_block = false;
            }
            if trimmed.starts_with("pid ") {
                in_mic_block = false;
            }
        }
    }

    None
}

fn detect_camera_in_use(ps_raw: &str, camera_ioreg_raw: &str) -> bool {
    if camera_ioreg_raw.contains("\"FrontCameraStreaming\" = Yes")
        || camera_ioreg_raw.contains("\"FrontCameraActive\" = Yes")
    {
        return true;
    }
    for row in parse_ps_rows(ps_raw) {
        let lower = row.comm.to_ascii_lowercase();
        if (lower.contains("vdcassistant")
            || lower.contains("applecameraassistant")
            || lower.contains("uvcassistant")
            || lower.contains("continuitycaptureagent"))
            && row.pcpu >= 0.5
        {
            return true;
        }
    }
    false
}

fn detect_mic_user_from_native(
    assertions: &[crate::macos_bridge::NativeSleepAssertion],
    resolve_pid: impl Fn(u32) -> Option<String>,
) -> Option<String> {
    for assertion in assertions {
        if assertion.is_audio_in {
            if let Some(owner_pid) = assertion.created_for_pid {
                if let Some(name) = resolve_pid(owner_pid) {
                    return Some(canonical_process_name(&name));
                }
                return Some(format!("PID {owner_pid}"));
            }
        }
    }
    None
}

fn collect_av_privacy() -> (Option<String>, bool) {
    AV_PRIVACY_CACHE.get_or_refresh(Duration::from_secs(10), || {
        let mic_native = crate::macos_bridge::is_any_mic_active_native();
        let cam_native = crate::macos_bridge::is_any_camera_active_native();
        if mic_native == Some(false) {
            if let Some(cam) = cam_native {
                return (None, cam);
            }
        }

        let need_mic = mic_native != Some(false);
        let native_assertions = if need_mic {
            crate::macos_bridge::list_sleep_assertions_native()
        } else {
            None
        };
        let need_pmset = need_mic && native_assertions.is_none();
        let need_ioreg = cam_native.is_none();
        let (pmset_raw, camera_raw) = if need_pmset || need_ioreg {
            std::thread::scope(|s| {
                let pmset = need_pmset.then(|| {
                    s.spawn(|| {
                        cmd_stdout("/usr/bin/pmset", &["-g", "assertions"]).unwrap_or_default()
                    })
                });
                let camera = need_ioreg.then(|| {
                    s.spawn(|| {
                        let h13 =
                            cmd_stdout("/usr/sbin/ioreg", &["-r", "-c", "AppleH13CamIn", "-w0"])
                                .unwrap_or_default();
                        if !h13.is_empty() {
                            h13
                        } else {
                            cmd_stdout("/usr/sbin/ioreg", &["-r", "-c", "AppleH16CamIn", "-w0"])
                                .unwrap_or_default()
                        }
                    })
                });
                (
                    pmset.and_then(|h| h.join().ok()).unwrap_or_default(),
                    camera.and_then(|h| h.join().ok()).unwrap_or_default(),
                )
            })
        } else {
            (String::new(), String::new())
        };
        let ps = if need_ioreg || (need_pmset && pmset_raw.contains("Created for PID:")) {
            crate::proc_info::fresh_shared_ps_snapshot()
                .or_else(|| crate::proc_info::user_ps_snapshot_native().map(std::sync::Arc::new))
                .or_else(crate::proc_info::shared_ps_snapshot)
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let mic = if !need_mic {
            None
        } else if let Some(ref native) = native_assertions {
            detect_mic_user_from_native(native, |pid| {
                #[cfg(target_os = "macos")]
                {
                    crate::proc_info::pid_short_name(pid)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = pid;
                    None
                }
            })
        } else {
            detect_mic_user(&ps, &pmset_raw)
        };
        let cam = cam_native.unwrap_or_else(|| detect_camera_in_use(&ps, &camera_raw));
        (mic, cam)
    })
}

fn read_audio_volume_uncached() -> (u8, u8, bool, bool) {
    let (out_v, in_v, out_muted) =
        if let Some(native) = crate::macos_bridge::get_native_audio_volume() {
            native
        } else {
            let vol_raw = cmd_stdout("/usr/bin/osascript", &["-e", "get volume settings"])
                .unwrap_or_default();
            parse_osascript_volume(&vol_raw)
        };
    let in_muted = crate::macos_bridge::get_input_mute_native().unwrap_or(in_v == 0);
    (out_v, in_v, out_muted, in_muted)
}

fn read_audio_devices_uncached() -> (Vec<AudioDeviceItem>, Vec<AudioDeviceItem>) {
    let all = crate::macos_bridge::list_audio_devices();
    let mut outputs = Vec::new();
    let mut inputs = Vec::new();
    for dev in all {
        let item = AudioDeviceItem {
            id: dev.id,
            name: dev.name,
            is_input: dev.is_input,
            is_output: dev.is_output,
            is_default_output: dev.is_default_output,
            is_default_input: dev.is_default_input,
        };
        if item.is_output {
            outputs.push(item.clone());
        }
        if item.is_input {
            inputs.push(item);
        }
    }
    (outputs, inputs)
}

pub fn parse_now_playing_line(raw: &str, app_name: &str) -> Option<NowPlayingItem> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('\t').collect();
    if parts.len() < 2 {
        return None;
    }
    let playing = parts[0].trim().eq_ignore_ascii_case("playing");
    let title = parts[1].trim().to_string();
    if title.is_empty() {
        return None;
    }
    let artist = parts.get(2).map(|s| s.trim()).unwrap_or("").to_string();
    Some(NowPlayingItem {
        app: app_name.to_string(),
        title,
        artist,
        playing,
    })
}

fn running_media_apps_from_rows(rows: &[PsRow]) -> (bool, bool) {
    let mut spotify = false;
    let mut music = false;
    for row in rows {
        if row.comm.contains("Spotify.app/Contents/MacOS/Spotify") || row.comm == "Spotify" {
            spotify = true;
        } else if row.comm.contains("Music.app/Contents/MacOS/Music") || row.comm == "Music" {
            music = true;
        }
    }
    (spotify, music)
}

fn running_media_apps(ps_raw: &str) -> (bool, bool) {
    running_media_apps_from_rows(&parse_ps_rows(ps_raw))
}

fn query_now_playing_for_apps(spotify: bool, music: bool) -> Option<NowPlayingItem> {
    let mut best: Option<NowPlayingItem> = None;
    for (enabled, app_name) in [(spotify, "Spotify"), (music, "Music")] {
        if !enabled {
            continue;
        }
        let script = format!(
            "tell application \"{app_name}\" to if player state is playing or player state is paused then return (player state as string) & \"\\t\" & name of current track & \"\\t\" & artist of current track"
        );
        // Long enough for the user to answer the first Automation prompt.
        let limit = Duration::from_secs(150);
        if let Some(raw) = cmd_stdout_within("/usr/bin/osascript", &["-e", &script], limit) {
            if let Some(item) = parse_now_playing_line(&raw, app_name) {
                if item.playing {
                    return Some(item);
                }
                if best.is_none() {
                    best = Some(item);
                }
            }
        }
    }
    best
}

fn collect_now_playing_from_rows(rows: &[PsRow]) -> Option<NowPlayingItem> {
    let (spotify, music) = running_media_apps_from_rows(rows);
    NOW_PLAYING_CACHE.get_or_refresh(Duration::from_secs(4), move || {
        if let Some(native) = crate::macos_bridge::read_now_playing_mediaremote() {
            return Some(NowPlayingItem {
                app: native.app,
                title: native.title,
                artist: native.artist,
                playing: native.playing,
            });
        }
        if !spotify && !music {
            return None;
        }
        query_now_playing_for_apps(spotify, music)
    })
}

pub fn control_media_playback(action: &str) -> Result<Option<NowPlayingItem>, String> {
    let cmd_verb = match action {
        "play_pause" => "playpause",
        "next" => "next track",
        "previous" => "previous track",
        _ => return Err(format!("Unsupported media action: {action}")),
    };
    let ps_raw =
        cmd_stdout("/bin/ps", &["-axo", "pid=,ppid=,etime=,pcpu=,rss=,comm="]).unwrap_or_default();
    let (spotify, music) = running_media_apps(&ps_raw);
    let target = if spotify {
        Some("Spotify")
    } else if music {
        Some("Music")
    } else {
        None
    };
    let Some(app_name) = target else {
        return Err("No active Spotify or Music player found.".into());
    };
    let script = format!("tell application \"{app_name}\" to {cmd_verb}");
    let status = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .status()
        .map_err(|e| format!("Failed to control {app_name}: {e}"))?;
    if !status.success() {
        return Err(format!("{app_name} media control failed."));
    }
    let fresh = query_now_playing_for_apps(spotify, music);
    NOW_PLAYING_CACHE.store(fresh.clone());
    super::EXTRAS_CACHE.invalidate();
    Ok(fresh)
}

fn read_app_audio_sessions_uncached() -> Vec<AppAudioItem> {
    if !crate::macos_bridge::audio_mixer_supported() {
        return Vec::new();
    }
    // Taps are bound to the default output at creation; this also follows
    // device changes made outside the app (AirPods, Control Center).
    crate::macos_bridge::rebind_audio_taps_to_default_output();
    crate::macos_bridge::list_audio_processes()
        .into_iter()
        .map(|p| AppAudioItem {
            pid: p.pid,
            object_id: p.object_id,
            name: p.name,
            volume: p.volume,
            muted: p.muted,
        })
        .collect()
}

pub(super) fn collect_audio_snapshot_scoped(
    rows: &[PsRow],
    deep: bool,
    prior: Option<&AudioSnapshot>,
) -> AudioSnapshot {
    let (output_volume, input_volume, output_muted, input_muted) = AUDIO_VOLUME_CACHE
        .get_or_refresh(
            Duration::from_secs(3),
            || Some(read_audio_volume_uncached()),
        )
        .unwrap_or((50, 50, false, false));

    let (output_devices, input_devices) = if deep {
        AUDIO_DEVICES_CACHE.get_or_refresh(Duration::from_secs(3), read_audio_devices_uncached)
    } else if let Some(p) = prior {
        (p.output_devices.clone(), p.input_devices.clone())
    } else {
        (Vec::new(), Vec::new())
    };
    let (mic_in_use_by, camera_in_use) = collect_av_privacy();
    let now_playing = collect_now_playing_from_rows(rows);
    let (mixer_supported, app_sessions) = if deep {
        let supported = crate::macos_bridge::audio_mixer_supported();
        let sessions = if supported {
            AUDIO_MIXER_CACHE
                .get_or_refresh(Duration::from_secs(5), read_app_audio_sessions_uncached)
        } else {
            Vec::new()
        };
        (supported, sessions)
    } else if let Some(p) = prior {
        (p.mixer_supported, p.app_sessions.clone())
    } else {
        (false, Vec::new())
    };
    AudioSnapshot {
        output_volume,
        input_volume,
        output_muted,
        input_muted,
        mic_in_use_by,
        camera_in_use,
        now_playing,
        output_devices,
        input_devices,
        app_sessions,
        mixer_supported,
    }
}

pub fn is_camera_or_mic_active() -> bool {
    let (mic, cam) = collect_av_privacy();
    cam || mic.is_some()
}

pub fn set_app_audio_volume(
    pid: u32,
    object_id: u32,
    volume: f32,
    muted: bool,
) -> Result<AudioSnapshot, String> {
    if !crate::macos_bridge::audio_mixer_supported() {
        return Err("Per-app audio mixer requires macOS 14.2 or later.".into());
    }
    let clamped = volume.clamp(0.0, 1.0);
    if !crate::macos_bridge::set_app_audio_volume(pid, object_id, clamped, muted) {
        return Err(format!("Failed to update audio volume for PID {pid}."));
    }
    let sessions = read_app_audio_sessions_uncached();
    AUDIO_MIXER_CACHE.store(sessions);
    Ok(finish_audio_mutation(read_audio_volume_uncached(), None))
}

fn is_duckable_media_app(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "spotify",
        "music",
        "vlc",
        "iina",
        "quicktime",
        "tidal",
        "podcast",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn sync_auto_ducking(enabled: bool) {
    if !crate::macos_bridge::audio_mixer_supported() {
        return;
    }
    let should_duck = enabled && is_camera_or_mic_active();
    if should_duck {
        let mut ducked = DUCKED_APP_VOLUMES.lock().unwrap_or_else(|e| e.into_inner());
        let sessions = AUDIO_MIXER_CACHE
            .get_or_refresh(Duration::from_secs(3), read_app_audio_sessions_uncached);
        for app in sessions {
            if !app.muted
                && app.volume > 0.25
                && is_duckable_media_app(&app.name)
                && !ducked.iter().any(|(pid, _, _)| *pid == app.pid)
            {
                let prior = app.volume;
                if crate::macos_bridge::set_app_audio_volume(app.pid, app.object_id, 0.20, false) {
                    ducked.push((app.pid, app.object_id, prior));
                }
            }
        }
    } else {
        let to_restore: Vec<(u32, u32, f32)> = {
            let mut ducked = DUCKED_APP_VOLUMES.lock().unwrap_or_else(|e| e.into_inner());
            if ducked.is_empty() {
                return;
            }
            ducked.drain(..).collect()
        };
        for (pid, object_id, prior) in to_restore {
            let _ = crate::macos_bridge::set_app_audio_volume(pid, object_id, prior, false);
        }
        AUDIO_MIXER_CACHE.invalidate();
    }
}

fn finish_audio_mutation(
    fresh_vol: (u8, u8, bool, bool),
    devices_override: Option<(Vec<AudioDeviceItem>, Vec<AudioDeviceItem>)>,
) -> AudioSnapshot {
    AUDIO_VOLUME_CACHE.store(Some(fresh_vol));
    super::EXTRAS_CACHE.invalidate();
    let (output_devices, input_devices) = match devices_override {
        Some(devs) => devs,
        None => AUDIO_DEVICES_CACHE.peek(),
    };
    let (mic_in_use_by, camera_in_use) = AV_PRIVACY_CACHE.peek();
    let now_playing = NOW_PLAYING_CACHE.peek();
    let mixer_supported = crate::macos_bridge::audio_mixer_supported();
    let app_sessions = if mixer_supported {
        AUDIO_MIXER_CACHE.peek()
    } else {
        Vec::new()
    };
    AudioSnapshot {
        output_volume: fresh_vol.0,
        input_volume: fresh_vol.1,
        output_muted: fresh_vol.2,
        input_muted: fresh_vol.3,
        mic_in_use_by,
        camera_in_use,
        now_playing,
        output_devices,
        input_devices,
        app_sessions,
        mixer_supported,
    }
}

pub fn set_audio_volume(
    output_volume: Option<u8>,
    input_volume: Option<u8>,
    muted: Option<bool>,
) -> Result<AudioSnapshot, String> {
    if !crate::macos_bridge::set_native_audio_volume(output_volume, input_volume, muted) {
        let mut cmds = Vec::new();
        if let Some(out) = output_volume {
            cmds.push(format!("set volume output volume {}", out.min(100)));
        }
        if let Some(inp) = input_volume {
            cmds.push(format!("set volume input volume {}", inp.min(100)));
        }
        if let Some(m) = muted {
            cmds.push(format!(
                "set volume output muted {}",
                if m { "true" } else { "false" }
            ));
        }
        if !cmds.is_empty() {
            let script = cmds.join("\n");
            let status = Command::new("/usr/bin/osascript")
                .args(["-e", &script])
                .status()
                .map_err(|e| format!("Failed to update volume: {e}"))?;
            if !status.success() {
                return Err("osascript volume update failed".into());
            }
        }
    }
    Ok(finish_audio_mutation(read_audio_volume_uncached(), None))
}

pub fn set_audio_device(device_id: u32, kind: &str) -> Result<AudioSnapshot, String> {
    let is_input = match kind {
        "input" => true,
        "output" => false,
        _ => return Err("Audio device kind must be 'output' or 'input'".into()),
    };
    if !crate::macos_bridge::set_default_audio_device(device_id, is_input) {
        return Err(format!("Failed to switch default {kind} audio device"));
    }
    if !is_input {
        crate::macos_bridge::rebind_audio_taps_to_default_output();
    }
    let devices = read_audio_devices_uncached();
    AUDIO_DEVICES_CACHE.store(devices.clone());
    Ok(finish_audio_mutation(
        read_audio_volume_uncached(),
        Some(devices),
    ))
}

pub fn toggle_mic_mute() -> Result<AudioSnapshot, String> {
    let (_, cur_in_vol, _, cur_in_muted) = read_audio_volume_uncached();
    let target_muted = !cur_in_muted;
    if !crate::macos_bridge::set_input_mute_native(target_muted) {
        if target_muted {
            if cur_in_vol > 0 {
                if let Ok(mut g) = SAVED_INPUT_GAIN.lock() {
                    *g = cur_in_vol;
                }
            }
            return set_audio_volume(None, Some(0), None);
        } else {
            let restore = SAVED_INPUT_GAIN.lock().map(|g| (*g).max(20)).unwrap_or(75);
            return set_audio_volume(None, Some(restore), None);
        }
    }
    Ok(finish_audio_mutation(read_audio_volume_uncached(), None))
}

pub fn list_audio_devices() -> (Vec<AudioDeviceItem>, Vec<AudioDeviceItem>) {
    read_audio_devices_uncached()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osascript_volume() {
        assert_eq!(
            parse_osascript_volume(
                "output volume:85, input volume:60, alert volume:52, output muted:false"
            ),
            (85, 60, false)
        );
    }

    #[test]
    fn parses_now_playing_tab_line() {
        let item = parse_now_playing_line("playing\tMidnight City\tM83\n", "Spotify").unwrap();
        assert!(item.playing);
        assert_eq!(item.app, "Spotify");
        assert_eq!(item.title, "Midnight City");
        assert_eq!(item.artist, "M83");
    }

    #[test]
    fn detects_mic_user_from_native_assertions() {
        let assertions = vec![crate::macos_bridge::NativeSleepAssertion {
            pid: 800,
            created_for_pid: Some(1367),
            is_audio_in: true,
            process_name: "coreaudiod".into(),
            assertion_type: "PreventUserIdleSystemSleep".into(),
            reason: "com.apple.audio.AudioTap".into(),
        }];
        assert_eq!(
            detect_mic_user_from_native(&assertions, |_| Some("Zoom".into())),
            Some("Zoom".into())
        );
        assert_eq!(
            detect_mic_user_from_native(&assertions, |_| None),
            Some("PID 1367".into())
        );
    }
}
