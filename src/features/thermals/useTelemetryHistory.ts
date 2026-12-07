import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  HardwareTelemetrySnapshot,
  TelemetryHistoryPayload,
} from "../../types";
import {
  appendLiveSample,
  compactHistory,
  HistorySample,
  HistoryWindow,
  LONG_SAMPLE_INTERVAL_MS,
  mergeLiveSamples,
  sanitizeHistory,
  selectHistory,
} from "../../services/thermalHistory";
import { sameBackendHistoryPayload } from "../island/pillSummary";
import { useTransientValue } from "../useTransient";

const LONG_HISTORY_STORAGE_KEY = "statpulse.long_history.v1";

function loadLongHistory(): HistorySample[] {
  try {
    const raw = localStorage.getItem(LONG_HISTORY_STORAGE_KEY);
    if (!raw) return [];
    const rows = sanitizeHistory(JSON.parse(raw));
    const newest = rows[rows.length - 1];
    return newest ? compactHistory(rows, newest.time) : [];
  } catch {
    return [];
  }
}

export function useTelemetryHistory(collapsed: boolean) {
  const [telemetry, setTelemetry] = useState<HardwareTelemetrySnapshot | null>(null);
  const [history, setHistory] = useState<HistorySample[]>([]);
  const [longHistory, setLongHistory] = useState<HistorySample[]>([]);
  const [historyWindow, setHistoryWindow] = useState<HistoryWindow>("2m");
  const [backendPayload, setBackendPayload] = useState<TelemetryHistoryPayload | null>(null);
  const lastLongSampleRef = useRef<number>(0);
  const lastCaptureMs = useRef<number | null>(null);
  const longHistoryLoadedRef = useRef(false);
  const collapsedRef = useRef(collapsed);
  collapsedRef.current = collapsed;
  const pendingCollapsedSamplesRef = useRef<HistorySample[]>([]);
  const [sessionExportMsg, flashSessionExportMsg] = useTransientValue<string>(4000);

  const recordSnapshot = useCallback((snapshot: HardwareTelemetrySnapshot) => {
    const capturedAt = snapshot.captured_at_unix_ms;
    const lastCapture = lastCaptureMs.current;
    if (lastCapture !== null && capturedAt <= lastCapture) {
      if (lastCapture - capturedAt <= 60_000) return;
    }
    lastCaptureMs.current = capturedAt;
    setTelemetry(snapshot);
    const temps = snapshot.temperatures.status === "available" ? snapshot.temperatures.value : null;
    const cpu = temps?.cpu_celsius ?? null;
    if (cpu === null) return;

    const fanList = snapshot.fans.status === "available" ? snapshot.fans.value : [];
    const bat = snapshot.battery.status === "available" ? snapshot.battery.value : null;

    const sample: HistorySample = {
      time: snapshot.captured_at_unix_ms,
      cpu,
      gpu: temps?.gpu_celsius ?? null,
      fan1Rpm: fanList[0]?.speed_rpm ?? null,
      fan2Rpm: fanList[1]?.speed_rpm ?? null,
      powerWatts: bat?.power_watts ?? null,
      batteryPct: bat?.charge_percent ?? null,
    };

    if (collapsedRef.current) {
      pendingCollapsedSamplesRef.current.push(sample);
      if (pendingCollapsedSamplesRef.current.length > 120) {
        pendingCollapsedSamplesRef.current = pendingCollapsedSamplesRef.current.slice(-120);
      }
      return;
    }

    setHistory((previous) => appendLiveSample(previous, sample));

    if (lastLongSampleRef.current - sample.time > LONG_SAMPLE_INTERVAL_MS) {
      lastLongSampleRef.current = 0;
      setLongHistory((prev) => prev.filter((row) => row.time <= sample.time));
    }
    if (sample.time - lastLongSampleRef.current >= LONG_SAMPLE_INTERVAL_MS) {
      lastLongSampleRef.current = sample.time;
      setLongHistory((prev) =>
        compactHistory([...prev.filter((row) => row.time <= sample.time), sample], sample.time),
      );
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    invoke<HardwareTelemetrySnapshot>("fetch_telemetry")
      .then((snapshot) => {
        if (!cancelled) recordSnapshot(snapshot);
      })
      .catch((error) => console.error("Hardware telemetry snapshot fetch failed:", error));
    const unlistenTelemetry = listen<HardwareTelemetrySnapshot>("telemetry-update", (event) => {
      if (!cancelled) recordSnapshot(event.payload);
    });
    return () => {
      cancelled = true;
      unlistenTelemetry.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [recordSnapshot]);

  useEffect(() => {
    if (collapsed) return;
    if (!longHistoryLoadedRef.current) {
      longHistoryLoadedRef.current = true;
      const loaded = loadLongHistory();
      if (loaded.length > 0) {
        setLongHistory(loaded);
      }
    }
    if (pendingCollapsedSamplesRef.current.length === 0) return;
    const pending = pendingCollapsedSamplesRef.current;
    pendingCollapsedSamplesRef.current = [];
    setHistory((previous) => mergeLiveSamples(previous, pending));
  }, [collapsed]);

  useEffect(() => {
    if (collapsed) return;
    let cancelled = false;
    const syncBackend = () => {
      invoke<TelemetryHistoryPayload>("fetch_telemetry_history", { window: historyWindow })
        .then((payload) => {
          if (!cancelled) {
            setBackendPayload((prev) => (sameBackendHistoryPayload(prev, payload) ? prev : payload));
          }
        })
        .catch(() => {});
    };
    syncBackend();
    const id = window.setInterval(syncBackend, 4000);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [collapsed, historyWindow]);

  useEffect(() => {
    if (lastLongSampleRef.current === 0) return;
    try {
      localStorage.setItem(LONG_HISTORY_STORAGE_KEY, JSON.stringify(longHistory));
    } catch {
    }
  }, [longHistory]);

  const recordingActive = backendPayload?.recording_active ?? false;
  const recordedCount = recordingActive ? (backendPayload?.active_recording_samples ?? 0) : null;

  const toggleRecording = async () => {
    try {
      const next = await invoke<TelemetryHistoryPayload>("toggle_telemetry_recording", {
        start: !recordingActive,
        label: null,
      });
      setBackendPayload(next);
      if (recordingActive) {
        const md = await invoke<string>("export_telemetry_history", {
          window: "session",
          format: "md",
        });
        try {
          await navigator.clipboard.writeText(md);
          flashSessionExportMsg("Saved session & copied Markdown report to clipboard.");
        } catch {
          flashSessionExportMsg("Saved session summary in background history.");
        }
      } else {
        flashSessionExportMsg(null);
      }
    } catch (err) {
      flashSessionExportMsg(String(err));
    }
  };

  const exportHistory = async (format: "csv" | "md") => {
    try {
      const text = await invoke<string>("export_telemetry_history", {
        window: historyWindow,
        format,
      });
      await navigator.clipboard.writeText(text);
      flashSessionExportMsg(`Copied ${historyWindow} telemetry (${format.toUpperCase()}) to clipboard.`);
    } catch (err) {
      flashSessionExportMsg(String(err));
    }
  };

  const backendWindowedHistory = useMemo(() => {
    if (collapsed) return null;
    const backendSamples = backendPayload?.samples ?? [];
    if (backendSamples.length >= 2 && backendPayload?.window === historyWindow) {
      return backendSamples.map((s) => ({
        time: s.ts_ms,
        cpu: s.temp,
        gpu: s.gpu_pct > 0 ? s.gpu_pct : null,
        fan1Rpm: s.fan_rpm > 0 ? s.fan_rpm : null,
        fan2Rpm: null,
        powerWatts: s.sys_power > 0 ? s.sys_power : null,
        batteryPct: null,
      }));
    }
    return null;
  }, [collapsed, backendPayload, historyWindow]);

  const localWindowedHistory = useMemo(() => {
    if (collapsed || backendWindowedHistory !== null) return [];
    return selectHistory(
      history,
      longHistory,
      historyWindow,
      history[history.length - 1]?.time ?? Date.now(),
    );
  }, [collapsed, backendWindowedHistory, history, longHistory, historyWindow]);

  const windowedHistory = backendWindowedHistory ?? localWindowedHistory;

  return {
    telemetry,
    windowedHistory,
    historyWindow,
    setHistoryWindow,
    recordSnapshot,
    recordedCount,
    recordingActive,
    sessionComparison: backendPayload?.comparison ?? null,
    toggleRecording,
    exportHistory,
    sessionExportMsg,
  };
}
