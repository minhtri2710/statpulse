import { useCallback, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { samePortsList } from "../island/pillSummary";
import { useTransientValue } from "../useTransient";
import type { ListeningPort, PortHttpProbe } from "../../types";

const MAX_CACHED_PROBES = 64;

// Listening-port list polling, shared across shell badges and PortsView.
export function usePortList() {
  const [ports, setPorts] = useState<ListeningPort[]>([]);
  const [portsError, setPortsError] = useState<string | null>(null);
  const portsInFlightRef = useRef(false);

  const refreshPorts = useCallback(async () => {
    if (portsInFlightRef.current) return;
    portsInFlightRef.current = true;
    try {
      const list = await invoke<ListeningPort[]>("fetch_listening_ports");
      setPorts((prev) => (samePortsList(prev, list) ? prev : list));
      setPortsError(null);
    } catch (error) {
      setPortsError(String(error));
    } finally {
      portsInFlightRef.current = false;
    }
  }, []);

  return {
    ports,
    portsError,
    setPortsError,
    refreshPorts,
  };
}

// PortsView-local search, HTTP probing, copy feedback and project-stack stop.
// Stack-stop outcome is its own feedback state so a later successful list
// refresh never erases a partial-failure message.
export function usePortsViewState(
  refreshExtras: () => void,
  refreshPorts: () => Promise<void>,
  setPortsError: (err: string | null) => void,
) {
  const [portSearch, setPortSearch] = useState("");
  const [copiedPort, flashCopiedPort] = useTransientValue<number>(1500);
  const [stackFeedback, setStackFeedback] = useState<{ kind: "ok" | "err"; text: string } | null>(
    null,
  );
  const [httpProbes, setHttpProbes] = useState<Record<number, PortHttpProbe>>({});
  const [probingPorts, setProbingPorts] = useState(false);

  const probeHttpPorts = async (targetPorts: number[]) => {
    if (targetPorts.length === 0) return;
    setProbingPorts(true);
    try {
      const results = await invoke<PortHttpProbe[]>("probe_http_ports", { ports: targetPorts });
      setHttpProbes((prev) => {
        const next: Record<number, PortHttpProbe> = { ...prev };
        for (const item of results) {
          next[item.port] = item;
        }
        const keys = Object.keys(next);
        if (keys.length > MAX_CACHED_PROBES) {
          for (let i = 0; i < keys.length - MAX_CACHED_PROBES; i++) {
            delete next[Number(keys[i])];
          }
        }
        return next;
      });
    } catch (err) {
      setPortsError(String(err));
    } finally {
      setProbingPorts(false);
    }
  };

  const copyPortUrl = async (port: number) => {
    try {
      await navigator.clipboard.writeText(`http://localhost:${port}`);
      flashCopiedPort(port);
    } catch {
    }
  };

  const stopProjectStack = async (projectPath: string, pids: number[]) => {
    let sent = 0;
    let failed = 0;
    for (const pid of pids) {
      if (pid <= 1) {
        failed += 1;
        continue;
      }
      try {
        await invoke("terminate_process", { pid });
        sent += 1;
      } catch {
        failed += 1;
      }
    }
    setStackFeedback(
      failed > 0
        ? {
            kind: "err",
            text: `${failed} of ${sent + failed} process(es) in ${projectPath} refused or had invalid PIDs; ${sent} signalled.`,
          }
        : {
            kind: "ok",
            text: `Sent SIGTERM to ${sent} process(es) in ${projectPath}.`,
          },
    );
    void refreshPorts();
    refreshExtras();
  };

  return {
    portSearch,
    setPortSearch,
    copiedPort,
    stackFeedback,
    httpProbes,
    probingPorts,
    probeHttpPorts,
    copyPortUrl,
    stopProjectStack,
  };
}
