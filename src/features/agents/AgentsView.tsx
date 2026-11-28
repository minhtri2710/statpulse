import { useState } from "react";
import {
  Activity,
  Box,
  Check,
  ChevronRight,
  Code2,
  Copy,
  Cpu,
  FolderGit2,
  GitBranch,
  RotateCw,
  ShieldAlert,
  Sparkles,
  Terminal,
} from "lucide-react";
import { formatDuration, formatMemory } from "../../services/format";
import type { AppTab } from "../../navigation";
import type { AgentHookStatus, AlertPreferences, SystemExtrasSnapshot } from "../../types";
import type { ActionFeedback } from "../useTransient";
import { canUnloadModel, useAgentTools } from "./useAgentTools";

interface AgentsViewProps {
  extras: SystemExtrasSnapshot | null;
  setExtras: React.Dispatch<React.SetStateAction<SystemExtrasSnapshot | null>>;
  alerts: AlertPreferences;
  onUpdateAlerts: (next: AlertPreferences) => Promise<void>;
  setActiveTab: (tab: AppTab) => void;
  handleTerminateProcess: (pid: number, label: string) => Promise<unknown>;
  handleOpenInEditor: (path: string) => Promise<unknown>;
  handleRevealInFinder?: (path: string) => Promise<void>;
  agentHookStatus?: AgentHookStatus | null;
  onResolveApproval?: (id: string, decision: "allow" | "deny" | "defer") => Promise<void>;
  onInstallClaudeHooks?: (enable: boolean) => Promise<void>;
  installingHooks?: boolean;
}

const formatTokens = (n: number): string => {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(n);
};

