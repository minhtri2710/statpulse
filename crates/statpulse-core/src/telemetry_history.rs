use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

const LIVE_WINDOW_MS: u64 = 120_000;
const LIVE_MAX_SAMPLES: usize = 180;
const BUCKET_1H_MS: u64 = 15_000;
const BUCKET_1H_RETENTION_MS: u64 = 3_600_000;
const BUCKET_24H_MS: u64 = 300_000;
const BUCKET_24H_RETENTION_MS: u64 = 86_400_000;
const BUCKET_7D_MS: u64 = 1_800_000;
const BUCKET_7D_RETENTION_MS: u64 = 7 * 86_400_000;
const MAX_RECORDED_SESSIONS: usize = 10;
const MAX_ACTIVE_RECORDING_SAMPLES: usize = 36_000;
const PERSIST_EVERY_SAMPLES: u64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistorySample {
    pub ts_ms: u64,
    pub temp: f64,
    pub cpu: f64,
    pub mem_pct: f64,
    pub fan_rpm: f64,
    pub sys_power: f64,
    pub gpu_pct: f64,
    pub net_down_kbps: Option<f64>,
    pub net_up_kbps: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordedSessionSummary {
    pub id: String,
    pub label: String,
    pub started_at_ms: u64,
    pub ended_at_ms: u64,
    pub duration_secs: u64,
    pub sample_count: usize,
    pub avg_temp: f64,
    pub peak_temp: f64,
    pub avg_cpu: f64,
    pub avg_power_w: f64,
    pub avg_fan_rpm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionComparison {
    pub current: RecordedSessionSummary,
    pub baseline: RecordedSessionSummary,
    pub delta_avg_temp: f64,
    pub delta_peak_temp: f64,
    pub delta_avg_cpu: f64,
    pub delta_avg_power_w: f64,
    pub delta_avg_fan_rpm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelemetryHistoryPayload {
    pub window: String,
    pub samples: Vec<HistorySample>,
    pub recording_active: bool,
    pub active_recording_started_ms: Option<u64>,
    pub active_recording_samples: usize,
    pub recent_sessions: Vec<RecordedSessionSummary>,
    pub comparison: Option<SessionComparison>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedTelemetryHistory {
    #[serde(default)]
    buckets_1h: Vec<PersistedSample>,
    #[serde(default)]
    buckets_24h: Vec<PersistedSample>,
    #[serde(default)]
    buckets_7d: Vec<PersistedSample>,
    #[serde(default)]
    recent_sessions: Vec<RecordedSessionSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedSample {
    ts_ms: u64,
    temp: f64,
    cpu: f64,
    mem_pct: f64,
    fan_rpm: f64,
    sys_power: f64,
    gpu_pct: f64,
    // Older builds require numeric rates. Accept null from builds before the flags were added.
    #[serde(serialize_with = "serialize_numeric_rate")]
    net_down_kbps: Option<f64>,
    #[serde(serialize_with = "serialize_numeric_rate")]
    net_up_kbps: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    net_down_missing: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    net_up_missing: bool,
}

fn serialize_numeric_rate<S: serde::Serializer>(
    rate: &Option<f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_f64(rate.unwrap_or_default())
}

impl From<&HistorySample> for PersistedSample {
    fn from(sample: &HistorySample) -> Self {
        Self {
            ts_ms: sample.ts_ms,
            temp: sample.temp,
            cpu: sample.cpu,
            mem_pct: sample.mem_pct,
            fan_rpm: sample.fan_rpm,
            sys_power: sample.sys_power,
            gpu_pct: sample.gpu_pct,
            net_down_kbps: sample.net_down_kbps,
            net_up_kbps: sample.net_up_kbps,
            net_down_missing: sample.net_down_kbps.is_none(),
            net_up_missing: sample.net_up_kbps.is_none(),
        }
    }
}

impl From<PersistedSample> for HistorySample {
    fn from(sample: PersistedSample) -> Self {
        Self {
            ts_ms: sample.ts_ms,
            temp: sample.temp,
            cpu: sample.cpu,
            mem_pct: sample.mem_pct,
            fan_rpm: sample.fan_rpm,
            sys_power: sample.sys_power,
            gpu_pct: sample.gpu_pct,
            net_down_kbps: if sample.net_down_missing {
                None
            } else {
                sample.net_down_kbps
            },
            net_up_kbps: if sample.net_up_missing {
                None
            } else {
                sample.net_up_kbps
            },
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveRecording {
    label: String,
    started_at_ms: u64,
    samples: VecDeque<HistorySample>,
}

#[derive(Debug, Default)]
struct HistoryInner {
    live_2m: VecDeque<HistorySample>,
    buckets_1h: VecDeque<HistorySample>,
    buckets_24h: VecDeque<HistorySample>,
    buckets_7d: VecDeque<HistorySample>,
    active_recording: Option<ActiveRecording>,
    last_session_samples: Vec<HistorySample>,
    recent_sessions: Vec<RecordedSessionSummary>,
    samples_since_persist: u64,
    snapshot_seq: u64,
}

#[derive(Debug)]
struct HistoryFile {
    path: PathBuf,
    // Set when a file exists at `path` that could not be loaded.
    preserve_existing: bool,
    written_seq: u64,
}

impl HistoryFile {
    // Snapshots can reach the disk out of order; an older one is dropped.
    fn write(&mut self, seq: u64, data: &PersistedTelemetryHistory) -> Result<(), String> {
        if seq <= self.written_seq {
            return Ok(());
        }
        if self.preserve_existing {
            let backup = self
                .path
                .with_extension(format!("json.unreadable-{}", now_ms()));
            match std::fs::rename(&self.path, backup) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "unreadable history could not be set aside: {error}"
                    ));
                }
                _ => self.preserve_existing = false,
            }
        }
        write_persisted_atomic(&self.path, data)?;
        self.written_seq = seq;
        Ok(())
    }
}

pub struct TelemetryHistoryStore {
    file: Option<Arc<Mutex<HistoryFile>>>,
    periodic_write: Mutex<Option<JoinHandle<()>>>,
    inner: Mutex<HistoryInner>,
}

impl Drop for TelemetryHistoryStore {
    fn drop(&mut self) {
        let pending = self
            .periodic_write
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(write) = pending.take() {
            let _ = write.join();
        }
    }
}

impl Default for TelemetryHistoryStore {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TelemetryHistoryStore {
    pub fn new(persist_path: Option<PathBuf>) -> Self {
        let mut inner = HistoryInner::default();
        let mut preserve_existing = false;
        if let Some(ref path) = persist_path {
            let loaded = std::fs::read(path).and_then(|raw| {
                serde_json::from_slice::<PersistedTelemetryHistory>(&raw)
                    .map_err(std::io::Error::from)
            });
            match loaded {
                Err(error) => preserve_existing = error.kind() != std::io::ErrorKind::NotFound,
                Ok(persisted) => {
                    let now = now_ms();
                    inner.buckets_1h = persisted
                        .buckets_1h
                        .into_iter()
                        .filter(|s| now.saturating_sub(s.ts_ms) <= BUCKET_1H_RETENTION_MS)
                        .map(HistorySample::from)
                        .collect();
                    inner.buckets_24h = persisted
                        .buckets_24h
                        .into_iter()
                        .filter(|s| now.saturating_sub(s.ts_ms) <= BUCKET_24H_RETENTION_MS)
                        .map(HistorySample::from)
                        .collect();
                    inner.buckets_7d = persisted
                        .buckets_7d
                        .into_iter()
                        .filter(|s| now.saturating_sub(s.ts_ms) <= BUCKET_7D_RETENTION_MS)
                        .map(HistorySample::from)
                        .collect();
                    inner.recent_sessions = persisted
                        .recent_sessions
                        .into_iter()
                        .take(MAX_RECORDED_SESSIONS)
                        .collect();
                }
            }
        }
        let file = persist_path.map(|path| {
            Arc::new(Mutex::new(HistoryFile {
                path,
                preserve_existing,
                written_seq: 0,
            }))
        });
        Self {
            file,
            periodic_write: Mutex::new(None),
            inner: Mutex::new(inner),
        }
    }

    pub fn record_sample(&self, sample: HistorySample) {
        let maybe_snapshot = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            push_live_sample(&mut guard.live_2m, sample.clone());
            push_bucketed_sample(
                &mut guard.buckets_1h,
                &sample,
                BUCKET_1H_MS,
                BUCKET_1H_RETENTION_MS,
            );
            push_bucketed_sample(
                &mut guard.buckets_24h,
                &sample,
                BUCKET_24H_MS,
                BUCKET_24H_RETENTION_MS,
            );
            push_bucketed_sample(
                &mut guard.buckets_7d,
                &sample,
                BUCKET_7D_MS,
                BUCKET_7D_RETENTION_MS,
            );

            if let Some(ref mut rec) = guard.active_recording {
                if rec.samples.len() >= MAX_ACTIVE_RECORDING_SAMPLES {
                    rec.samples.pop_front();
                }
                rec.samples.push_back(sample);
            }

            guard.samples_since_persist += 1;
            if guard.samples_since_persist >= PERSIST_EVERY_SAMPLES {
                guard.samples_since_persist = 0;
                Some(take_snapshot(&mut guard))
            } else {
                None
            }
        };

        // Serialization and fsync stay off the telemetry tick.
        if let (Some(file), Some((seq, data))) = (&self.file, maybe_snapshot) {
            let file = Arc::clone(file);
            let write = std::thread::Builder::new()
                .name("history-write".into())
                .spawn(move || {
                    let mut file = file.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = file.write(seq, &data);
                });
            if let Ok(write) = write {
                *self
                    .periodic_write
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(write);
            }
        }
    }

    fn persist(&self, seq: u64, data: &PersistedTelemetryHistory) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        file.lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(seq, data)
    }

    pub fn get_payload(&self, window: &str) -> TelemetryHistoryPayload {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        build_payload(&guard, window)
    }

    pub fn toggle_recording(&self, start: bool, label: Option<String>) -> TelemetryHistoryPayload {
        let mut persist_data = None;
        let payload = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let now = now_ms();
            if start {
                if guard.active_recording.is_none() {
                    let clean_label = label
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("Session {}", guard.recent_sessions.len() + 1));
                    guard.active_recording = Some(ActiveRecording {
                        label: clean_label,
                        started_at_ms: now,
                        samples: VecDeque::new(),
                    });
                }
            } else if let Some(rec) = guard.active_recording.take() {
                if !rec.samples.is_empty() {
                    let summary = summarize_recording(&rec);
                    guard.last_session_samples = rec.samples.into();
                    guard.recent_sessions.insert(0, summary);
                    guard.recent_sessions.truncate(MAX_RECORDED_SESSIONS);
                    guard.samples_since_persist = 0;
                    persist_data = Some(take_snapshot(&mut guard));
                }
            }
            build_payload(&guard, "2m")
        };

        if let Some((seq, data)) = persist_data {
            let _ = self.persist(seq, &data);
        }
        payload
    }

    pub fn export_history(&self, window: &str, format: &str) -> Result<String, String> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let samples = match window {
            "session" => {
                if let Some(ref rec) = guard.active_recording {
                    rec.samples.iter().cloned().collect()
                } else if !guard.last_session_samples.is_empty() {
                    guard.last_session_samples.clone()
                } else {
                    select_window_samples(&guard, "2m")
                }
            }
            other => select_window_samples(&guard, other),
        };

        match format.to_ascii_lowercase().as_str() {
            "csv" => Ok(format_csv(&samples)),
            "md" | "markdown" => Ok(format_markdown(window, &samples, &guard.recent_sessions)),
            other => Err(format!("Unsupported export format: {other}")),
        }
    }

    pub fn finish_recording_and_flush(&self) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (seq, mut data) = take_snapshot(&mut guard);
        let summary = guard
            .active_recording
            .as_ref()
            .filter(|recording| !recording.samples.is_empty())
            .map(summarize_recording);
        if let Some(summary) = &summary {
            data.recent_sessions.insert(0, summary.clone());
            data.recent_sessions.truncate(MAX_RECORDED_SESSIONS);
        }
        self.persist(seq, &data)?;
        if let Some(recording) = guard.active_recording.take().filter(|_| summary.is_some()) {
            guard.last_session_samples = recording.samples.into();
        }
        guard.recent_sessions = data.recent_sessions;
        guard.samples_since_persist = 0;
        Ok(())
    }
}

