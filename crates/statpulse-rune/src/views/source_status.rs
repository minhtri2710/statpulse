use super::{DETAIL_SIZE, LABEL_SIZE, SPACE_MD, action_chip, text_style};
use crate::{runtime::LiveData, shell::AppState, theme::LookPalette};
use rune::{El, col, row, text};
use statpulse_core::{clock, hardware_telemetry::contract::Availability};

type RecoveryAction = (&'static str, fn(&mut AppState));

pub(super) enum Status {
    Waiting,
    Absent(&'static str),
    Unavailable(String),
    Offline,
    Stale(u64),
    HelperNeeded,
}

impl Status {
    pub(super) fn telemetry<T>(
        data: &LiveData,
        value: impl FnOnce(
            &statpulse_core::hardware_telemetry::contract::HardwareTelemetrySnapshot,
        ) -> &Availability<T>,
        absent: &'static str,
    ) -> Option<Self> {
        let Some(snapshot) = data.telemetry.as_ref() else {
            return Some(Self::Waiting);
        };
        match value(snapshot) {
            Availability::Available { .. } => {
                stale(snapshot.captured_at_unix_ms, clock::now_unix_ms(), 10_000)
            }
            Availability::NotPresent => Some(Self::Absent(absent)),
            Availability::Unavailable { reason } => Some(Self::Unavailable(reason.clone())),
        }
    }

    pub(super) fn sampled(sample: Option<Result<u64, ()>>, reason: &str) -> Option<Self> {
        Self::sampled_with_max_age(sample, reason, 15_000)
    }

    pub(super) fn sampled_with_max_age(
        sample: Option<Result<u64, ()>>,
        reason: &str,
        max_age_ms: u64,
    ) -> Option<Self> {
        match sample {
            None => Some(Self::Waiting),
            Some(Err(())) => Some(Self::Unavailable(reason.into())),
            Some(Ok(at)) => stale(at, clock::now_unix_ms(), max_age_ms),
        }
    }

    pub(super) fn render(self, key: &str, palette: &LookPalette) -> El {
        let (label, reason, action): (&str, String, Option<RecoveryAction>) = match self {
            Self::Waiting => ("Waiting", "Waiting for the first reading.".into(), None),
            Self::Absent(reason) => ("Not detected", reason.into(), None),
            Self::Unavailable(reason) => (
                "Unavailable",
                reason,
                Some(("Refresh", AppState::trigger_refresh)),
            ),
            Self::Offline => (
                "No IPv4 address",
                "Check the connection in System Settings → Network.".into(),
                None,
            ),
            Self::Stale(age) => (
                "Stale",
                format!("Last updated {age}s ago. Showing the last reading."),
                Some(("Refresh", AppState::trigger_refresh)),
            ),
            Self::HelperNeeded => (
                "Helper required",
                "Fan controls need the helper from the packaged StatPulse app.".into(),
                Some(("Install Helper", AppState::install_fan_actuation_helper)),
            ),
        };
        let mut header = row()
            .w_full()
            .justify_between()
            .center_y()
            .gap(SPACE_MD)
            .child(
                text(label)
                    .key(format!("{key}-badge"))
                    .padding(4.0)
                    .radius(5.0)
                    .fill(palette.surface)
                    .font(text_style(LABEL_SIZE, 700.0, palette))
                    .color(palette.text),
            );
        if let Some((title, run)) = action {
            header = header.child(action_chip(
                format!("{key}-action"),
                title,
                false,
                None,
                palette,
                run,
            ));
        }
        col()
            .key(key.to_owned())
            .w_full()
            .gap(4.0)
            .child(header)
            .child(
                text(reason)
                    .key(format!("{key}-reason"))
                    .wrap()
                    .font(text_style(DETAIL_SIZE, 400.0, palette))
                    .color(palette.text_secondary),
            )
    }
}

fn stale(at: u64, now: u64, limit: u64) -> Option<Status> {
    let age = now.saturating_sub(at);
    (age >= limit).then_some(Status::Stale(age / 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_requires_the_full_freshness_window() {
        assert!(stale(8000, 17999, 10000).is_none());
        assert!(matches!(stale(8000, 18000, 10000), Some(Status::Stale(10))));
        assert!(stale(8000, 0, 10000).is_none());
    }
}
