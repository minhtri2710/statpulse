import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ChevronUp, Command } from "lucide-react";
import { DEFAULT_PREFERENCES } from "./features/preferences/defaults";
import { filterEnabledTabs, resolveActiveTab } from "./features/preferences/featureFlags";
import { AppTab, TABS } from "./navigation";
import type { HistorySample, HistoryWindow } from "./services/thermalHistory";
import { extractHistorySample } from "./features/thermals/extractSample";
import { computeIslandDotTone } from "./features/island/dotTone";
import {
  canRenderIslandOverlay,
  resolveEscapeAction,
  resolveIslandHideRequest,
  shouldAutoRevealUpdateModal,
} from "./features/island/overlayPolicy";
import {
  extractPillExtrasSummary,
  extractPillTelemetrySummary,
  pillExtrasEqual,
  pillTelemetryEqual,
  sameAwakeStatus,
  type PillExtrasSummary,
  type PillTelemetrySummary,
} from "./features/island/pillSummary";
import { IslandAlertStrip } from "./features/island/IslandAlertStrip";
import { IslandApprovalStrip } from "./features/island/IslandApprovalStrip";
import { IslandNotchRow } from "./features/island/IslandNotchRow";
import { useIslandAlert } from "./features/island/useIslandAlert";
import { useFocusTimer } from "./features/useFocusTimer";
import { useAppUpdate } from "./features/updates/useAppUpdate";
import type {
  AgentHookStatus,
  ApplicationPreferenceChange,
  ApplicationPreferences,
  AwakeStatus,
  EnabledFeatures,
  HardwareTelemetrySnapshot,
  KeepAwakeRules,
  SystemExtrasSnapshot,
} from "./types";

const loadExpandedShell = () =>
  import("./features/shell/ExpandedShell").then((m) => ({ default: m.ExpandedShell }));
const ExpandedShell = lazy(loadExpandedShell);

const INITIAL_AWAKE_STATUS: AwakeStatus = {
  keep_awake_active: false,
  duration_seconds: null,
  remaining_seconds: null,
  assertions: [],
  rules: { while_on_ac: false, while_ports_active: false, while_ai_agents_active: false },
  auto_rule_reason: null,
};

const THERMAL_LOAD_LABELS = ["cool", "nominal", "warm", "hot"] as const;