pub fn read_persisted_payload(persist_path: &Path, window: &str) -> TelemetryHistoryPayload {
    let store = TelemetryHistoryStore::new(Some(persist_path.to_path_buf()));
    store.get_payload(window)
}

fn push_live_sample(queue: &mut VecDeque<HistorySample>, sample: HistorySample) {
    let cutoff = sample.ts_ms.saturating_sub(LIVE_WINDOW_MS);
    while let Some(front) = queue.front() {
        if front.ts_ms < cutoff || queue.len() >= LIVE_MAX_SAMPLES {
            queue.pop_front();
        } else {
            break;
        }
    }
    queue.push_back(sample);
}

fn push_bucketed_sample(
    queue: &mut VecDeque<HistorySample>,
    sample: &HistorySample,
    bucket_ms: u64,
    retention_ms: u64,
) {
    let bucket_id = sample.ts_ms / bucket_ms;
    if let Some(back) = queue.back_mut() {
        if back.ts_ms / bucket_ms == bucket_id {
            // Peak-preserving merge so thermal and load spikes remain visible in long windows.
            back.ts_ms = sample.ts_ms;
            back.temp = back.temp.max(sample.temp);
            back.cpu = back.cpu.max(sample.cpu);
            back.mem_pct = back.mem_pct.max(sample.mem_pct);
            back.fan_rpm = back.fan_rpm.max(sample.fan_rpm);
            back.sys_power = back.sys_power.max(sample.sys_power);
            back.gpu_pct = back.gpu_pct.max(sample.gpu_pct);
            back.net_down_kbps = max_reading(back.net_down_kbps, sample.net_down_kbps);
            back.net_up_kbps = max_reading(back.net_up_kbps, sample.net_up_kbps);
            return;
        }
    }

    let cutoff = sample.ts_ms.saturating_sub(retention_ms);
    while let Some(front) = queue.front() {
        if front.ts_ms < cutoff {
            queue.pop_front();
        } else {
            break;
        }
    }
    queue.push_back(sample.clone());
}

