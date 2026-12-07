import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AgentHookStatus,
  ApplicationPreferences,
  AwakeStatus,
  HardwareTelemetrySnapshot,
  SystemExtrasSnapshot,
} from "../../types";
import { DEFAULT_PREFERENCES } from "../preferences/defaults";
import { computeIslandDotTone } from "./dotTone";
import { IslandAlertStrip } from "./IslandAlertStrip";
import { IslandApprovalStrip } from "./IslandApprovalStrip";
import { IslandNotchRow } from "./IslandNotchRow";
import {
  extractPillExtrasSummary,
  extractPillTelemetrySummary,
  pillExtrasEqual,
  pillTelemetryEqual,
  sameAwakeStatus,
  type PillExtrasSummary,
  type PillTelemetrySummary,
} from "./pillSummary";
import type { IslandDisplayContext } from "./types";
import { useIslandAlert } from "./useIslandAlert";

export function IslandMirrorPill() {
  const params = new URLSearchParams(window.location.search);
  const displayIndex = Number(params.get("display") ?? "0") || 0;
  const initialHasNotch = params.get("notch") === "1";

  const [hasNotch, setHasNotch] = useState(initialHasNotch);
  const [pillTelemetry, setPillTelemetry] = useState<PillTelemetrySummary>(() =>
    extractPillTelemetrySummary(null, "C"),
  );
  const [pillExtras, setPillExtras] = useState<PillExtrasSummary>(() =>
    extractPillExtrasSummary(null),
  );
  const [awakeStatus, setAwakeStatus] = useState<AwakeStatus | null>(null);
  const [dustBlastSecs, setDustBlastSecs] = useState<number>(0);
  const [preferences, setPreferences] = useState<ApplicationPreferences>(DEFAULT_PREFERENCES);
  const [agentHookStatus, setAgentHookStatus] = useState<AgentHookStatus | null>(null);
  const { islandAlert, clearAlert } = useIslandAlert();

  const latestTelemetryRef = useRef<HardwareTelemetrySnapshot | null>(null);
  const unitRef = useRef<"C" | "F">("C");
  const unit: "C" | "F" = preferences.temperature_unit === "celsius" ? "C" : "F";
  unitRef.current = unit;

  useEffect(() => {
    const next = extractPillTelemetrySummary(latestTelemetryRef.current, unit);
    setPillTelemetry((prev) => (pillTelemetryEqual(prev, next) ? prev : next));
  }, [unit]);

  useEffect(() => {
    let cancelled = false;
    const applyTelemetry = (snap: HardwareTelemetrySnapshot) => {
      latestTelemetryRef.current = snap;
      const next = extractPillTelemetrySummary(snap, unitRef.current);
      setPillTelemetry((prev) => (pillTelemetryEqual(prev, next) ? prev : next));
    };
    const applyExtras = (snap: SystemExtrasSnapshot) => {
      const next = extractPillExtrasSummary(snap);
      setPillExtras((prev) => (pillExtrasEqual(prev, next) ? prev : next));
    };

    invoke<HardwareTelemetrySnapshot>("fetch_telemetry")
      .then((snap) => {
        if (!cancelled) applyTelemetry(snap);
      })
      .catch(() => {});
    invoke<AgentHookStatus>("fetch_agent_hook_status")
      .then((status) => {
        if (!cancelled) setAgentHookStatus(status);
      })
      .catch(() => {});
    invoke<SystemExtrasSnapshot>("fetch_pill_extras")
      .then((snap) => {
        if (!cancelled) applyExtras(snap);
      })
      .catch(() => {});
    invoke<ApplicationPreferences>("application_preferences")
      .then((prefs) => {
        if (!cancelled) setPreferences(prefs);
      })
      .catch(() => {});
    invoke<AwakeStatus>("fetch_awake_status")
      .then((status) => {
        if (!cancelled) {
          setAwakeStatus((prev) => (prev && sameAwakeStatus(prev, status) ? prev : status));
        }
      })
      .catch(() => {});

    const unlistenTel = listen<HardwareTelemetrySnapshot>("telemetry-update", (e) => {
      if (!cancelled) applyTelemetry(e.payload);
    });
    const unlistenExtras = listen<SystemExtrasSnapshot>("pill-extras-sync", (e) => {
      if (!cancelled) applyExtras(e.payload);
    });
    const unlistenPrefs = listen<ApplicationPreferences>("preferences-updated", (e) => {
      if (!cancelled) setPreferences(e.payload);
    });
    const unlistenAwake = listen<AwakeStatus>("awake-status-updated", (e) => {
      if (!cancelled) {
        setAwakeStatus((prev) => (prev && sameAwakeStatus(prev, e.payload) ? prev : e.payload));
      }
    });
    const unlistenBlast = listen<number>("dust-blast-tick", (e) => {
      if (!cancelled) setDustBlastSecs(e.payload);
    });
    const unlistenCtx = listen<IslandDisplayContext>("island-display-context", (e) => {
      if (cancelled || e.payload.display_index !== displayIndex) return;
      setHasNotch(e.payload.has_notch);
    });
    const unlistenHooks = listen<AgentHookStatus>("agent-hooks-updated", (e) => {
      if (!cancelled) setAgentHookStatus(e.payload);
    });

    return () => {
      cancelled = true;
      unlistenTel.then((u) => u()).catch(() => {});
      unlistenExtras.then((u) => u()).catch(() => {});
      unlistenPrefs.then((u) => u()).catch(() => {});
      unlistenAwake.then((u) => u()).catch(() => {});
      unlistenBlast.then((u) => u()).catch(() => {});
      unlistenCtx.then((u) => u()).catch(() => {});
      unlistenHooks.then((u) => u()).catch(() => {});
    };
  }, [displayIndex]);

  const enabledFeatures = preferences.enabled_features;
  const agentsCount = enabledFeatures.agents ? pillExtras.agentCount : 0;
  const cameraActive = enabledFeatures.volume && pillExtras.cameraActive;
  const micInUseBy = enabledFeatures.volume ? pillExtras.micInUseBy : null;
  const micMuted = enabledFeatures.volume && pillExtras.micMuted;
  const effectiveDustBlastSecs = enabledFeatures.fans ? dustBlastSecs : 0;
  const islandDotTone = computeIslandDotTone(
    effectiveDustBlastSecs,
    cameraActive,
    pillTelemetry.cpuCelsius,
    agentsCount,
  );

  const handleOpenPanelHere = useCallback(() => {
    clearAlert();
    void invoke("expand_island_on_display", { displayIndex }).catch(() => {});
  }, [clearAlert, displayIndex]);

  const pendingApproval = enabledFeatures.agents
    ? (agentHookStatus?.pending_approvals[0] ?? null)
    : null;
  const handleResolveApproval = useCallback(
    async (id: string, decision: "allow" | "deny" | "defer") => {
      try {
        setAgentHookStatus(
          await invoke<AgentHookStatus>("resolve_agent_approval", { id, decision }),
        );
      } catch {
        // The main island surfaces the error; a mirror stays silent.
      }
    },
    [],
  );

  return (
    <div
      data-look={preferences.popover_look}
      data-density="dynamic_island"
      data-palette={preferences.chart_palette}
      className="w-full h-screen pp-shell"
    >
      <div
        data-has-notch={hasNotch ? "true" : "false"}
        className={`di-frame di-frame--pill${islandAlert || pendingApproval ? " di-frame--alert" : ""}`}
      >
        <div className="di-body">
          <IslandNotchRow
            islandDotTone={islandDotTone}
            cpuCelsius={pillTelemetry.cpuCelsius}
            gpuCelsius={pillTelemetry.gpuCelsius}
            unit={unit}
            dustBlastSecs={effectiveDustBlastSecs}
            primaryFanRpm={pillTelemetry.primaryFanRpm}
            showFan={enabledFeatures.fans}
            showNetwork={enabledFeatures.network}
            cameraActive={cameraActive}
            micInUseBy={micInUseBy}
            micMuted={micMuted}
            watts={pillTelemetry.batteryWatts ?? pillExtras.packageWatts}
            usedGb={pillExtras.usedGb}
            rxBytesPerSec={pillExtras.rxBytesPerSec}
            agentCount={agentsCount}
            awakeStatus={enabledFeatures.awake ? awakeStatus : null}
            onClick={handleOpenPanelHere}
          />

          {pendingApproval ? (
            <IslandApprovalStrip request={pendingApproval} onResolve={handleResolveApproval} />
          ) : (
            islandAlert && <IslandAlertStrip alert={islandAlert} onClick={handleOpenPanelHere} />
          )}
        </div>
      </div>
    </div>
  );
}
