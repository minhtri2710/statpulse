import { invoke } from "@tauri-apps/api/core";
import { name as cliName } from "../../../package.json";
import type { LlmBenchmarkResult, OllamaModelItem, SystemExtrasSnapshot } from "../../types";
import { type ActionFeedback, useTransientValue } from "../useTransient";
import { useState } from "react";

type ExtrasSetter = React.Dispatch<React.SetStateAction<SystemExtrasSnapshot | null>>;

export const canUnloadModel = (m: Pick<OllamaModelItem, "runtime">): boolean =>
  !m.runtime || m.runtime === "Ollama";

export function useAgentTools(
  setExtras: ExtrasSetter,
  setActionFeedback: (feedback: ActionFeedback | null) => void,
) {
  const [unloadingModel, setUnloadingModel] = useState<string | null>(null);
  const [benchmarkingModel, setBenchmarkingModel] = useState<string | null>(null);
  const [llmBenchmarks, setLlmBenchmarks] = useState<Record<string, LlmBenchmarkResult>>({});
  const [controllingCtr, setControllingCtr] = useState<string | null>(null);
  const [logsContainerId, setLogsContainerId] = useState<string | null>(null);
  const [containerLogs, setContainerLogs] = useState<string>("");
  const [loadingLogs, setLoadingLogs] = useState(false);
  const [copiedMcpConfig, flashCopiedMcpConfig] = useTransientValue<boolean>(1800);

  const unloadOllama = async (name: string) => {
    setUnloadingModel(name);
    try {
      const remaining = await invoke<SystemExtrasSnapshot["ollama_models"]>("unload_ollama_model", {
        name,
      });
      setExtras((prev) => (prev ? { ...prev, ollama_models: remaining } : prev));
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
    } finally {
      setUnloadingModel(null);
    }
  };

  const stopLocalLlm = async (id: string, name: string, runtime: string) => {
    setUnloadingModel(id);
    try {
      const remaining = await invoke<SystemExtrasSnapshot["ollama_models"]>("stop_local_llm", {
        id,
        name,
        runtime,
      });
      setExtras((prev) => (prev ? { ...prev, ollama_models: remaining } : prev));
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
    } finally {
      setUnloadingModel(null);
    }
  };

  const benchmarkLocalLlm = async (id: string, model: string, runtime: string) => {
    setBenchmarkingModel(id);
    try {
      const res = await invoke<LlmBenchmarkResult>("benchmark_local_llm", { id, model, runtime });
      setLlmBenchmarks((prev) => ({ ...prev, [id]: res }));
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
    } finally {
      setBenchmarkingModel(null);
    }
  };

  const controlContainer = async (id: string, action: "stop" | "restart") => {
    setControllingCtr(id);
    try {
      const updated = await invoke<SystemExtrasSnapshot["containers"]>("control_container", {
        id,
        action,
      });
      setExtras((prev) => (prev ? { ...prev, containers: updated } : prev));
    } catch (err) {
      setActionFeedback({ kind: "err", text: String(err) });
    } finally {
      setControllingCtr(null);
    }
  };

  const openContainerLogs = async (id: string) => {
    if (logsContainerId === id) {
      setLogsContainerId(null);
      return;
    }
    setLogsContainerId(id);
    setLoadingLogs(true);
    try {
      const logs = await invoke<string>("fetch_container_logs", { id, tail: 100 });
      setContainerLogs(logs || "(no logs emitted)");
    } catch (err) {
      setContainerLogs(`Error: ${String(err)}`);
    } finally {
      setLoadingLogs(false);
    }
  };

  const copyMcpConfig = async () => {
    const cfg = JSON.stringify(
      {
        mcpServers: {
          statpulse: {
            command: `/Applications/StatPulse.app/Contents/MacOS/${cliName}`,
            args: ["--mcp"],
          },
        },
      },
      null,
      2,
    );
    try {
      await navigator.clipboard.writeText(cfg);
      flashCopiedMcpConfig(true);
    } catch {
    }
  };

  return {
    unloadingModel,
    benchmarkingModel,
    llmBenchmarks,
    controllingCtr,
    logsContainerId,
    containerLogs,
    loadingLogs,
    copiedMcpConfig,
    unloadOllama,
    stopLocalLlm,
    benchmarkLocalLlm,
    controlContainer,
    openContainerLogs,
    closeContainerLogs: () => setLogsContainerId(null),
    copyMcpConfig,
  };
}