fn select_window_samples(inner: &HistoryInner, window: &str) -> Vec<HistorySample> {
    match window {
        "1h" => inner.buckets_1h.iter().cloned().collect(),
        "24h" => inner.buckets_24h.iter().cloned().collect(),
        "7d" => inner.buckets_7d.iter().cloned().collect(),
        _ => inner.live_2m.iter().cloned().collect(),
    }
}

fn summarize_recording(rec: &ActiveRecording) -> RecordedSessionSummary {
    let count = rec.samples.len().max(1) as f64;
    let started_at_ms = rec
        .samples
        .front()
        .map(|s| s.ts_ms)
        .unwrap_or(rec.started_at_ms);
    let ended_at_ms = rec.samples.back().map(|s| s.ts_ms).unwrap_or(started_at_ms);
    let duration_secs = ended_at_ms.saturating_sub(started_at_ms) / 1000;
    let avg_temp = round1(rec.samples.iter().map(|s| s.temp).sum::<f64>() / count);
    let peak_temp = round1(rec.samples.iter().map(|s| s.temp).fold(0.0_f64, f64::max));
    let avg_cpu = round1(rec.samples.iter().map(|s| s.cpu).sum::<f64>() / count);
    let avg_power_w = round1(rec.samples.iter().map(|s| s.sys_power).sum::<f64>() / count);
    let avg_fan_rpm = (rec.samples.iter().map(|s| s.fan_rpm).sum::<f64>() / count).round();

    RecordedSessionSummary {
        id: format!("rec-{}", started_at_ms),
        label: rec.label.clone(),
        started_at_ms,
        ended_at_ms,
        duration_secs,
        sample_count: rec.samples.len(),
        avg_temp,
        peak_temp,
        avg_cpu,
        avg_power_w,
        avg_fan_rpm,
    }
}

