use crate::runtime::StatPulseRuntime;
use statpulse_core::application_preferences::contract::ApplicationPreferences;
use statpulse_core::macos_bridge::{register_global_hotkey, register_mic_mute_hotkey};
use std::sync::{Arc, Mutex, Weak};

static RUNTIME: Mutex<Weak<StatPulseRuntime>> = Mutex::new(Weak::new());

pub fn attach(runtime: &Arc<StatPulseRuntime>, prefs: &ApplicationPreferences) {
    *RUNTIME.lock().unwrap() = Arc::downgrade(runtime);
    apply(prefs);
}

pub fn apply(prefs: &ApplicationPreferences) {
    clear();
    register_global_hotkey(prefs.effective_global_binding(), dashboard_pressed);
    register_mic_mute_hotkey(prefs.effective_mic_binding(), mic_pressed);
}

pub fn clear() {
    register_global_hotkey(None, dashboard_pressed);
    register_mic_mute_hotkey(None, mic_pressed);
}

pub fn changed(previous: &ApplicationPreferences, next: &ApplicationPreferences) -> bool {
    previous.effective_global_binding() != next.effective_global_binding()
        || previous.effective_mic_binding() != next.effective_mic_binding()
}

extern "C" fn dashboard_pressed() {
    let runtime = RUNTIME.lock().unwrap().upgrade();
    if let Some(runtime) = runtime {
        runtime.toggle_dashboard_shortcut();
    }
}

extern "C" fn mic_pressed() {
    let runtime = RUNTIME.lock().unwrap().upgrade();
    if let Some(runtime) = runtime {
        std::thread::spawn(move || runtime.toggle_mic_mute());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use statpulse_core::application_preferences::contract::GlobalShortcutPreset;

    #[test]
    fn rebinds_only_when_either_effective_shortcut_changes() {
        let previous = ApplicationPreferences::default();
        let mut next = previous.clone();
        next.telemetry_interval_ms += 100;
        assert!(!changed(&previous, &next));
        next.global_shortcut = GlobalShortcutPreset::Disabled;
        assert!(changed(&previous, &next));
        next.global_shortcut = previous.global_shortcut;
        next.mic_mute_shortcut = !previous.mic_mute_shortcut;
        assert!(changed(&previous, &next));
    }
}
