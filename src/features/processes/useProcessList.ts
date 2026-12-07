import { useCallback, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ProcessInspection } from "../../types";
import type { ActionFeedback } from "../useTransient";

const MAX_CACHED_INSPECTIONS = 32;

// `onAfterSignal` refreshes the related panels once the signal is acknowledged —
// a delivered SIGTERM is not a guarantee the target already exited, so ordinary
// polling supplies truth.
export function useProcessActions(onAfterSignal: () => void) {
  const [actionFeedback, setActionFeedback] = useState<ActionFeedback | null>(null);

  const terminateProcess = useCallback(async (pid: number, label: string): Promise<boolean> => {
    if (pid <= 1) {
      setActionFeedback({ kind: "err", text: `Cannot stop ${label}: invalid PID.` });
      return false;
    }
    try {
      await invoke("terminate_process", { pid });
      setActionFeedback({ kind: "ok", text: `Sent SIGTERM to ${label} (PID ${pid}).` });
      onAfterSignal();
      return true;
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
      return false;
    }
  }, [onAfterSignal]);

  const togglePauseProcess = useCallback(async (
    pid: number,
    label: string,
    paused: boolean,
  ): Promise<boolean> => {
    if (pid <= 1) {
      setActionFeedback({ kind: "err", text: `Cannot pause ${label}: invalid PID.` });
      return false;
    }
    try {
      await invoke("set_process_paused", { pid, paused });
      setActionFeedback({
        kind: "ok",
        text: `${paused ? "Paused (SIGSTOP)" : "Resumed (SIGCONT)"} ${label} (PID ${pid}).`,
      });
      onAfterSignal();
      return true;
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
      return false;
    }
  }, [onAfterSignal]);

  const cleanupOrphans = useCallback(async () => {
    try {
      const count = await invoke<number>("cleanup_orphaned_servers");
      setActionFeedback({
        kind: "ok",
        text: `Cleaned up ${count} orphaned dev server process${count === 1 ? "" : "es"}.`,
      });
      onAfterSignal();
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
    }
  }, [onAfterSignal]);

  return {
    actionFeedback,
    setActionFeedback,
    terminateProcess,
    togglePauseProcess,
    cleanupOrphans,
  };
}

export function useAppsViewState(setActionFeedback: (feedback: ActionFeedback | null) => void) {
  const [appSearch, setAppSearch] = useState("");
  const [appSort, setAppSort] = useState<"cpu" | "mem" | "energy" | "disk">("cpu");
  const [expandedAppName, setExpandedAppName] = useState<string | null>(null);
  const [processInspections, setProcessInspections] = useState<
    Record<number, ProcessInspection>
  >({});
  const [inspectingPid, setInspectingPid] = useState<number | null>(null);

  const inspectProcess = async (pid: number) => {
    if (pid <= 0 || processInspections[pid]) return;
    setInspectingPid(pid);
    try {
      const info = await invoke<ProcessInspection>("inspect_process", { pid });
      setProcessInspections((prev) => {
        const keys = Object.keys(prev);
        if (keys.length >= MAX_CACHED_INSPECTIONS) {
          const next = { ...prev };
          delete next[Number(keys[0])];
          next[pid] = info;
          return next;
        }
        return { ...prev, [pid]: info };
      });
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
    } finally {
      setInspectingPid((curr) => (curr === pid ? null : curr));
    }
  };

  return {
    appSearch,
    setAppSearch,
    appSort,
    setAppSort,
    expandedAppName,
    setExpandedAppName,
    processInspections,
    inspectingPid,
    inspectProcess,
  };
}