fn build_comparison(sessions: &[RecordedSessionSummary]) -> Option<SessionComparison> {
    if sessions.len() < 2 {
        return None;
    }
    let current = sessions[0].clone();
    let baseline = sessions[1].clone();
    Some(SessionComparison {
        delta_avg_temp: round1(current.avg_temp - baseline.avg_temp),
        delta_peak_temp: round1(current.peak_temp - baseline.peak_temp),
        delta_avg_cpu: round1(current.avg_cpu - baseline.avg_cpu),
        delta_avg_power_w: round1(current.avg_power_w - baseline.avg_power_w),
        delta_avg_fan_rpm: (current.avg_fan_rpm - baseline.avg_fan_rpm).round(),
        current,
        baseline,
    })
}

fn build_payload(inner: &HistoryInner, window: &str) -> TelemetryHistoryPayload {
    let normalized = match window {
        "1h" | "24h" | "7d" => window,
        _ => "2m",
    };
    TelemetryHistoryPayload {
        window: normalized.to_string(),
        samples: select_window_samples(inner, normalized),
        recording_active: inner.active_recording.is_some(),
        active_recording_started_ms: inner.active_recording.as_ref().map(|r| r.started_at_ms),
        active_recording_samples: inner
            .active_recording
            .as_ref()
            .map(|r| r.samples.len())
            .unwrap_or(0),
        recent_sessions: inner.recent_sessions.clone(),
        comparison: build_comparison(&inner.recent_sessions),
    }
}

