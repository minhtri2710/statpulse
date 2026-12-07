import { useCallback, useEffect, useMemo, useRef, useState, type MutableRefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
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

import { extractHistorySample } from "./extractSample";

interface UseTelemetryHistoryOptions {
  initialTelemetry: HardwareTelemetrySnapshot | null;
  pendingSamplesRef: MutableRefObject<HistorySample[]>;
  initialWindow?: HistoryWindow;
  onWindowChange?: (window: HistoryWindow) => void;
}

export function useTelemetryHistory({
  initialTelemetry,
  pendingSamplesRef,
  initialWindow = "2m",
  onWindowChange,
}: UseTelemetryHistoryOptions) {
  const [telemetry, setTelemetry] = useState<HardwareTelemetrySnapshot | null>(initialTelemetry);
  const [history, setHistory] = useState<HistorySample[]>(() => {
    const pending = pendingSamplesRef.current;
    if (pending.length === 0) return [];
    pendingSamplesRef.current = [];
    return mergeLiveSamples([], pending);
  });
  const [longHistory, setLongHistory] = useState<HistorySample[]>(() => loadLongHistory());
  const [historyWindow, setHistoryWindowState] = useState<HistoryWindow>(initialWindow);
  const [backendPayload, setBackendPayload] = useState<TelemetryHistoryPayload | null>(null);
  const lastLongSampleRef = useRef<number>(0);
  const lastCaptureMs = useRef<number | null>(initialTelemetry?.captured_at_unix_ms ?? null);
  const [sessionExportMsg, flashSessionExportMsg] = useTransientValue<string>(4000);

  const setHistoryWindow = useCallback(
    (next: HistoryWindow) => {
      setHistoryWindowState(next);
      onWindowChange?.(next);
    },
    [onWindowChange],
  );

  const recordSnapshot = useCallback((snapshot: HardwareTelemetrySnapshot) => {
    const capturedAt = snapshot.captured_at_unix_ms;
    const lastCapture = lastCaptureMs.current;
    if (lastCapture !== null && capturedAt <= lastCapture) {
      if (lastCapture - capturedAt <= 60_000) return;
    }
    lastCaptureMs.current = capturedAt;
    setTelemetry(snapshot);

    const sample = extractHistorySample(snapshot);
    if (!sample) return;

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
  }, [historyWindow]);

  useEffect(() => {
    if (lastLongSampleRef.current === 0) return;
    try {
      localStorage.setItem(LONG_HISTORY_STORAGE_KEY, JSON.stringify(longHistory));
    } catch {
    }
  }, [longHistory]);

  const recordingActive = backendPayload?.recording_active ?? false;
  const recordedCount = recordingActive ? (backendPayload?.active_recording_samples ?? 0) : null;

  const toggleRecording = useCallback(async () => {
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
  }, [recordingActive, flashSessionExportMsg]);

  const exportHistory = useCallback(async (format: "csv" | "md") => {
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
  }, [historyWindow, flashSessionExportMsg]);

  const backendWindowedHistory = useMemo(() => {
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
  }, [backendPayload, historyWindow]);

  const localWindowedHistory = useMemo(() => {
    if (backendWindowedHistory !== null) return [];
    return selectHistory(
      history,
      longHistory,
      historyWindow,
      history[history.length - 1]?.time ?? Date.now(),
    );
  }, [backendWindowedHistory, history, longHistory, historyWindow]);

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