export const AgentsView = ({
  extras,
  setExtras,
  alerts,
  onUpdateAlerts,
  setActiveTab,
  handleTerminateProcess,
  handleOpenInEditor,
  handleRevealInFinder,
  agentHookStatus = null,
  onResolveApproval,
  onInstallClaudeHooks,
  installingHooks = false,
}: AgentsViewProps) => {
  const [agentFeedback, setAgentFeedback] = useState<ActionFeedback | null>(null);
  const [breakdownTab, setBreakdownTab] = useState<"model" | "project">("model");
  const [showWorktrees, setShowWorktrees] = useState(false);
  const {
    unloadingModel,
    benchmarkingModel,
    llmBenchmarks,
    controllingCtr,
    logsContainerId,
    containerLogs,
    loadingLogs,
    copiedMcpConfig,
    stopLocalLlm,
    benchmarkLocalLlm,
    controlContainer: handleControlContainer,
    openContainerLogs,
    closeContainerLogs,
    copyMcpConfig: handleCopyMcpConfig,
  } = useAgentTools(setExtras, setAgentFeedback);
  const agents = extras?.agents ?? [];
  const tokenUsage = extras?.ai_token_usage;
  const pendingApprovals = agentHookStatus?.pending_approvals ?? [];
  const hooksInstalled = agentHookStatus?.claude_hooks_installed ?? false;
  const quotaTarget = alerts.ai_5h_token_quota ?? 0;
  const quotaPct =
    quotaTarget > 0 && tokenUsage
      ? Math.min(Math.round((tokenUsage.window_5h_tokens / quotaTarget) * 100), 100)
      : null;

  return (
    <>
              {agentFeedback && (
                <div
                  className={`pp-pill text-[10px] justify-between ${
                    agentFeedback.kind === "err" ? "pp-pill--bad" : "pp-pill--good"
                  }`}
                >
                  <span className="truncate">{agentFeedback.text}</span>
                  <button
                    type="button"
                    className="ml-2 opacity-70 hover:opacity-100 cursor-pointer"
                    onClick={() => setAgentFeedback(null)}
                  >
                    ×
                  </button>
                </div>
              )}
              {pendingApprovals.length > 0 && onResolveApproval && (
                <div className="pp-card pp-card--attn gap-1.5">
                  <div className="pp-card__head">
                    <span className="flex items-center gap-1 text-amber-300">
                      <ShieldAlert className="w-3 h-3" />
                      Pending Agent Approvals ({pendingApprovals.length})
                    </span>
                    <em className="font-mono text-[9px] text-amber-200">Hook</em>
                  </div>
                  {pendingApprovals.map((req) => (
                    <div
                      key={req.id}
                      className="flex flex-col gap-1 border-t border-white/10 pt-1 text-[10px]"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono font-semibold text-[var(--ink)] truncate">
                          {req.tool_name} · <span className="text-[var(--sec)]">{req.source}</span>
                        </span>
                        <div className="flex items-center gap-1 shrink-0">
                          <button
                            type="button"
                            onClick={() => void onResolveApproval(req.id, "allow")}
                            className="pp-btn pp-btn--acc"
                          >
                            Allow
                          </button>
                          <button
                            type="button"
                            onClick={() => void onResolveApproval(req.id, "deny")}
                            className="pp-btn pp-btn--danger"
                          >
                            Deny
                          </button>
                          <button
                            type="button"
                            onClick={() => void onResolveApproval(req.id, "defer")}
                            className="pp-btn"
                          >
                            Defer
                          </button>
                        </div>
                      </div>
                      <div className="font-mono text-[9px] text-[var(--sec)] truncate">
                        {req.summary}
                      </div>
                    </div>
                  ))}
                </div>
              )}
              <div className="pp-card gap-1">
                <div className="pp-card__head">
                  <span className="flex items-center gap-1">
                    <Sparkles className="w-3 h-3 text-[var(--acc)]" />
                    AI Agent Sessions
                  </span>
                  <div className="flex items-center gap-1.5">
                    {onInstallClaudeHooks && (
                      <button
                        type="button"
                        disabled={installingHooks}
                        onClick={() => void onInstallClaudeHooks(!hooksInstalled)}
                        className={`pp-btn text-[9px] py-0.5 px-1.5 ${
                          hooksInstalled ? "pp-btn--active" : ""
                        }`}
                        title="Install live Claude Code approval & status hooks in ~/.claude/settings.json"
                      >
                        {installingHooks
                          ? "..."
                          : hooksInstalled
                            ? "Hooks Active"
                            : "Install Hooks"}
                      </button>
                    )}
                    <em>{agents.length} running</em>
                  </div>
                </div>
                <p className="text-[10px] text-[var(--sec)]">
                  Tracks Claude Code, Codex, Pi, Cursor, Antigravity, Windsurf, Aider, OpenCode, and Ollama sessions along with child processes and opened ports.
                </p>
              </div>

              {tokenUsage && (tokenUsage.window_7d_tokens > 0 || tokenUsage.window_24h_tokens > 0 || tokenUsage.active_sessions_24h > 0) && (
                <div className="pp-card gap-1.5">
                  <div className="pp-card__head">
                    <span className="flex items-center gap-1">
                      <Sparkles className="w-3 h-3 text-[var(--acc)]" />
                      Local Token &amp; Cost Tracker
                    </span>
                    <em className="font-mono text-[var(--acc)]">
                      ~${tokenUsage.estimated_cost_usd_24h.toFixed(2)} (24h) · ~${tokenUsage.estimated_cost_usd_7d.toFixed(2)} (7d)
                    </em>
                  </div>
                  <div className="pp-speed">
                    <div>
                      <span className="text-[9.5px] text-[var(--sec)]">1h Burn</span>
                      <b className="text-xs font-mono text-[var(--warn)]">
                        ${tokenUsage.estimated_cost_usd_1h.toFixed(2)}/h
                      </b>
                      <small className="text-[9px] text-[var(--sec)]">
                        {formatTokens(tokenUsage.window_1h_tokens)}
                      </small>
                    </div>
                    <div>
                      <span className="text-[9.5px] text-[var(--sec)]">5h Window</span>
                      <b className="text-xs font-mono">{formatTokens(tokenUsage.window_5h_tokens)}</b>
                      <small className="text-[9px] text-[var(--sec)]">
                        {tokenUsage.window_5h_reset_in_secs
                          ? `reset ${formatDuration(tokenUsage.window_5h_reset_in_secs)}`
                          : "tok"}
                      </small>
                    </div>
                    <div>
                      <span className="text-[9.5px] text-[var(--sec)]">7d / Write</span>
                      <b className="text-xs font-mono">{formatTokens(tokenUsage.window_7d_tokens)}</b>
                      <small className="text-[9px] text-[var(--sec)]">
                        +{formatTokens(tokenUsage.cache_write_tokens_24h)} wr
                      </small>
                    </div>
                  </div>
                  {quotaPct !== null && (
                    <div className="flex flex-col gap-0.5 pt-0.5">
                      <div className="flex justify-between text-[9px] font-mono text-[var(--sec)]">
                        <span>5h Quota ({formatTokens(tokenUsage.window_5h_tokens)} / {formatTokens(quotaTarget)})</span>
                        <span className={quotaPct >= 85 ? "text-[var(--warn)] font-bold" : ""}>{quotaPct}%</span>
                      </div>
                      <div className="pp-membar">
                        <i
                          style={{
                            width: `${quotaPct}%`,
                            background: quotaPct >= 85 ? "var(--warn)" : "var(--acc)",
                          }}
                        />
                      </div>
                    </div>
                  )}
                  {(tokenUsage.by_model.length > 0 || tokenUsage.by_project.length > 0) && (
                    <div className="flex flex-col gap-1 pt-1 border-t border-white/5 text-[9.5px]">
                      <div className="flex items-center gap-1 font-mono">
                        <button
                          type="button"
                          onClick={() => setBreakdownTab("model")}
                          className={`px-1.5 py-0.5 rounded cursor-pointer ${
                            breakdownTab === "model"
                              ? "bg-[var(--surface)] text-[var(--acc)] font-bold"
                              : "text-[var(--sec)]"
                          }`}
                        >
                          By Model
                        </button>
                        <button
                          type="button"
                          onClick={() => setBreakdownTab("project")}
                          className={`px-1.5 py-0.5 rounded cursor-pointer ${
                            breakdownTab === "project"
                              ? "bg-[var(--surface)] text-[var(--acc)] font-bold"
                              : "text-[var(--sec)]"
                          }`}
                        >
                          By Project
                        </button>
                      </div>
                      {breakdownTab === "model"
                        ? tokenUsage.by_model.slice(0, 4).map((m) => (
                            <div key={m.model} className="pp-kv font-mono">
                              <span className="truncate text-[var(--ter)]">{m.model}</span>
                              <span className="text-[var(--ink)] shrink-0">
                                {formatTokens(m.tokens_24h)} · ${m.cost_usd_24h.toFixed(2)}
                              </span>
                            </div>
                          ))
                        : tokenUsage.by_project.slice(0, 4).map((p) => (
                            <div key={p.project} className="pp-kv font-mono">
                              <span className="truncate text-[var(--ter)]">{p.project}</span>
                              <span className="text-[var(--ink)] shrink-0">
                                {formatTokens(p.tokens_24h)} · ${p.cost_usd_24h.toFixed(2)}
                              </span>
                            </div>
                          ))}
                    </div>
                  )}
                  <div className="flex items-center justify-between gap-2 pt-1 border-t border-white/5 text-[9.5px]">
                    <span className="text-[var(--sec)]">
                      Guardrails:
                      <select
                        value={alerts.ai_burn_rate_usd_per_hour}
                        onChange={(e) =>
                          void onUpdateAlerts({
                            ...alerts,
                            ai_burn_rate_usd_per_hour: Number(e.target.value),
                          })
                        }
                        className="ml-1.5 bg-[var(--rail)] border border-[var(--card-border)] rounded px-1 py-0.5 font-mono text-[var(--ink)]"
                      >
                        <option value={0}>Budget Off</option>
                        <option value={5}>$5/hr Alert</option>
                        <option value={10}>$10/hr Alert</option>
                        <option value={25}>$25/hr Alert</option>
                      </select>
                    </span>
                    <button
                      type="button"
                      onClick={() =>
                        void onUpdateAlerts({
                          ...alerts,
                          notify_agent_runaway: !alerts.notify_agent_runaway,
                        })
                      }
                      className={`pp-btn ${alerts.notify_agent_runaway ? "pp-btn--active" : ""}`}
                    >
                      Runaway Guard {alerts.notify_agent_runaway ? "On" : "Off"}
                    </button>
                  </div>
                </div>
              )}

              <div className="pp-card gap-1.5">
                <div className="pp-card__head">
                  <span className="flex items-center gap-1">
                    <Terminal className="w-3 h-3 text-[var(--acc)]" />
                    Built-in CLI &amp; MCP Server
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleCopyMcpConfig()}
                    className="pp-btn inline-flex items-center gap-1"
                  >
                    {copiedMcpConfig ? (
                      <>
                        <Check className="w-2.5 h-2.5 text-[var(--good)]" />
                        Copied
                      </>
                    ) : (
                      <>
                        <Copy className="w-2.5 h-2.5" />
                        Copy MCP Config
                      </>
                    )}
                  </button>
                </div>
                <div className="text-[9.5px] font-mono text-[var(--sec)] leading-snug">
                  Run <code className="text-[var(--ter)]">statpulse --mcp</code> to expose{" "}
                  <code className="text-[var(--acc)]">get_system_status</code>,{" "}
                  <code className="text-[var(--acc)]">list_ports</code>,{" "}
                  <code className="text-[var(--acc)]">kill_port</code>,{" "}
                  <code className="text-[var(--acc)]">set_thermal_mode</code> &amp;{" "}
                  <code className="text-[var(--acc)]">get_ai_token_usage</code>.
                </div>
              </div>
              <div className="pp-card gap-1.5">
                <div className="pp-card__head">
                  <span className="flex items-center gap-1">
                    <Cpu className="w-3 h-3 text-[var(--acc)]" />
                    Local LLM &amp; Unified Memory
                  </span>
                  <em>{extras?.ollama_models.length ?? 0} loaded</em>
                </div>
                {extras && extras.silicon_power.dram_bw_gbps > 0 && (
                  <div className="pp-kv text-[9.5px] font-mono border-b border-white/5 pb-1">
                    <span className="text-[var(--sec)]">
                      UMA Bus: <b className="text-[var(--acc)]">{extras.silicon_power.dram_bw_gbps.toFixed(1)}</b>
                      {extras.silicon_power.dram_peak_gbps > 0
                        ? ` / ${extras.silicon_power.dram_peak_gbps.toFixed(0)} GB/s`
                        : " GB/s"}
                    </span>
                    <span className="text-[var(--sec)]">
                      Headroom:{" "}
                      <b className="text-[var(--ink)]">
                        {Math.max(extras.memory.total_gb - extras.memory.used_gb, 0).toFixed(1)}G free
                      </b>
                    </span>
                  </div>
                )}
                {!extras || extras.ollama_models.length === 0 ? (
                  <div className="text-[10px] text-[var(--sec)]">
                    No local LLM models currently active (Ollama, LM Studio, llama.cpp, MLX).
                  </div>
                ) : (
                  <div className="flex flex-col gap-1">
                    {extras.ollama_models.map((m) => {
                      const bench = llmBenchmarks[m.id];
                      const rt = m.runtime || "Ollama";
                      return (
                        <div key={m.id} className="pp-kv text-[10px]">
                          <div className="min-w-0">
                            <div className="flex items-center gap-1.5 min-w-0">
                              <span className="font-mono font-semibold text-[var(--ink)] truncate">{m.name}</span>
                              <span className="text-[8.5px] font-mono px-1 py-0.5 rounded bg-[var(--rail)] border border-[var(--card-border)] text-[var(--acc)] shrink-0">
                                {rt}
                              </span>
                              {bench && (
                                <span className="text-[8.5px] font-mono px-1 py-0.5 rounded bg-emerald-500/15 border border-emerald-500/30 text-emerald-300 shrink-0">
                                  {bench.tokens_per_sec.toFixed(1)} tok/s
                                </span>
                              )}
                            </div>
                            <div className="text-[9px] text-[var(--sec)] font-mono">
                              {m.size_gb > 0 ? `${m.size_gb.toFixed(1)} GB · ` : ""}
                              {m.processor} · {m.until}
                            </div>
                          </div>
                          <div className="flex items-center gap-1 shrink-0">
                            <button
                              type="button"
                              disabled={benchmarkingModel === m.id}
                              onClick={() => void benchmarkLocalLlm(m.id, m.name, rt)}
                              className="pp-btn inline-flex items-center gap-0.5"
                              title="Run 32-token throughput benchmark"
                            >
                              <Activity className="w-2.5 h-2.5" />
                              {benchmarkingModel === m.id ? "..." : "Bench"}
                            </button>
                            <button
                              type="button"
                              disabled={unloadingModel === m.name || unloadingModel === m.id}
                              onClick={() => void stopLocalLlm(m.id, m.name, rt)}
                              className="pp-btn pp-btn--danger"
                            >
                              {unloadingModel === m.name || unloadingModel === m.id
                                ? "..."
                                : canUnloadModel(m)
                                  ? "Unload"
                                  : "Stop"}
                            </button>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
              {extras && extras.containers.length > 0 && (
                <div className="pp-card gap-1.5">
                  <div className="pp-card__head">
                    <span className="flex items-center gap-1">
                      <Box className="w-3 h-3 text-[var(--acc)]" />
                      Containers ({extras.containers[0]?.runtime})
                    </span>
                    <em>{extras.containers.length} running</em>
                  </div>
                  <div className="flex flex-col gap-1">
                    {extras.containers.slice(0, 6).map((c) => (
                      <div key={c.id} className="pp-kv text-[10px]">
                        <div className="min-w-0">
                          <div className="font-mono font-semibold text-[var(--ink)] truncate">{c.name}</div>
                          <div className="text-[9px] text-[var(--sec)] truncate">
                            {c.image} · {c.status}
                          </div>
                        </div>
                        <div className="flex items-center gap-1 shrink-0">
                          <button
                            type="button"
                            onClick={() => void openContainerLogs(c.id)}
                            className={`pp-btn ${logsContainerId === c.id ? "pp-btn--active" : ""}`}
                          >
                            Logs
                          </button>
                          <button
                            type="button"
                            disabled={controllingCtr === c.id}
                            onClick={() => void handleControlContainer(c.id, "restart")}
                            className="pp-btn inline-flex items-center"
                            title="Restart container"
                          >
                            <RotateCw className="w-2.5 h-2.5" />
                          </button>
                          <button
                            type="button"
                            disabled={controllingCtr === c.id}
                            onClick={() => void handleControlContainer(c.id, "stop")}
                            className="pp-btn pp-btn--danger"
                          >
                            Stop
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                  {logsContainerId && (
                    <div className="mt-1 p-2 rounded-lg bg-black/50 border border-[var(--card-border)] flex flex-col gap-1">
                      <div className="flex items-center justify-between text-[9px] font-mono text-[var(--sec)]">
                        <span>Container Logs (tail 100)</span>
                        <button type="button" onClick={closeContainerLogs} className="pp-btn">
                          Close
                        </button>
                      </div>
                      <pre className="text-[9px] font-mono text-[var(--ter)] max-h-40 overflow-auto whitespace-pre-wrap break-all">
                        {loadingLogs ? "Loading logs..." : containerLogs}
                      </pre>
                    </div>
                  )}
                </div>
              )}

              {extras && extras.worktrees && extras.worktrees.length > 0 && (
                <div className="pp-card gap-1.5">
                  <div className="pp-card__head">
                    <span className="flex items-center gap-1">
                      <FolderGit2 className="w-3 h-3 text-[var(--acc)]" />
                      Git Worktrees
                    </span>
                    <button
                      type="button"
                      onClick={() => setShowWorktrees((v) => !v)}
                      className="pp-btn inline-flex items-center gap-1"
                    >
                      {extras.worktrees.length} active
                      <ChevronRight
                        className={`w-2.5 h-2.5 transition-transform ${showWorktrees ? "rotate-90" : ""}`}
                      />
                    </button>
                  </div>
                  {showWorktrees && (
                    <div className="flex flex-col gap-1 max-h-48 overflow-y-auto pt-0.5">
                      {extras.worktrees.map((wt) => (
                        <div key={wt.path} className="pp-kv text-[9.5px] border-t border-white/5 pt-1">
                          <div className="min-w-0">
                            <div className="flex items-center gap-1.5">
                              <span
                                className={`w-1.5 h-1.5 rounded-full shrink-0 ${
                                  wt.dirty ? "bg-amber-400" : "bg-emerald-400"
                                }`}
                                title={wt.dirty ? "Dirty working tree" : "Clean working tree"}
                              />
                              <span className="font-mono font-semibold text-[var(--ink)] truncate">
                                {wt.repo_name}:{wt.branch}
                              </span>
                              {wt.active_agent && (
                                <span className="px-1 py-0.2 rounded bg-cyan-500/15 border border-cyan-500/30 text-[8.5px] font-mono text-cyan-300 shrink-0">
                                  {wt.active_agent}
                                </span>
                              )}
                            </div>
                            <div className="text-[8.5px] font-mono text-[var(--sec)] truncate">
                              {wt.head_short} · {wt.path}
                            </div>
                          </div>
                          <div className="flex items-center gap-1 shrink-0">
                            {handleRevealInFinder && (
                              <button
                                type="button"
                                onClick={() => void handleRevealInFinder(wt.path)}
                                className="pp-btn"
                              >
                                Finder
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => void handleOpenInEditor(wt.path)}
                              className="pp-btn"
                            >
                              IDE
                            </button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {agents.length === 0 ? (
                <div className="pp-card text-[10px] text-[var(--sec)]">
                  No active AI coding agent processes detected right now.
                </div>
              ) : (
                <div className="flex flex-col gap-1.5">
                  {agents.map((ag) => (
                    <div key={ag.session_id || `${ag.agent_name}-${ag.primary_pid}`} className="pp-card gap-1.5">
                      <div className="flex items-center justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 flex-wrap">
                            <b className="text-xs text-[var(--ink)]">{ag.agent_name}</b>
                            <span
                              className={`px-1.5 py-0.2 rounded text-[8.5px] font-mono border ${
                                ag.status === "waiting_approval" || ag.status === "needs_input"
                                  ? "bg-amber-500/15 border-amber-500/30 text-amber-300"
                                  : ag.status === "working"
                                    ? "bg-emerald-500/15 border-emerald-500/30 text-emerald-300"
                                    : "bg-white/5 border-white/10 text-[var(--sec)]"
                              }`}
                            >
                              {ag.status === "waiting_approval"
                                ? "Needs Approval"
                                : ag.status === "needs_input"
                                  ? "Needs Input"
                                  : ag.status === "working"
                                    ? "Working"
                                    : "Idle"}
                            </span>
                            {ag.last_tool && (
                              <span className="px-1.5 py-0.2 rounded bg-white/5 border border-white/10 text-[8.5px] font-mono text-[var(--ter)]">
                                {ag.last_tool}
                              </span>
                            )}
                            {ag.git_branch && (
                              <span className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-cyan-500/10 border border-cyan-500/20 text-[8.5px] font-mono text-cyan-300">
                                <GitBranch className="w-2.5 h-2.5" />
                                {ag.git_branch}
                              </span>
                            )}
                            <span className="text-[9.5px] font-mono text-[var(--sec)]">
                              up {ag.uptime} · {ag.process_count} proc
                            </span>
                          </div>
                          {ag.project_path && (
                            <div
                              className="text-[9.5px] font-mono text-[var(--ter)] truncate mt-0.5"
                              title={ag.project_path}
                            >
                              📁 {ag.project_path.split("/").slice(-2).join("/")}
                            </div>
                          )}
                          {ag.children.length > 0 && (
                            <div className="text-[9.5px] font-mono text-[var(--sec)] truncate mt-0.5">
                              Children: {ag.children.join(", ")}
                            </div>
                          )}
                        </div>

                        <div className="text-right font-mono shrink-0">
                          <div className="text-[11px] font-bold text-[var(--acc)]">
                            {ag.cpu_percent.toFixed(1)}%
                          </div>
                          <div className="text-[9.5px] text-[var(--sec)]">
                            {formatMemory(ag.memory_mb)}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center justify-between gap-2 pt-0.5">
                        <div className="flex items-center gap-1 flex-wrap">
                          {ag.ports.map((p) => (
                            <button
                              key={p}
                              type="button"
                              onClick={() => setActiveTab("ports")}
                              className="px-1.5 py-0.5 rounded bg-[var(--surface)] border border-[var(--card-border)] font-mono text-[9.5px] text-[var(--acc)]"
                            >
                              :{p}
                            </button>
                          ))}
                        </div>
                        <div className="flex items-center gap-1 shrink-0">
                          {ag.project_path && (
                            <button
                              type="button"
                              onClick={() => void handleOpenInEditor(ag.project_path!)}
                              className="pp-btn inline-flex items-center gap-1"
                              title="Open workspace in IDE / Terminal"
                            >
                              <Code2 className="w-2.5 h-2.5" />
                              IDE
                            </button>
                          )}
                          <button
                            type="button"
                            disabled={ag.primary_pid <= 1}
                            onClick={() => void handleTerminateProcess(ag.primary_pid, ag.agent_name)}
                            className="pp-btn pp-btn--danger shrink-0 disabled:opacity-40"
                          >
                            Stop Session
                          </button>
                        </div>
                      </div>
                    </div>
                  ))}
                </div>
              )}
    </>
  );
};