fn snapshot_persisted(inner: &HistoryInner) -> PersistedTelemetryHistory {
    PersistedTelemetryHistory {
        buckets_1h: inner.buckets_1h.iter().map(PersistedSample::from).collect(),
        buckets_24h: inner
            .buckets_24h
            .iter()
            .map(PersistedSample::from)
            .collect(),
        buckets_7d: inner.buckets_7d.iter().map(PersistedSample::from).collect(),
        recent_sessions: inner.recent_sessions.clone(),
    }
}

fn take_snapshot(inner: &mut HistoryInner) -> (u64, PersistedTelemetryHistory) {
    inner.snapshot_seq += 1;
    (inner.snapshot_seq, snapshot_persisted(inner))
}

fn write_persisted_atomic(path: &Path, data: &PersistedTelemetryHistory) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    let tmp_path = path.with_extension("json.tmp");
    {
        let mut file = std::fs::File::create(&tmp_path).map_err(|e| e.to_string())?;
        file.write_all(&json).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp_path, path).map_err(|e| e.to_string())
}

fn max_reading(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn format_csv(samples: &[HistorySample]) -> String {
    let mut out = String::from(
        "ts_ms,temp_c,cpu_pct,mem_pct,fan_rpm,sys_power_w,gpu_pct,net_down_kbps,net_up_kbps\n",
    );
    for s in samples {
        out.push_str(&format!(
            "{},{:.1},{:.1},{:.1},{:.0},{:.1},{:.1},{},{}\n",
            s.ts_ms,
            s.temp,
            s.cpu,
            s.mem_pct,
            s.fan_rpm,
            s.sys_power,
            s.gpu_pct,
            s.net_down_kbps
                .map(|v| format!("{v:.1}"))
                .unwrap_or_default(),
            s.net_up_kbps.map(|v| format!("{v:.1}")).unwrap_or_default()
        ));
    }
    out
}

fn format_markdown(
    window: &str,
    samples: &[HistorySample],
    sessions: &[RecordedSessionSummary],
) -> String {
    let count = samples.len().max(1) as f64;
    let avg_temp = samples.iter().map(|s| s.temp).sum::<f64>() / count;
    let peak_temp = samples.iter().map(|s| s.temp).fold(0.0_f64, f64::max);
    let avg_cpu = samples.iter().map(|s| s.cpu).sum::<f64>() / count;
    let avg_power = samples.iter().map(|s| s.sys_power).sum::<f64>() / count;
    let peak_fan = samples.iter().map(|s| s.fan_rpm).fold(0.0_f64, f64::max);

    let mut out = format!(
        "# StatPulse Telemetry Report ({window})\n\n\
        - Samples: {}\n\
        - Avg / Peak Temp: {:.1}°C / {:.1}°C\n\
        - Avg CPU: {:.1}%\n\
        - Avg Power: {:.1}W\n\
        - Peak Fan: {:.0} RPM\n",
        samples.len(),
        avg_temp,
        peak_temp,
        avg_cpu,
        avg_power,
        peak_fan
    );

    if let Some(cmp) = build_comparison(sessions) {
        out.push_str(&format!(
            "\n## Session Comparison ({} vs {})\n\n\
            | Metric | {} | {} | Delta |\n\
            | --- | ---: | ---: | ---: |\n\
            | Avg Temp | {:.1}°C | {:.1}°C | {:+.1}°C |\n\
            | Peak Temp | {:.1}°C | {:.1}°C | {:+.1}°C |\n\
            | Avg CPU | {:.1}% | {:.1}% | {:+.1}% |\n\
            | Avg Power | {:.1}W | {:.1}W | {:+.1}W |\n",
            cmp.current.label,
            cmp.baseline.label,
            cmp.current.label,
            cmp.baseline.label,
            cmp.current.avg_temp,
            cmp.baseline.avg_temp,
            cmp.delta_avg_temp,
            cmp.current.peak_temp,
            cmp.baseline.peak_temp,
            cmp.delta_peak_temp,
            cmp.current.avg_cpu,
            cmp.baseline.avg_cpu,
            cmp.delta_avg_cpu,
            cmp.current.avg_power_w,
            cmp.baseline.avg_power_w,
            cmp.delta_avg_power_w
        ));
    }

    out
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_sample(ts_ms: u64, temp: f64, cpu: f64) -> HistorySample {
        HistorySample {
            ts_ms,
            temp,
            cpu,
            mem_pct: 55.0,
            fan_rpm: 1800.0,
            sys_power: 22.5,
            gpu_pct: 30.0,
            net_down_kbps: Some(100.0),
            net_up_kbps: Some(20.0),
        }
    }

    #[test]
    fn peak_preserving_compaction_retains_spikes_in_long_windows() {
        let store = TelemetryHistoryStore::default();
        let base = 1_700_000_000_000_u64;
        store.record_sample(mk_sample(base + 1_000, 62.0, 20.0));
        store.record_sample(mk_sample(base + 3_000, 94.5, 88.0));
        store.record_sample(mk_sample(base + 5_000, 64.0, 22.0));

        let payload_1h = store.get_payload("1h");
        assert_eq!(payload_1h.samples.len(), 1);
        assert_eq!(payload_1h.samples[0].temp, 94.5);
        assert_eq!(payload_1h.samples[0].cpu, 88.0);
    }

    #[test]
    fn missing_network_readings_round_trip_and_do_not_replace_measured_zero() {
        let base = 1_700_000_000_000_u64;
        let mut missing = mk_sample(base + 1_000, 60.0, 20.0);
        missing.net_down_kbps = None;
        missing.net_up_kbps = None;
        let mut idle = missing.clone();
        idle.ts_ms += 1000;
        idle.net_down_kbps = Some(0.0);
        idle.net_up_kbps = Some(0.0);
        for reading in [&missing, &idle] {
            let json = serde_json::to_string(reading).unwrap();
            assert_eq!(
                serde_json::from_str::<HistorySample>(&json).unwrap(),
                *reading
            );
        }
        assert!(format_csv(&[missing.clone()]).ends_with(",,\n"));
        assert!(format_csv(&[idle.clone()]).ends_with(",0.0,0.0\n"));
        let store = TelemetryHistoryStore::default();
        store.record_sample(missing.clone());
        assert_eq!(store.get_payload("1h").samples[0].net_down_kbps, None);
        store.record_sample(idle);
        missing.ts_ms += 2000;
        store.record_sample(missing);
        assert_eq!(store.get_payload("1h").samples[0].net_down_kbps, Some(0.0));
    }

    #[test]
    fn persisted_network_gaps_are_compatible_with_numeric_history() {
        #[derive(Deserialize, Serialize)]
        struct LegacySample {
            ts_ms: u64,
            temp: f64,
            cpu: f64,
            mem_pct: f64,
            fan_rpm: f64,
            sys_power: f64,
            gpu_pct: f64,
            net_down_kbps: f64,
            net_up_kbps: f64,
        }

        #[derive(Deserialize)]
        struct LegacyHistory {
            buckets_1h: Vec<LegacySample>,
            buckets_24h: Vec<LegacySample>,
            buckets_7d: Vec<LegacySample>,
            recent_sessions: Vec<RecordedSessionSummary>,
        }

        let store = TelemetryHistoryStore::default();
        let mut sample = mk_sample(now_ms(), 60.0, 20.0);
        sample.net_down_kbps = None;
        sample.net_up_kbps = Some(0.0);
        store.toggle_recording(true, None);
        store.record_sample(sample.clone());
        store.toggle_recording(false, None);

        let snapshot = snapshot_persisted(&store.inner.lock().unwrap());
        let json = serde_json::to_value(snapshot).unwrap();
        let old: LegacyHistory = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(old.recent_sessions.len(), 1);
        for bucket in [&old.buckets_1h, &old.buckets_24h, &old.buckets_7d] {
            assert_eq!(bucket.len(), 1);
            assert_eq!(bucket[0].net_down_kbps, 0.0);
            assert_eq!(bucket[0].net_up_kbps, 0.0);
        }

        let decoded: PersistedTelemetryHistory = serde_json::from_value(json).unwrap();
        assert_eq!(HistorySample::from(decoded.buckets_1h[0].clone()), sample);
        let legacy_sample = serde_json::to_value(&old.buckets_1h[0]).unwrap();
        let decoded: PersistedSample = serde_json::from_value(legacy_sample).unwrap();
        assert_eq!(HistorySample::from(decoded).net_down_kbps, Some(0.0));

        let interim = serde_json::json!({
            "buckets_1h": [&sample],
            "buckets_24h": [&sample],
            "buckets_7d": [&sample],
            "recent_sessions": old.recent_sessions,
        });
        let error = serde_json::from_value::<LegacyHistory>(interim.clone())
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains("invalid type: null, expected f64"),
            "{error}"
        );
        let decoded: PersistedTelemetryHistory = serde_json::from_value(interim).unwrap();
        assert_eq!(HistorySample::from(decoded.buckets_1h[0].clone()), sample);
    }

    #[test]
    fn unreadable_history_is_set_aside_instead_of_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry-history.json");
        std::fs::write(&path, b"{truncated").unwrap();

        let store = TelemetryHistoryStore::new(Some(path.clone()));
        store.finish_recording_and_flush().unwrap();
        store.finish_recording_and_flush().unwrap();

        let kept: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|other| *other != path)
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read(&kept[0]).unwrap(), b"{truncated");
        serde_json::from_slice::<PersistedTelemetryHistory>(&std::fs::read(&path).unwrap())
            .unwrap();
    }

    #[test]
    fn history_written_by_the_released_version_loads() {
        let now = now_ms();
        let sample = format!(
            r#"{{"ts_ms":{now},"temp":61.5,"cpu":12.0,"mem_pct":55.0,"fan_rpm":1800.0,"sys_power":22.5,"gpu_pct":30.0,"net_down_kbps":0.0,"net_up_kbps":4.0,"net_down_missing":true}}"#
        );
        let json = format!(
            "{{\n  \"buckets_1h\": [{sample}],\n  \"buckets_24h\": [{sample}],\n  \"buckets_7d\": [{sample}],\n  \"recent_sessions\": [{{\"id\":\"rec-1\",\"label\":\"Before\",\"started_at_ms\":1,\"ended_at_ms\":2,\"duration_secs\":0,\"sample_count\":1,\"avg_temp\":60.0,\"peak_temp\":61.0,\"avg_cpu\":10.0,\"avg_power_w\":20.0,\"avg_fan_rpm\":1800.0}}]\n}}"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry-history.json");
        std::fs::write(&path, json).unwrap();

        for window in ["1h", "24h", "7d"] {
            let payload = read_persisted_payload(&path, window);
            assert_eq!(payload.samples.len(), 1);
            assert_eq!(payload.samples[0].net_down_kbps, None);
            assert_eq!(payload.samples[0].net_up_kbps, Some(4.0));
            assert_eq!(payload.recent_sessions.len(), 1);
        }
    }

    #[test]
    fn periodic_persist_does_not_block_the_caller_on_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry-history.json");
        let store = TelemetryHistoryStore::new(Some(path.clone()));
        let file = Arc::clone(store.file.as_ref().unwrap());
        let busy = file.lock().unwrap();
        let now = now_ms();
        for i in 0..PERSIST_EVERY_SAMPLES {
            store.record_sample(mk_sample(now + i, 60.0, 20.0));
        }
        assert!(!path.exists());
        drop(busy);
        drop(store);
        assert!(!read_persisted_payload(&path, "1h").samples.is_empty());
    }

    #[test]
    fn older_snapshot_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry-history.json");
        let store = TelemetryHistoryStore::new(Some(path.clone()));
        let (old_seq, old) = take_snapshot(&mut store.inner.lock().unwrap());
        store.toggle_recording(true, None);
        store.record_sample(mk_sample(now_ms(), 60.0, 20.0));
        store.toggle_recording(false, None);
        store.persist(old_seq, &old).unwrap();
        assert_eq!(read_persisted_payload(&path, "1h").recent_sessions.len(), 1);
    }

    #[test]
    fn recording_sessions_compare_last_two_and_persist_round_trip() {
        let dir = std::env::temp_dir().join(format!("statpulse-hist-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("telemetry-history.json");

        {
            let store = TelemetryHistoryStore::new(Some(path.clone()));
            store.toggle_recording(true, Some("Before".to_string()));
            store.record_sample(HistorySample {
                ts_ms: 10_000,
                temp: 75.0,
                cpu: 60.0,
                mem_pct: 50.0,
                fan_rpm: 2400.0,
                sys_power: 35.0,
                gpu_pct: 40.0,
                net_down_kbps: Some(10.0),
                net_up_kbps: Some(5.0),
            });
            store.toggle_recording(false, None);

            store.toggle_recording(true, Some("After".to_string()));
            store.record_sample(HistorySample {
                ts_ms: 20_000,
                temp: 65.0,
                cpu: 50.0,
                mem_pct: 50.0,
                fan_rpm: 2000.0,
                sys_power: 28.0,
                gpu_pct: 35.0,
                net_down_kbps: Some(10.0),
                net_up_kbps: Some(5.0),
            });
            let payload = store.toggle_recording(false, None);
            let cmp = payload.comparison.expect("expected A/B comparison");
            assert_eq!(cmp.current.label, "After");
            assert_eq!(cmp.baseline.label, "Before");
            assert_eq!(cmp.delta_avg_temp, -10.0);
            assert_eq!(cmp.delta_avg_power_w, -7.0);
        }

        let reloaded = TelemetryHistoryStore::new(Some(path.clone()));
        let payload = reloaded.get_payload("1h");
        assert_eq!(payload.recent_sessions.len(), 2);
        let csv = reloaded.export_history("2m", "csv").unwrap();
        assert!(csv.starts_with("ts_ms,temp_c,"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