function App() {
  const [preferences, setPreferences] = useState<ApplicationPreferences>(DEFAULT_PREFERENCES);
  const [prefsLoaded, setPrefsLoaded] = useState(false);
  const [preferencesError, setPreferencesError] = useState<string | null>(null);
  const prefsGenerationRef = useRef(0);

  const [activeTab, setActiveTab] = useState<AppTab>("home");
  const [cmdOpen, setCmdOpen] = useState(false);

  const [islandCollapsed, setIslandCollapsed] = useState(false);
  const [islandCollapsing, setIslandCollapsing] = useState(false);
  const [islandHasNotch, setIslandHasNotch] = useState(true);
  const hoverTimeoutRef = useRef<number | null>(null);
  const collapseAnimRef = useRef<number | null>(null);
  const justCollapsedAtRef = useRef<number>(0);
  const cmdOpenRef = useRef(false);
  const dismissIslandRef = useRef<() => void>(() => {});

  const [awakeStatus, setAwakeStatus] = useState<AwakeStatus>(INITIAL_AWAKE_STATUS);
  const [awakeError, setAwakeError] = useState<string | null>(null);
  const [agentHookStatus, setAgentHookStatus] = useState<AgentHookStatus | null>(null);
  const [dustBlastSecs, setDustBlastSecs] = useState<number>(0);
  const { focusRemainingSecs, focusTargetSecs, startFocusTimer: handleStartFocusTimer } =
    useFocusTimer();

  const [pillTelemetry, setPillTelemetry] = useState<PillTelemetrySummary>(() =>
    extractPillTelemetrySummary(null, "C"),
  );
  const [pillExtras, setPillExtras] = useState<PillExtrasSummary>(() =>
    extractPillExtrasSummary(null),
  );

  const latestTelemetryRef = useRef<HardwareTelemetrySnapshot | null>(null);
  const pendingSamplesRef = useRef<HistorySample[]>([]);
  const telemetrySinkRef = useRef<((snapshot: HardwareTelemetrySnapshot) => void) | null>(null);
  const lastCaptureMsRef = useRef<number | null>(null);
  const latestPillExtrasRef = useRef<SystemExtrasSnapshot | null>(null);
  const audioSyncSinkRef = useRef<((audio: SystemExtrasSnapshot["audio"]) => void) | null>(null);
  const netHistoryRef = useRef<{ rx: number; tx: number }[]>([]);
  const memHistoryRef = useRef<number[]>([]);
  const historyWindowRef = useRef<HistoryWindow>("2m");

  const islandCollapsedRef = useRef(false);
  const islandCollapsingRef = useRef(false);
  const isDynamicIslandRef = useRef(false);
  const updateVisibleRef = useRef(false);
  const updateInstallingRef = useRef(false);
  const pillInFlightRef = useRef(false);
  const awakeInFlightRef = useRef(false);
  const unitRef = useRef<"C" | "F">("C");

  const unit: "C" | "F" = preferences.temperature_unit === "celsius" ? "C" : "F";
  unitRef.current = unit;

  const update = useAppUpdate({
    canAutoReveal: () =>
      shouldAutoRevealUpdateModal({
        isDynamicIsland: isDynamicIslandRef.current,
        islandCollapsed: islandCollapsedRef.current,
        islandCollapsing: islandCollapsingRef.current,
      }),
  });
  const updateHide = update.hide;
  const handleUpdateInstallingChange = useCallback((installing: boolean) => {
    updateInstallingRef.current = installing;
  }, []);

  const { islandAlert, clearAlert: clearIslandAlert } = useIslandAlert();

  const isDynamicIsland = preferences.layout_density === "dynamic_island";
  const isCollapsedPill = isDynamicIsland && islandCollapsed;

  const enabledFeatures = preferences.enabled_features;
  const visibleTabs = useMemo(
    () => filterEnabledTabs(TABS, enabledFeatures),
    [enabledFeatures],
  );
  const enabledFeaturesRef = useRef<EnabledFeatures>(enabledFeatures);
  const visibleTabsRef = useRef(visibleTabs);

  const applyPillTelemetry = useCallback((snapshot: HardwareTelemetrySnapshot) => {
    const capturedAt = snapshot.captured_at_unix_ms;
    const lastCapture = lastCaptureMsRef.current;
    if (lastCapture !== null && capturedAt <= lastCapture) {
      if (lastCapture - capturedAt <= 60_000) return;
    }
    lastCaptureMsRef.current = capturedAt;
    latestTelemetryRef.current = snapshot;

    const nextSummary = extractPillTelemetrySummary(snapshot, unitRef.current);
    setPillTelemetry((prev) => (pillTelemetryEqual(prev, nextSummary) ? prev : nextSummary));

    if (telemetrySinkRef.current) {
      telemetrySinkRef.current(snapshot);
      return;
    }

    const sample = extractHistorySample(snapshot);
    if (sample) {
      pendingSamplesRef.current.push(sample);
      if (pendingSamplesRef.current.length > 120) {
        pendingSamplesRef.current = pendingSamplesRef.current.slice(-120);
      }
    }
  }, []);

  const refreshPillExtras = useCallback(async () => {
    if (pillInFlightRef.current) return;
    pillInFlightRef.current = true;
    try {
      const snap = await invoke<SystemExtrasSnapshot>("fetch_pill_extras");
      if (isDynamicIslandRef.current && islandCollapsedRef.current) {
        latestPillExtrasRef.current = snap;
        const nextSummary = extractPillExtrasSummary(snap);
        setPillExtras((prev) => (pillExtrasEqual(prev, nextSummary) ? prev : nextSummary));
      }
    } catch (error) {
      console.error("Pill extras fetch failed:", error);
    } finally {
      pillInFlightRef.current = false;
    }
  }, []);

  const refreshAwake = useCallback(async () => {
    if (awakeInFlightRef.current) return;
    awakeInFlightRef.current = true;
    try {
      const status = await invoke<AwakeStatus>("fetch_awake_status");
      setAwakeStatus((prev) => (sameAwakeStatus(prev, status) ? prev : status));
      setAwakeError(null);
    } catch (error) {
      setAwakeError(String(error));
    } finally {
      awakeInFlightRef.current = false;
    }
  }, []);

  const finishCollapse = useCallback(
    (nativeOp: () => void) => {
      if (hoverTimeoutRef.current !== null) {
        window.clearTimeout(hoverTimeoutRef.current);
        hoverTimeoutRef.current = null;
      }
      if (collapseAnimRef.current !== null) {
        window.clearTimeout(collapseAnimRef.current);
        collapseAnimRef.current = null;
      }
      clearIslandAlert();
      setCmdOpen(false);
      if (!updateInstallingRef.current) {
        updateHide();
      }
      justCollapsedAtRef.current = Date.now();
      islandCollapsingRef.current = true;
      setIslandCollapsing(true);
      collapseAnimRef.current = window.setTimeout(() => {
        islandCollapsingRef.current = false;
        islandCollapsedRef.current = true;
        setIslandCollapsing(false);
        setIslandCollapsed(true);
        nativeOp();
      }, 110);
    },
    [clearIslandAlert, updateHide],
  );

  const handleDismissIslandIntoNotch = useCallback(() => {
    finishCollapse(() => void invoke("dismiss_dynamic_island").catch(() => {}));
  }, [finishCollapse]);

  useEffect(() => {
    return () => {
      if (hoverTimeoutRef.current !== null) window.clearTimeout(hoverTimeoutRef.current);
      if (collapseAnimRef.current !== null) window.clearTimeout(collapseAnimRef.current);
    };
  }, []);

  useEffect(() => {
    dismissIslandRef.current = handleDismissIslandIntoNotch;
  }, [handleDismissIslandIntoNotch]);

  useEffect(() => {
    const nextSummary = extractPillTelemetrySummary(latestTelemetryRef.current, unit);
    setPillTelemetry((prev) => (pillTelemetryEqual(prev, nextSummary) ? prev : nextSummary));
  }, [unit]);

  useEffect(() => {
    let cancelled = false;
    let preferencesEventSeen = false;

    const unlistenPrefs = listen<ApplicationPreferences>("preferences-updated", (event) => {
      preferencesEventSeen = true;
      prefsGenerationRef.current += 1;
      if (!cancelled) {
        setPreferences(event.payload);
        setPrefsLoaded(true);
      }
    });

    invoke<ApplicationPreferences>("application_preferences")
      .then((prefs) => {
        if (cancelled) return;
        if (!preferencesEventSeen) {
          enabledFeaturesRef.current = prefs.enabled_features;
          setPreferences(prefs);
        }
        if (prefs.layout_density === "dynamic_island") {
          setIslandCollapsed(true);
          islandCollapsedRef.current = true;
          isDynamicIslandRef.current = true;
          void invoke("set_island_collapsed", { collapsed: true }).catch(() => {});
          void refreshPillExtras();
          if (prefs.enabled_features.awake) void refreshAwake();
        } else {
          void loadExpandedShell();
        }
        setPrefsLoaded(true);
      })
      .catch((error) => {
        console.error("Application preferences fetch failed:", error);
        if (!cancelled) setPrefsLoaded(true);
      });

    invoke<HardwareTelemetrySnapshot>("fetch_telemetry")
      .then((snapshot) => {
        if (!cancelled) applyPillTelemetry(snapshot);
      })
      .catch((error) => console.error("Hardware telemetry snapshot fetch failed:", error));

    const unlistenTelemetry = listen<HardwareTelemetrySnapshot>("telemetry-update", (event) => {
      if (!cancelled) applyPillTelemetry(event.payload);
    });
    const unlistenAwake = listen<AwakeStatus>("awake-status-updated", (event) => {
      if (!cancelled) {
        setAwakeStatus((prev) => (sameAwakeStatus(prev, event.payload) ? prev : event.payload));
      }
    });
    const unlistenDustBlast = listen<number>("dust-blast-tick", (event) => {
      if (!cancelled) setDustBlastSecs(event.payload);
    });
    const unlistenIslandSync = listen<boolean>("island-collapsed-sync", (event) => {
      if (cancelled) return;
      islandCollapsingRef.current = false;
      islandCollapsedRef.current = event.payload;
      setIslandCollapsing(false);
      setIslandCollapsed(event.payload);
      if (event.payload) {
        setCmdOpen(false);
        if (!updateInstallingRef.current) {
          updateHide();
        }
      }
    });
    const unlistenDisplayCtx = listen<{ has_notch: boolean; display_index: number }>(
      "island-display-context",
      (event) => {
        if (!cancelled) setIslandHasNotch(event.payload.has_notch);
      },
    );
    const unlistenIslandHideReq = listen<boolean>("island-request-hide", () => {
      if (cancelled) return;
      const outcome = resolveIslandHideRequest({
        cmdOpen: cmdOpenRef.current,
        updateVisible: updateVisibleRef.current,
        updateInstalling: updateInstallingRef.current,
      });
      if (outcome.closeCommandPalette) {
        setCmdOpen(false);
      }
      if (outcome.hideUpdateModal) {
        updateHide();
      }
      if (outcome.dismissIsland) {
        dismissIslandRef.current();
      }
    });
    const unlistenNavigateTab = listen<AppTab>("navigate-tab", (event) => {
      if (!cancelled) {
        setActiveTab(resolveActiveTab(event.payload, enabledFeaturesRef.current, "home"));
      }
    });
    const unlistenAudioSync = listen<SystemExtrasSnapshot["audio"]>(
      "audio-snapshot-updated",
      (event) => {
        if (cancelled) return;
        if (latestPillExtrasRef.current) {
          const updated = { ...latestPillExtrasRef.current, audio: event.payload };
          latestPillExtrasRef.current = updated;
          const nextSummary = extractPillExtrasSummary(updated);
          setPillExtras((prev) => (pillExtrasEqual(prev, nextSummary) ? prev : nextSummary));
        }
        audioSyncSinkRef.current?.(event.payload);
      },
    );
    invoke<AgentHookStatus>("fetch_agent_hook_status")
      .then((status) => {
        if (!cancelled) setAgentHookStatus(status);
      })
      .catch(() => {});
    const unlistenHooks = listen<AgentHookStatus>("agent-hooks-updated", (event) => {
      if (!cancelled) setAgentHookStatus(event.payload);
    });

    const onPillFocusOrVisible = () => {
      if (document.hidden) return;
      if (isDynamicIslandRef.current && islandCollapsedRef.current) {
        void refreshPillExtras();
      }
    };
    window.addEventListener("focus", onPillFocusOrVisible);
    document.addEventListener("visibilitychange", onPillFocusOrVisible);

    const pillExtrasInterval = window.setInterval(() => {
      if (document.hidden) return;
      if (isDynamicIslandRef.current && islandCollapsedRef.current) {
        void refreshPillExtras();
      }
    }, 3500);

    return () => {
      cancelled = true;
      window.removeEventListener("focus", onPillFocusOrVisible);
      document.removeEventListener("visibilitychange", onPillFocusOrVisible);
      unlistenPrefs.then((u) => u()).catch(() => {});
      unlistenTelemetry.then((u) => u()).catch(() => {});
      unlistenAwake.then((u) => u()).catch(() => {});
      unlistenDustBlast.then((u) => u()).catch(() => {});
      unlistenIslandSync.then((u) => u()).catch(() => {});
      unlistenDisplayCtx.then((u) => u()).catch(() => {});
      unlistenIslandHideReq.then((u) => u()).catch(() => {});
      unlistenNavigateTab.then((u) => u()).catch(() => {});
      unlistenAudioSync.then((u) => u()).catch(() => {});
      unlistenHooks.then((u) => u()).catch(() => {});
      window.clearInterval(pillExtrasInterval);
    };
  }, [applyPillTelemetry, refreshAwake, refreshPillExtras, updateHide]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.metaKey &&
        !e.shiftKey &&
        !e.altKey &&
        (e.key.toLowerCase() === "k" || e.key.toLowerCase() === "p")
      ) {
        e.preventDefault();
        setCmdOpen((v) => !v);
        return;
      }
      if (e.key === "Escape") {
        const action = resolveEscapeAction({
          cmdOpen: cmdOpenRef.current,
          updateVisible: updateVisibleRef.current,
          updateInstalling: updateInstallingRef.current,
          isDynamicIsland: isDynamicIslandRef.current,
          islandCollapsed: islandCollapsedRef.current,
        });
        if (action === "close_command_palette") {
          setCmdOpen(false);
        } else if (action === "hide_update_modal") {
          updateHide();
        } else if (action === "dismiss_island") {
          dismissIslandRef.current();
        } else if (action === "toggle_popover") {
          invoke("toggle_popover").catch(() => {});
        }
        return;
      }
      if (e.metaKey && !e.shiftKey && !e.altKey) {
        const idx = Number(e.key) - 1;
        const tabs = visibleTabsRef.current;
        if (idx >= 0 && idx < 9 && idx < tabs.length) {
          e.preventDefault();
          setActiveTab(tabs[idx].id);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [updateHide]);

  useEffect(() => {
    cmdOpenRef.current = cmdOpen;
  }, [cmdOpen]);

  useEffect(() => {
    updateVisibleRef.current = update.visible;
  }, [update.visible]);

  useEffect(() => {
    islandCollapsingRef.current = islandCollapsing;
  }, [islandCollapsing]);

  useEffect(() => {
    enabledFeaturesRef.current = enabledFeatures;
    visibleTabsRef.current = visibleTabs;
    setActiveTab((prev) => resolveActiveTab(prev, enabledFeatures, "home"));
  }, [enabledFeatures, visibleTabs]);

  useEffect(() => {
    islandCollapsedRef.current = islandCollapsed;
    isDynamicIslandRef.current = isDynamicIsland;
  }, [islandCollapsed, isDynamicIsland]);

  useEffect(() => {
    if (preferences.layout_density !== "dynamic_island") {
      islandCollapsedRef.current = false;
      islandCollapsingRef.current = false;
      setIslandCollapsed(false);
      setIslandCollapsing(false);
      clearIslandAlert();
    }
  }, [preferences.layout_density, clearIslandAlert]);

  const handleUpdatePreferences = useCallback(async (change: ApplicationPreferenceChange) => {
    try {
      await invoke<ApplicationPreferences>("update_application_preferences", { change });
      setPreferencesError(null);
    } catch (error) {
      setPreferencesError(String(error));
      const generation = prefsGenerationRef.current;
      invoke<ApplicationPreferences>("application_preferences")
        .then((prefs) => {
          if (prefsGenerationRef.current === generation) setPreferences(prefs);
        })
        .catch(() => {});
      console.error("Application preferences update failed:", error);
    }
  }, []);

  const handleClearPreferencesError = useCallback(() => {
    setPreferencesError(null);
  }, []);

  const handleSetKeepAwake = useCallback(
    async (enabled: boolean, durationSeconds: number | null) => {
      try {
        const updated = await invoke<AwakeStatus>("set_keep_awake", {
          enabled,
          durationSeconds,
        });
        setAwakeStatus((prev) => (sameAwakeStatus(prev, updated) ? prev : updated));
        setAwakeError(null);
      } catch (err) {
        setAwakeError(String(err));
      }
    },
    [],
  );

  const handleToggleKeepAwakeRule = useCallback(
    async (key: keyof KeepAwakeRules) => {
      const nextRules: KeepAwakeRules = {
        ...awakeStatus.rules,
        [key]: !awakeStatus.rules[key],
      };
      try {
        const updated = await invoke<AwakeStatus>("set_keep_awake_rules", { rules: nextRules });
        setAwakeStatus((prev) => (sameAwakeStatus(prev, updated) ? prev : updated));
        setAwakeError(null);
      } catch (err) {
        setAwakeError(String(err));
      }
    },
    [awakeStatus.rules],
  );

  const handleResolveApproval = useCallback(
    async (id: string, decision: "allow" | "deny" | "defer") => {
      try {
        const status = await invoke<AgentHookStatus>("resolve_agent_approval", { id, decision });
        setAgentHookStatus(status);
      } catch (err) {
        console.error("Approval resolution failed:", err);
      }
    },
    [],
  );

  const handleToggleIslandCollapsed = useCallback(
    async (next?: boolean) => {
      const target = next ?? !islandCollapsedRef.current;
      if (hoverTimeoutRef.current !== null) {
        window.clearTimeout(hoverTimeoutRef.current);
        hoverTimeoutRef.current = null;
      }
      if (collapseAnimRef.current !== null) {
        window.clearTimeout(collapseAnimRef.current);
        collapseAnimRef.current = null;
      }
      if (!target) {
        islandCollapsingRef.current = false;
        islandCollapsedRef.current = false;
        setIslandCollapsing(false);
        setIslandCollapsed(false);
        await invoke("set_island_collapsed", { collapsed: false }).catch(() => {});
      } else {
        finishCollapse(() =>
          void invoke("set_island_collapsed", { collapsed: true }).catch(() => {}),
        );
      }
    },
    [finishCollapse],
  );

  const handleNotchRowClick = useCallback(() => {
    if (islandCollapsedRef.current) {
      void handleToggleIslandCollapsed(false);
    } else {
      handleDismissIslandIntoNotch();
    }
  }, [handleToggleIslandCollapsed, handleDismissIslandIntoNotch]);

  const handleIslandMouseEnter = useCallback(() => {
    if (!isDynamicIslandRef.current) return;
    if (hoverTimeoutRef.current !== null) {
      window.clearTimeout(hoverTimeoutRef.current);
      hoverTimeoutRef.current = null;
    }
    if (
      islandCollapsedRef.current &&
      !islandCollapsingRef.current &&
      Date.now() - justCollapsedAtRef.current > 400
    ) {
      void loadExpandedShell();
      hoverTimeoutRef.current = window.setTimeout(() => {
        void handleToggleIslandCollapsed(false);
      }, 110);
    }
  }, [handleToggleIslandCollapsed]);

  const handleIslandMouseLeave = useCallback(() => {
    if (hoverTimeoutRef.current !== null) {
      window.clearTimeout(hoverTimeoutRef.current);
      hoverTimeoutRef.current = null;
    }
  }, []);

  const handleToggleCmd = useCallback(() => setCmdOpen((v) => !v), []);

  const expandedNotchRight = useMemo(
    () =>
      islandCollapsed ? undefined : (
        <div className="flex items-center justify-end gap-1 shrink-0">
          <button
            type="button"
            onClick={handleToggleCmd}
            className="di-pill px-1.5"
            title="Command Palette (⌘K)"
          >
            <Command className="w-2.5 h-2.5" />
          </button>
          <button
            type="button"
            onClick={handleDismissIslandIntoNotch}
            className="di-pill px-1.5"
            title="Collapse Detail Panel"
          >
            <ChevronUp className="w-3 h-3" />
          </button>
        </div>
      ),
    [islandCollapsed, handleToggleCmd, handleDismissIslandIntoNotch],
  );

  const canShowOverlays = canRenderIslandOverlay({
    isDynamicIsland,
    islandCollapsed,
    islandCollapsing,
  });

  const thermalLoad = THERMAL_LOAD_LABELS[pillTelemetry.thermalTier];
  const agentCount = enabledFeatures.agents ? pillExtras.agentCount : 0;
  const cameraActive = enabledFeatures.volume && pillExtras.cameraActive;
  const effectiveDustBlastSecs = enabledFeatures.fans ? dustBlastSecs : 0;
  const effectiveMicInUseBy = enabledFeatures.volume ? pillExtras.micInUseBy : null;
  const effectiveMicMuted = enabledFeatures.volume && pillExtras.micMuted;
  const effectiveAwakeStatus = enabledFeatures.awake ? awakeStatus : null;
  const effectiveFocusRemainingSecs = enabledFeatures.awake ? focusRemainingSecs : null;

  const islandDotTone = computeIslandDotTone(
    effectiveDustBlastSecs,
    cameraActive,
    pillTelemetry.cpuCelsius,
    agentCount,
  );

  const pendingApproval = enabledFeatures.agents
    ? (agentHookStatus?.pending_approvals[0] ?? null)
    : null;

  const handleAlertClick = useCallback(() => {
    if (!islandAlert) return;
    const targetTab = islandAlert.tab;
    clearIslandAlert();
    if (targetTab) {
      setActiveTab(resolveActiveTab(targetTab, enabledFeaturesRef.current, "home"));
    }
    if (islandCollapsedRef.current) {
      void handleToggleIslandCollapsed(false);
    }
  }, [islandAlert, clearIslandAlert, handleToggleIslandCollapsed]);

  const expandedShellNode = prefsLoaded && !isCollapsedPill && (
    <Suspense fallback={null}>
      <ExpandedShell
        preferences={preferences}
        preferencesError={preferencesError}
        onClearPreferencesError={handleClearPreferencesError}
        onUpdatePreferences={handleUpdatePreferences}
        activeTab={activeTab}
        setActiveTab={setActiveTab}
        visibleTabs={visibleTabs}
        cmdOpen={cmdOpen}
        setCmdOpen={setCmdOpen}
        isDynamicIsland={isDynamicIsland}
        islandCollapsed={islandCollapsed}
        onToggleIslandCollapsed={handleToggleIslandCollapsed}
        canShowOverlays={canShowOverlays}
        update={update}
        onUpdateInstallingChange={handleUpdateInstallingChange}
        awakeStatus={awakeStatus}
        awakeError={awakeError}
        refreshAwake={refreshAwake}
        onSetKeepAwake={handleSetKeepAwake}
        onToggleKeepAwakeRule={handleToggleKeepAwakeRule}
        focusRemainingSecs={focusRemainingSecs}
        focusTargetSecs={focusTargetSecs}
        onStartFocusTimer={handleStartFocusTimer}
        agentHookStatus={agentHookStatus}
        setAgentHookStatus={setAgentHookStatus}
        onResolveApproval={handleResolveApproval}
        dustBlastSecs={dustBlastSecs}
        setDustBlastSecs={setDustBlastSecs}
        latestTelemetryRef={latestTelemetryRef}
        pendingSamplesRef={pendingSamplesRef}
        telemetrySinkRef={telemetrySinkRef}
        latestPillExtrasRef={latestPillExtrasRef}
        audioSyncSinkRef={audioSyncSinkRef}
        netHistoryRef={netHistoryRef}
        memHistoryRef={memHistoryRef}
        historyWindowRef={historyWindowRef}
      />
    </Suspense>
  );

  return (
    <div
      data-look={preferences.popover_look}
      data-density={preferences.layout_density}
      data-palette={preferences.chart_palette}
      data-thermal-load={thermalLoad}
      className="w-full h-screen pp-shell"
    >
      {!prefsLoaded ? null : isDynamicIsland ? (
        <div
          data-has-notch={islandHasNotch ? "true" : "false"}
          className={`di-frame ${
            islandCollapsing
              ? "di-frame--collapsing"
              : islandCollapsed
                ? `di-frame--pill${pendingApproval || islandAlert ? " di-frame--alert" : ""}`
                : "di-frame--expanded"
          }`}
          onMouseEnter={handleIslandMouseEnter}
          onMouseLeave={handleIslandMouseLeave}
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
              micInUseBy={effectiveMicInUseBy}
              micMuted={effectiveMicMuted}
              watts={pillTelemetry.batteryWatts ?? pillExtras.packageWatts}
              usedGb={pillExtras.usedGb}
              rxBytesPerSec={pillExtras.rxBytesPerSec}
              agentCount={agentCount}
              awakeStatus={effectiveAwakeStatus}
              focusRemainingSecs={effectiveFocusRemainingSecs}
              onClick={handleNotchRowClick}
              title={islandCollapsed ? "Click to open detail panel" : "Click to collapse"}
              rightContent={expandedNotchRight}
            />

            {!islandCollapsing && pendingApproval ? (
              <IslandApprovalStrip request={pendingApproval} onResolve={handleResolveApproval} />
            ) : (
              !islandCollapsing &&
              islandAlert && <IslandAlertStrip alert={islandAlert} onClick={handleAlertClick} />
            )}

            {expandedShellNode}
          </div>
        </div>
      ) : (
        expandedShellNode
      )}
    </div>
  );
}

export default App;
