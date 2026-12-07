import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Header, NavigationRail } from "./features/shell/Header";
import { DEFAULT_PREFERENCES } from "./features/preferences/defaults";
import { filterEnabledTabs, resolveActiveTab } from "./features/preferences/featureFlags";
import { CURRENT_VERSION } from "./features/updates/updater";
import { AppTab, TABS, getTabBadge } from "./navigation";
import { POLICY_MODES } from "./features/thermals/policyModes";
import { formatDuration } from "./services/format";
import { effectiveMicShortcutLabel } from "./services/shortcutKeymap";
import { unwrapTelemetry } from "./features/thermals/display";
import { computeIslandDotTone } from "./features/island/dotTone";
import { sameAwakeStatus } from "./features/island/pillSummary";
import {
  canRenderIslandOverlay,
  resolveEscapeAction,
  resolveIslandHideRequest,
  shouldAutoRevealUpdateModal,
} from "./features/island/overlayPolicy";
import { useFocusTimer } from "./features/useFocusTimer";
import { type ActionFeedback, useTransientValue } from "./features/useTransient";
import { useTelemetryHistory } from "./features/thermals/useTelemetryHistory";
import { useAppUpdate } from "./features/updates/useAppUpdate";
import { useProcessList } from "./features/processes/useProcessList";
import { usePortList } from "./features/ports/usePortList";
import { useSystemTools } from "./features/system/useSystemTools";
import { IslandAlertStrip } from "./features/island/IslandAlertStrip";
import { IslandApprovalStrip } from "./features/island/IslandApprovalStrip";
import { IslandNotchRow } from "./features/island/IslandNotchRow";
import { useIslandAlert } from "./features/island/useIslandAlert";
import {
  AgentHookStatus,
  AlertPreferences,
  ApplicationPreferenceChange,
  ApplicationPreferences,
  AutoThermalTriggers,
  AwakeStatus,
  ChargeControlState,
  ChargeLimitPreferences,
  DevicesSnapshot,
  EnabledFeatures,
  HardwareTelemetrySnapshot,
  KeepAwakeRules,
  NowPlayingItem,
  SystemExtrasSnapshot,
  ThermalPolicyMode,
  ThermalPolicySettings,
  ThermalRule,
} from "./types";
import {
  ChevronUp,
  Coffee,
  Command,
  Mic,
  MicOff,
  Music,
  Pause,
  Play,
  ShieldCheck,
  Sparkles,
  Timer,
  Wind,
} from "lucide-react";

// Tab views and modals load on first use so the collapsed Dynamic Island pill
// does not parse the dashboard code at startup.
const CommandPalette = lazy(() =>
  import("./features/command-palette/CommandPalette").then((m) => ({ default: m.CommandPalette })),
);
const SettingsModal = lazy(() =>
  import("./features/preferences/SettingsModal").then((m) => ({ default: m.SettingsModal })),
);
const DesignStudioModal = lazy(() =>
  import("./features/preferences/DesignStudioModal").then((m) => ({
    default: m.DesignStudioModal,
  })),
);
const UpdateModal = lazy(() =>
  import("./features/updates/UpdateModal").then((m) => ({ default: m.UpdateModal })),
);
const HomeView = lazy(() =>
  import("./features/overview/HomeView").then((m) => ({ default: m.HomeView })),
);
const FansView = lazy(() =>
  import("./features/thermals/FansView").then((m) => ({ default: m.FansView })),
);
const SystemView = lazy(() =>
  import("./features/system/SystemView").then((m) => ({ default: m.SystemView })),
);
const AppsView = lazy(() =>
  import("./features/processes/AppsView").then((m) => ({ default: m.AppsView })),
);
const NetworkView = lazy(() =>
  import("./features/network/NetworkView").then((m) => ({ default: m.NetworkView })),
);
const DevicesView = lazy(() =>
  import("./features/devices/DevicesView").then((m) => ({ default: m.DevicesView })),
);
const VolumeView = lazy(() =>
  import("./features/audio/VolumeView").then((m) => ({ default: m.VolumeView })),
);
const PortsView = lazy(() =>
  import("./features/ports/PortsView").then((m) => ({ default: m.PortsView })),
);
const AgentsView = lazy(() =>
  import("./features/agents/AgentsView").then((m) => ({ default: m.AgentsView })),
);
const AwakeView = lazy(() =>
  import("./features/awake/AwakeView").then((m) => ({ default: m.AwakeView })),
);

function App() {
  const [extras, setExtras] = useState<SystemExtrasSnapshot | null>(null);
  const [netHistory, setNetHistory] = useState<{ rx: number; tx: number }[]>([]);
  const [memHistory, setMemHistory] = useState<number[]>([]);
  const [devices, setDevices] = useState<DevicesSnapshot | null>(null);
  const [loadingDevices, setLoadingDevices] = useState(false);
  const [chargeControl, setChargeControl] = useState<ChargeControlState | null>(null);
  const [powerMode, setPowerMode] = useState<string>("auto");
  const [agentHookStatus, setAgentHookStatus] = useState<AgentHookStatus | null>(null);
  const [installingHooks, setInstallingHooks] = useState(false);
  const [showHealthReport, setShowHealthReport] = useState(false);

  const [cmdOpen, setCmdOpen] = useState(false);

  const [thermalPolicy, setThermalPolicy] = useState<ThermalPolicySettings>({
    mode: "system_auto",
    rules: [],
  });
  const [activeTab, setActiveTab] = useState<AppTab>("home");

  const [islandCollapsed, setIslandCollapsed] = useState(false);
  const [islandCollapsing, setIslandCollapsing] = useState(false);
  const [islandHasNotch, setIslandHasNotch] = useState(true);
  const hoverTimeoutRef = useRef<number | null>(null);
  const collapseAnimRef = useRef<number | null>(null);
  const justCollapsedAtRef = useRef<number>(0);
  const cmdOpenRef = useRef(false);
  const dismissIslandRef = useRef<() => void>(() => {});

  const [awakeStatus, setAwakeStatus] = useState<AwakeStatus>({
    keep_awake_active: false,
    duration_seconds: null,
    remaining_seconds: null,
    assertions: [],
    rules: { while_on_ac: false, while_ports_active: false, while_ai_agents_active: false },
    auto_rule_reason: null,
  });
  const [awakeError, setAwakeError] = useState<string | null>(null);

  const [policyError, setPolicyError] = useState<string | null>(null);
  const [dustBlastSecs, setDustBlastSecs] = useState<number>(0);
  const [preferences, setPreferences] = useState<ApplicationPreferences>(DEFAULT_PREFERENCES);
  const { focusRemainingSecs, focusTargetSecs, startFocusTimer: handleStartFocusTimer } =
    useFocusTimer();
  const [preferencesError, setPreferencesError] = useState<string | null>(null);
  const [shellFeedback, flashShellFeedback] = useTransientValue<ActionFeedback>(4000);
  const prefsGenerationRef = useRef(0);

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

  const isDynamicIsland = preferences.layout_density === "dynamic_island";
  const isCollapsedPill = isDynamicIsland && islandCollapsed;

  const {
    telemetry,
    windowedHistory,
    historyWindow,
    setHistoryWindow,
    recordSnapshot,
    recordedCount,
    sessionComparison,
    toggleRecording,
    exportHistory,
    sessionExportMsg,
  } = useTelemetryHistory(isCollapsedPill);

  const extrasInFlightRef = useRef(false);
  const pillInFlightRef = useRef(false);
  const pendingFullExtrasRef = useRef(false);
  // Whether the dashboard (rather than the mini pill) owns extras data; a late
  // pill reply must never overwrite expanded full-history state.
  const expandedExtrasRef = useRef(true);
  const islandCollapsedRef = useRef(false);
  const islandCollapsingRef = useRef(false);
  const isDynamicIslandRef = useRef(false);
  const updateVisibleRef = useRef(false);
  const updateInstallingRef = useRef(false);
  const activeTabRef = useRef<AppTab>(activeTab);
  const keepAwakeActiveRef = useRef(awakeStatus.keep_awake_active);
  const enabledFeatures = preferences.enabled_features;
  const visibleTabs = useMemo(
    () => filterEnabledTabs(TABS, enabledFeatures),
    [enabledFeatures],
  );
  const enabledFeaturesRef = useRef<EnabledFeatures>(enabledFeatures);
  const visibleTabsRef = useRef(visibleTabs);
  const prevEnabledFeaturesRef = useRef<EnabledFeatures>(enabledFeatures);

  const refreshExtras = useCallback(async () => {
    if (pillInFlightRef.current) {
      // A pill fetch is outstanding; run at most one full refresh after it
      // settles instead of dropping the expanded request forever.
      pendingFullExtrasRef.current = true;
      return;
    }
    if (extrasInFlightRef.current) return;
    extrasInFlightRef.current = true;
    try {
      const snap = await invoke<SystemExtrasSnapshot>("fetch_system_extras");
      setExtras(snap);
      setNetHistory((prev) => [
        ...prev.slice(-30),
        { rx: snap.network.rx_bytes_per_sec, tx: snap.network.tx_bytes_per_sec },
      ]);
      setMemHistory((prev) => [...prev.slice(-30), snap.memory.used_gb]);
    } catch (error) {
      console.error("System extras fetch failed:", error);
    } finally {
      extrasInFlightRef.current = false;
    }
  }, []);

  const refreshPillExtras = useCallback(async () => {
    if (extrasInFlightRef.current || pillInFlightRef.current) return;
    pillInFlightRef.current = true;
    try {
      const snap = await invoke<SystemExtrasSnapshot>("fetch_pill_extras");
      if (!expandedExtrasRef.current) {
        setExtras(snap);
      }
    } catch (error) {
      console.error("Pill extras fetch failed:", error);
    } finally {
      pillInFlightRef.current = false;
      if (pendingFullExtrasRef.current) {
        pendingFullExtrasRef.current = false;
        if (expandedExtrasRef.current && !document.hidden) {
          void refreshExtras();
        }
      }
    }
  }, [refreshExtras]);

  const {
    ports,
    portSearch,
    setPortSearch,
    copiedPort,
    portsError,
    stackFeedback,
    httpProbes,
    probingPorts,
    refreshPorts,
    probeHttpPorts,
    copyPortUrl,
    stopProjectStack,
  } = usePortList(refreshExtras);

  const refreshAfterSignal = useCallback(() => {
    void refreshPorts();
    void refreshExtras();
    invoke<HardwareTelemetrySnapshot>("fetch_telemetry")
      .then(recordSnapshot)
      .catch(() => {});
  }, [refreshPorts, refreshExtras, recordSnapshot]);

  const {
    appSearch,
    setAppSearch,
    appSort,
    setAppSort,
    expandedAppName,
    setExpandedAppName,
    processInspections,
    inspectingPid,
    actionFeedback,
    setActionFeedback,
    inspectProcess,
    terminateProcess,
    togglePauseProcess,
    cleanupOrphans,
  } = useProcessList(refreshAfterSignal);

  const systemTools = useSystemTools(setExtras, refreshExtras, extras);
  const { islandAlert, clearAlert: clearIslandAlert } = useIslandAlert();

  const awakeInFlightRef = useRef(false);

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

  const devicesInFlightRef = useRef(false);

  const refreshDevices = useCallback(async () => {
    if (devicesInFlightRef.current) return;
    devicesInFlightRef.current = true;
    setLoadingDevices(true);
    try {
      const [snap, chargeRes, powerRes] = await Promise.all([
        invoke<DevicesSnapshot>("fetch_devices_snapshot"),
        invoke<ChargeControlState>("fetch_charge_control_status").catch(() => null),
        invoke<string>("fetch_macos_power_mode").catch(() => null),
      ]);
      setDevices(snap);
      if (chargeRes) setChargeControl(chargeRes);
      if (powerRes) setPowerMode(powerRes);
    } catch (error) {
      console.error("Devices fetch failed:", error);
    } finally {
      devicesInFlightRef.current = false;
      setLoadingDevices(false);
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
    let cancelled = false;
    // Any preferences-updated event that lands before the bootstrap reply is
    // newer than that reply; the fetch result must not roll it back.
    let preferencesEventSeen = false;
    const unlistenPrefs = listen<ApplicationPreferences>("preferences-updated", (event) => {
      preferencesEventSeen = true;
      prefsGenerationRef.current += 1;
      if (!cancelled) setPreferences(event.payload);
    });
    invoke<ApplicationPreferences>("application_preferences")
      .then((prefs) => {
        if (cancelled || preferencesEventSeen) return;
        enabledFeaturesRef.current = prefs.enabled_features;
        setPreferences(prefs);
        if (prefs.layout_density === "dynamic_island") {
          setIslandCollapsed(true);
          islandCollapsedRef.current = true;
          isDynamicIslandRef.current = true;
          void invoke("set_island_collapsed", { collapsed: true }).catch(() => {});
          void refreshPillExtras();
          if (prefs.enabled_features.awake) void refreshAwake();
        } else {
          if (prefs.enabled_features.ports) void refreshPorts();
          if (prefs.enabled_features.awake) void refreshAwake();
          void refreshExtras();
          if (prefs.enabled_features.devices) void refreshDevices();
        }
      })
      .catch((error) => console.error("Application preferences fetch failed:", error));
    invoke<ThermalPolicySettings>("thermal_policy_settings")
      .then((settings) => {
        if (!cancelled) setThermalPolicy(settings);
      })
      .catch((error) => console.error("Thermal policy settings fetch failed:", error));
    const unlistenPolicy = listen<ThermalPolicySettings>("thermal-policy-updated", (event) => {
      if (!cancelled) setThermalPolicy(event.payload);
    });
    const unlistenAwake = listen<AwakeStatus>("awake-status-updated", (event) => {
      if (!cancelled) setAwakeStatus(event.payload);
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
        if (!cancelled) {
          setExtras((prev) => (prev ? { ...prev, audio: event.payload } : prev));
        }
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

    const onFocusOrVisible = () => {
      if (document.hidden) return;
      if (isDynamicIslandRef.current && islandCollapsedRef.current) {
        void refreshPillExtras();
        return;
      }
      void refreshExtras();
      if (enabledFeaturesRef.current.ports) void refreshPorts();
      if (enabledFeaturesRef.current.awake) void refreshAwake();
    };
    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);

    let slowTick = 0;
    const extrasInterval = window.setInterval(() => {
      if (document.hidden) return;
      if (isDynamicIslandRef.current && islandCollapsedRef.current) {
        void refreshPillExtras();
        return;
      }
      slowTick = (slowTick + 1) % 4;
      void refreshExtras();
      if (
        enabledFeaturesRef.current.ports &&
        (activeTabRef.current === "home" || activeTabRef.current === "ports" || slowTick === 0)
      ) {
        void refreshPorts();
      }
      if (
        enabledFeaturesRef.current.awake &&
        (activeTabRef.current === "awake" ||
          keepAwakeActiveRef.current ||
          slowTick === 0)
      ) {
        void refreshAwake();
      }
    }, 3500);

    const devicesInterval = window.setInterval(() => {
      if (document.hidden) return;
      if (isDynamicIslandRef.current && islandCollapsedRef.current) return;
      if (enabledFeaturesRef.current.devices && activeTabRef.current === "devices") {
        void refreshDevices();
      }
    }, 18000);

    return () => {
      cancelled = true;
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
      unlistenPrefs.then((unlisten) => unlisten()).catch(() => {});
      unlistenPolicy.then((unlisten) => unlisten()).catch(() => {});
      unlistenAwake.then((unlisten) => unlisten()).catch(() => {});
      unlistenDustBlast.then((unlisten) => unlisten()).catch(() => {});
      unlistenIslandSync.then((unlisten) => unlisten()).catch(() => {});
      unlistenDisplayCtx.then((unlisten) => unlisten()).catch(() => {});
      unlistenIslandHideReq.then((unlisten) => unlisten()).catch(() => {});
      unlistenNavigateTab.then((unlisten) => unlisten()).catch(() => {});
      unlistenAudioSync.then((unlisten) => unlisten()).catch(() => {});
      unlistenHooks.then((unlisten) => unlisten()).catch(() => {});
      window.clearInterval(extrasInterval);
      window.clearInterval(devicesInterval);
    };
  }, [refreshPorts, refreshAwake, refreshExtras, refreshPillExtras, refreshDevices, clearIslandAlert, updateHide]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey && !e.shiftKey && !e.altKey && (e.key.toLowerCase() === "k" || e.key.toLowerCase() === "p")) {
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

  const handleEnableHelper = async () => {
    try {
      await invoke("install_fan_actuation_helper");
      const updated = await invoke<HardwareTelemetrySnapshot>("fetch_telemetry");
      recordSnapshot(updated);
      setPolicyError(null);
    } catch (err) {
      setPolicyError(String(err));
    }
  };

  const handleSetFanSpeed = async (fanId: number, rpm: number) => {
    try {
      await invoke("set_fan_speed", { fanId, rpm });
    } catch (err) {
      setPolicyError(String(err));
    }
  };

  const handleSetFanMode = async (fanId: number, mode: "auto" | "manual", rpm?: number) => {
    try {
      await invoke("set_fan_mode", { fanId, mode, rpm });
    } catch (err) {
      setPolicyError(String(err));
    }
  };

  const handleHideWindow = () => {
    invoke("toggle_popover").catch(() => {});
  };

  const handleUpdatePreferences = async (change: ApplicationPreferenceChange) => {
    try {
      await invoke<ApplicationPreferences>("update_application_preferences", {
        change,
      });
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
  };

  const handleSelectPolicyMode = async (mode: ThermalPolicyMode) => {
    try {
      const updated = await invoke<ThermalPolicySettings>("select_thermal_policy_mode", { mode });
      setThermalPolicy(updated);
      setPolicyError(null);
    } catch (error) {
      setPolicyError(String(error));
      console.error("Select Thermal policy mode failed:", error);
    }
  };

  const handleCyclePolicy = () => {
    const idx = POLICY_MODES.findIndex((mode) => mode.id === thermalPolicy.mode);
    const next = POLICY_MODES[(idx + 1) % POLICY_MODES.length].id;
    void handleSelectPolicyMode(next);
  };

  const handleSaveRule = async (rule: ThermalRule) => {
    try {
      const updated = await invoke<ThermalPolicySettings>("upsert_thermal_rule", { rule });
      setThermalPolicy(updated);
      setPolicyError(null);
    } catch (error) {
      setPolicyError(String(error));
      console.error("Save Thermal rule failed:", error);
    }
  };

  const handleDeleteRule = async (ruleId: string) => {
    try {
      const updated = await invoke<ThermalPolicySettings>("delete_thermal_rule", { ruleId });
      setThermalPolicy(updated);
      setPolicyError(null);
    } catch (error) {
      setPolicyError(String(error));
      console.error("Delete Thermal rule failed:", error);
    }
  };

  const handleBundleImported = () => {
    setPreferencesError(null);
    setPolicyError(null);
  };

  const handleSetKeepAwake = async (enabled: boolean, durationSeconds: number | null) => {
    try {
      const updated = await invoke<AwakeStatus>("set_keep_awake", {
        enabled,
        durationSeconds,
      });
      setAwakeStatus(updated);
      setAwakeError(null);
    } catch (err) {
      setAwakeError(String(err));
    }
  };

  const handleToggleKeepAwakeRule = async (key: keyof KeepAwakeRules) => {
    const nextRules: KeepAwakeRules = {
      ...awakeStatus.rules,
      [key]: !awakeStatus.rules[key],
    };
    try {
      const updated = await invoke<AwakeStatus>("set_keep_awake_rules", { rules: nextRules });
      setAwakeStatus(updated);
      setAwakeError(null);
    } catch (err) {
      setAwakeError(String(err));
    }
  };

  const handleRevealInFinder = async (path: string) => {
    try {
      await invoke("reveal_in_finder", { path });
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleOpenInEditor = async (path: string) => {
    try {
      await invoke<string>("open_in_editor", { path, editor: null });
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleUpdateAudio = async (
    outputVolume: number | null,
    inputVolume: number | null,
    muted: boolean | null,
  ) => {
    try {
      const updated = await invoke<SystemExtrasSnapshot["audio"]>("update_audio_volume", {
        outputVolume,
        inputVolume,
        muted,
      });
      setExtras((prev) => (prev ? { ...prev, audio: updated } : prev));
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleSetAudioDevice = async (deviceId: number, kind: "output" | "input") => {
    try {
      const updated = await invoke<SystemExtrasSnapshot["audio"]>("set_audio_device", {
        deviceId,
        kind,
      });
      setExtras((prev) => (prev ? { ...prev, audio: updated } : prev));
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleToggleMicMute = async () => {
    try {
      const updated = await invoke<SystemExtrasSnapshot["audio"]>("toggle_mic_mute");
      setExtras((prev) => (prev ? { ...prev, audio: updated } : prev));
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleSetAppAudioVolume = async (
    pid: number,
    objectId: number,
    volume: number,
    muted: boolean,
  ) => {
    try {
      const updated = await invoke<SystemExtrasSnapshot["audio"]>("set_app_audio_volume", {
        pid,
        objectId,
        volume,
        muted,
      });
      setExtras((prev) => (prev ? { ...prev, audio: updated } : prev));
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleTriggerChargeTopUp = async (enabled: boolean) => {
    try {
      const next = await invoke<ChargeControlState>("trigger_charge_top_up", { enabled });
      setChargeControl(next);
      flashShellFeedback({
        kind: "ok",
        text: enabled ? "Battery Top Up to 100% enabled for this charge." : "Charge Limit resumed.",
      });
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleSetPowerMode = async (mode: "low" | "auto" | "high") => {
    try {
      const actual = await invoke<string>("set_macos_power_mode", { mode });
      setPowerMode(actual);
      setChargeControl((prev) => (prev ? { ...prev, power_mode: actual } : prev));
      flashShellFeedback({ kind: "ok", text: `macOS Power Mode set to ${actual.toUpperCase()}.` });
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleResolveApproval = async (id: string, decision: "allow" | "deny" | "defer") => {
    try {
      const status = await invoke<AgentHookStatus>("resolve_agent_approval", { id, decision });
      setAgentHookStatus(status);
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  };

  const handleInstallClaudeHooks = async (enable: boolean) => {
    setInstallingHooks(true);
    try {
      const status = await invoke<AgentHookStatus>("install_claude_hooks", { enable });
      setAgentHookStatus(status);
      flashShellFeedback({
        kind: "ok",
        text: enable
          ? "Installed Claude Code live hooks (~/.claude/settings.json)."
          : "Removed StatPulse hooks from ~/.claude/settings.json.",
      });
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    } finally {
      setInstallingHooks(false);
    }
  };

  const handleStartDustBlast = async () => {
    try {
      await invoke("start_fan_dust_blast");
      setDustBlastSecs(15);
      setPolicyError(null);
    } catch (err) {
      setPolicyError(String(err));
    }
  };

  const handleCancelDustBlast = async () => {
    try {
      await invoke("cancel_fan_dust_blast");
      setDustBlastSecs(0);
      setPolicyError(null);
    } catch (err) {
      setPolicyError(String(err));
    }
  };

  const handleMediaControl = useCallback(
    async (action: "play_pause" | "next" | "previous") => {
      try {
        const nextNowPlaying = await invoke<NowPlayingItem | null>("control_media_playback", {
          action,
        });
        setExtras((prev) =>
          prev
            ? {
                ...prev,
                audio: {
                  ...prev.audio,
                  now_playing: nextNowPlaying,
                },
              }
            : prev,
        );
      } catch (err) {
        flashShellFeedback({ kind: "err", text: String(err) });
      }
    },
    [flashShellFeedback],
  );

  const handleToggleIslandCollapsed = useCallback(
    async (next?: boolean) => {
      const target = next ?? !islandCollapsed;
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
    [finishCollapse, islandCollapsed],
  );

  const handleNotchRowClick = useCallback(() => {
    if (islandCollapsed) {
      void handleToggleIslandCollapsed(false);
    } else {
      handleDismissIslandIntoNotch();
    }
  }, [islandCollapsed, handleToggleIslandCollapsed, handleDismissIslandIntoNotch]);

  const temperatures = unwrapTelemetry(telemetry?.temperatures);
  const sensors = temperatures?.sensors ?? [];
  const fans = unwrapTelemetry(telemetry?.fans) ?? [];
  const battery = unwrapTelemetry(telemetry?.battery);
  const processes = unwrapTelemetry(telemetry?.top_processes) ?? [];
  const fanActuationStatus = telemetry?.fan_actuation_status ?? "not_registered";
  const hasSmcAccess = temperatures !== null;
  const unit = preferences.temperature_unit === "celsius" ? "C" : "F";

  const cpuCelsius = temperatures?.cpu_celsius ?? null;
  const gpuCelsius = temperatures?.gpu_celsius ?? null;
  const thermalLoad =
    cpuCelsius === null || cpuCelsius < 55
      ? "cool"
      : cpuCelsius < 70
        ? "nominal"
        : cpuCelsius < 85
          ? "warm"
          : "hot";

  const packageWatts = extras?.silicon_power.package_watts || battery?.power_watts || 0;
  const agents = enabledFeatures.agents ? (extras?.agents ?? []) : [];
  const cameraActive = enabledFeatures.volume && Boolean(extras?.audio.camera_in_use);
  const effectiveDustBlastSecs = enabledFeatures.fans ? dustBlastSecs : 0;
  const effectiveMicInUseBy = enabledFeatures.volume ? (extras?.audio.mic_in_use_by ?? null) : null;
  const effectiveMicMuted = enabledFeatures.volume && (extras?.audio.input_muted ?? false);
  const effectiveAwakeStatus = enabledFeatures.awake ? awakeStatus : null;
  const effectiveFocusRemainingSecs = enabledFeatures.awake ? focusRemainingSecs : null;
  const micShortcutLabel = effectiveMicShortcutLabel(preferences);

  const islandDotTone = computeIslandDotTone(
    effectiveDustBlastSecs,
    cameraActive,
    cpuCelsius,
    agents.length,
  );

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

    const prev = prevEnabledFeaturesRef.current;
    prevEnabledFeaturesRef.current = enabledFeatures;
    const turnedOnAny = (Object.keys(enabledFeatures) as (keyof EnabledFeatures)[]).some(
      (k) => enabledFeatures[k] && !prev[k],
    );
    if (turnedOnAny) {
      void refreshExtras();
      if (enabledFeatures.ports && !prev.ports) void refreshPorts();
      if (enabledFeatures.awake && !prev.awake) void refreshAwake();
      if (enabledFeatures.devices && !prev.devices) void refreshDevices();
    }
  }, [enabledFeatures, visibleTabs, refreshExtras, refreshPorts, refreshAwake, refreshDevices]);

  useEffect(() => {
    activeTabRef.current = activeTab;
    if (activeTab === "ports" && enabledFeatures.ports) void refreshPorts();
    else if (activeTab === "awake" && enabledFeatures.awake) void refreshAwake();
    else if (activeTab === "devices" && enabledFeatures.devices) void refreshDevices();
  }, [activeTab, enabledFeatures.ports, enabledFeatures.awake, enabledFeatures.devices, refreshPorts, refreshAwake, refreshDevices]);

  useEffect(() => {
    keepAwakeActiveRef.current = awakeStatus.keep_awake_active;
  }, [awakeStatus.keep_awake_active]);

  useEffect(() => {
    islandCollapsedRef.current = islandCollapsed;
    isDynamicIslandRef.current = isDynamicIsland;
    expandedExtrasRef.current = !(isDynamicIsland && islandCollapsed);
    if (isDynamicIsland && !islandCollapsed) {
      const timer = window.setTimeout(() => {
        void refreshExtras();
        if (enabledFeaturesRef.current.ports) void refreshPorts();
        if (enabledFeaturesRef.current.awake) void refreshAwake();
      }, 220);
      return () => window.clearTimeout(timer);
    }
  }, [islandCollapsed, isDynamicIsland, refreshExtras, refreshPorts, refreshAwake]);

  useEffect(() => {
    if (preferences.layout_density !== "dynamic_island") {
      islandCollapsedRef.current = false;
      islandCollapsingRef.current = false;
      setIslandCollapsed(false);
      setIslandCollapsing(false);
      clearIslandAlert();
    }
  }, [preferences.layout_density, clearIslandAlert]);

  const canShowOverlays = canRenderIslandOverlay({
    isDynamicIsland,
    islandCollapsed,
    islandCollapsing,
  });

  const handleIslandMouseEnter = () => {
    if (!isDynamicIsland) return;
    if (hoverTimeoutRef.current !== null) {
      window.clearTimeout(hoverTimeoutRef.current);
      hoverTimeoutRef.current = null;
    }
    if (islandCollapsed && !islandCollapsing && Date.now() - justCollapsedAtRef.current > 400) {
      hoverTimeoutRef.current = window.setTimeout(() => {
        void handleToggleIslandCollapsed(false);
      }, 110);
    }
  };

  const handleIslandMouseLeave = () => {
    // Auto-retract & hide when leaving Dynamic Island is driven by the Rust global cursor tracker
    // (which honors peek timers and hover even when StatPulse is unfocused).
    if (hoverTimeoutRef.current !== null) {
      window.clearTimeout(hoverTimeoutRef.current);
      hoverTimeoutRef.current = null;
    }
  };

  const liveActivityChip = (
    <button
      type="button"
      onClick={() => {
        const rawTarget: AppTab =
          effectiveDustBlastSecs > 0
            ? "fans"
            : cameraActive || effectiveMicInUseBy
              ? "volume"
              : agents.length > 0
                ? "agents"
                : effectiveFocusRemainingSecs !== null
                  ? "awake"
                  : enabledFeatures.volume && extras?.audio.now_playing?.playing
                    ? "volume"
                    : enabledFeatures.awake && awakeStatus.keep_awake_active
                      ? "awake"
                      : "system";
        setActiveTab(resolveActiveTab(rawTarget, enabledFeatures, "home"));
        if (islandCollapsed) void handleToggleIslandCollapsed(false);
      }}
      className="di-pill"
      title="Live Activity — click to inspect"
    >
      {effectiveDustBlastSecs > 0 ? (
        <>
          <Wind className="w-3 h-3 animate-spin text-[var(--acc)]" />
          <span>Blast {effectiveDustBlastSecs}s</span>
        </>
      ) : cameraActive || effectiveMicInUseBy ? (
        <>
          <span className="pp-dot pp-dot--bad" />
          <span>{cameraActive ? "Cam Active" : "Mic Active"}</span>
        </>
      ) : agents.length > 0 ? (
        <>
          <Sparkles className="w-3 h-3 text-[var(--acc)]" />
          <span>
            {agents.length} AI Agent{agents.length > 1 ? "s" : ""}
          </span>
        </>
      ) : effectiveFocusRemainingSecs !== null ? (
        <>
          <Timer className="w-3 h-3 text-cyan-400" />
          <span>Focus · {formatDuration(effectiveFocusRemainingSecs)}</span>
        </>
      ) : enabledFeatures.volume && extras?.audio.now_playing?.playing ? (
        <>
          <Music className="w-3 h-3 text-[var(--acc)]" />
          <span className="truncate max-w-[110px]">{extras.audio.now_playing.title}</span>
        </>
      ) : enabledFeatures.awake && awakeStatus.keep_awake_active ? (
        <>
          <Coffee className="w-3 h-3 text-amber-400" />
          <span>
            Awake ·{" "}
            {awakeStatus.remaining_seconds !== null
              ? formatDuration(awakeStatus.remaining_seconds)
              : "Always"}
          </span>
        </>
      ) : (
        <span className="font-mono">
          {enabledFeatures.fans ? `${fans[0]?.speed_rpm ?? 0} RPM · ` : ""}
          {extras ? `${extras.silicon_power.package_watts.toFixed(1)}W` : "--"}
        </span>
      )}
    </button>
  );

  return (
    <div
      data-look={preferences.popover_look}
      data-density={preferences.layout_density}
      data-palette={preferences.chart_palette}
      data-thermal-load={thermalLoad}
      className="w-full h-screen pp-shell"
    >
      {!isDynamicIsland && (
        <NavigationRail
          activeTab={activeTab}
          setActiveTab={setActiveTab}
          enabledFeatures={enabledFeatures}
          fanCount={enabledFeatures.fans ? fans.length : 0}
          appCount={enabledFeatures.apps ? processes.length : 0}
          portCount={enabledFeatures.ports ? ports.length : 0}
          agentCount={agents.length}
          keepAwakeActive={enabledFeatures.awake && awakeStatus.keep_awake_active}
        />
      )}

      <div
        data-has-notch={islandHasNotch ? "true" : "false"}
        className={
          isDynamicIsland
            ? `di-frame ${
                islandCollapsing
                  ? "di-frame--collapsing"
                  : islandCollapsed
                    ? `di-frame--pill${
                        (enabledFeatures.agents && (agentHookStatus?.pending_approvals.length ?? 0) > 0) ||
                        islandAlert
                          ? " di-frame--alert"
                          : ""
                      }`
                    : "di-frame--expanded"
              }`
            : "pp-main"
        }
        onMouseEnter={isDynamicIsland ? handleIslandMouseEnter : undefined}
        onMouseLeave={isDynamicIsland ? handleIslandMouseLeave : undefined}
      >
        <div className={isDynamicIsland ? "di-body" : "contents"}>
          {isDynamicIsland ? (
            <>
              <IslandNotchRow
                islandDotTone={islandDotTone}
                cpuCelsius={cpuCelsius}
                gpuCelsius={gpuCelsius}
                unit={unit}
                dustBlastSecs={effectiveDustBlastSecs}
                primaryFanRpm={fans.length > 0 ? (fans[0]?.speed_rpm ?? 0) : null}
                showFan={enabledFeatures.fans}
                showNetwork={enabledFeatures.network}
                cameraActive={cameraActive}
                micInUseBy={effectiveMicInUseBy}
                micMuted={effectiveMicMuted}
                watts={battery?.power_watts ?? extras?.silicon_power.package_watts ?? 0}
                usedGb={extras?.memory.used_gb ?? null}
                rxBytesPerSec={extras?.network.rx_bytes_per_sec ?? null}
                agentCount={agents.length}
                awakeStatus={effectiveAwakeStatus}
                focusRemainingSecs={effectiveFocusRemainingSecs}
                onClick={handleNotchRowClick}
                title={islandCollapsed ? "Click to open detail panel" : "Click to collapse"}
                rightContent={
                  islandCollapsed ? undefined : (
                    <div className="flex items-center justify-end gap-1 shrink-0">
                      <button
                        type="button"
                        onClick={() => setCmdOpen((v) => !v)}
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
                  )
                }
              />

              {!islandCollapsing &&
              enabledFeatures.agents &&
              (agentHookStatus?.pending_approvals.length ?? 0) > 0 ? (
                <IslandApprovalStrip
                  request={agentHookStatus!.pending_approvals[0]!}
                  onResolve={handleResolveApproval}
                />
              ) : (
                !islandCollapsing &&
                islandAlert && (
                  <IslandAlertStrip
                    alert={islandAlert}
                    onClick={() => {
                      const targetTab = islandAlert.tab;
                      clearIslandAlert();
                      if (targetTab) {
                        setActiveTab(resolveActiveTab(targetTab, enabledFeatures, "home"));
                      }
                      if (islandCollapsed) {
                        void handleToggleIslandCollapsed(false);
                      }
                    }}
                  />
                )
              )}

              {!islandCollapsed && (
                <>
                  <div className="flex items-center justify-between gap-2 px-3 py-1 border-b border-white/5">
                    {liveActivityChip}
                    <div className="flex items-center gap-1.5 shrink-0">
                      {enabledFeatures.volume && extras?.audio.now_playing && (
                        <button
                          type="button"
                          onClick={() => void handleMediaControl("play_pause")}
                          className="pp-btn p-1"
                          title={extras.audio.now_playing.playing ? "Pause media" : "Play media"}
                        >
                          {extras.audio.now_playing.playing ? (
                            <Pause className="w-2.5 h-2.5" />
                          ) : (
                            <Play className="w-2.5 h-2.5" />
                          )}
                        </button>
                      )}
                      {enabledFeatures.volume && (
                        <button
                          type="button"
                          onClick={() => void handleToggleMicMute()}
                          className={`pp-btn p-1 ${extras?.audio.input_muted ? "pp-btn--danger" : ""}`}
                          title={`${extras?.audio.input_muted ? "Unmute Mic" : "Mute Mic"}${micShortcutLabel ? ` (${micShortcutLabel})` : ""}`}
                        >
                          {extras?.audio.input_muted ? (
                            <MicOff className="w-2.5 h-2.5" />
                          ) : (
                            <Mic className="w-2.5 h-2.5" />
                          )}
                        </button>
                      )}
                      {enabledFeatures.fans && (
                        <button
                          type="button"
                          onClick={handleCyclePolicy}
                          className="pp-btn capitalize"
                          title="Cycle Thermal Policy"
                        >
                          {POLICY_MODES.find((m) => m.id === thermalPolicy.mode)?.short}
                        </button>
                      )}
                      {enabledFeatures.fans && (
                        <button
                          type="button"
                          onClick={() =>
                            void (dustBlastSecs > 0 ? handleCancelDustBlast() : handleStartDustBlast())
                          }
                          className={`pp-btn ${dustBlastSecs > 0 ? "pp-btn--danger" : "pp-btn--acc"}`}
                          disabled={fanActuationStatus !== "ready" || fans.length === 0}
                        >
                          {dustBlastSecs > 0 ? `${dustBlastSecs}s` : "Blast"}
                        </button>
                      )}
                      <span className="font-mono text-[9.5px] text-[var(--sec)] truncate">
                        {extras ? `${extras.silicon_power.package_watts.toFixed(1)}W · ` : ""}
                        {battery?.charge_percent !== null && battery?.charge_percent !== undefined
                          ? `${battery.charge_percent}%`
                          : "AC"}
                      </span>
                    </div>
                  </div>
                  <div className="di-nav">
                    {visibleTabs.map((tab) => {
                      const badge = getTabBadge(tab.id, {
                        fans: fans.length,
                        apps: processes.length,
                        ports: ports.length,
                        agents: agents.length,
                      });
                      return (
                        <button
                          key={tab.id}
                          type="button"
                          aria-pressed={activeTab === tab.id}
                          onClick={() => setActiveTab(tab.id)}
                          className="di-tab"
                        >
                          <span>{tab.label}</span>
                          {tab.id === "awake" && awakeStatus.keep_awake_active && (
                            <span
                              className="w-1.5 h-1.5 rounded-full bg-amber-400"
                              title="Keep Awake Active"
                            />
                          )}
                          {badge !== undefined && (
                            <span className="font-mono text-[8.5px] opacity-80">{badge}</span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                </>
              )}
            </>
          ) : (
          <Header
            activeTab={activeTab}
            enabledFeatures={enabledFeatures}
            hasAccess={hasSmcAccess}
            policyMode={thermalPolicy.mode}
            keepAwakeActive={awakeStatus.keep_awake_active}
            keepAwakeRemainingSeconds={awakeStatus.remaining_seconds}
            focusRemainingSecs={focusRemainingSecs}
            onOpenAwake={() => setActiveTab("awake")}
            onCyclePolicy={handleCyclePolicy}
            onOpenCommandPalette={() => setCmdOpen((v) => !v)}
            onHideWindow={handleHideWindow}
          />
        )}

        {!(isDynamicIsland && islandCollapsed) && (
          <>
            <div className="pp-scroll">
          <Suspense fallback={null}>
          {shellFeedback && (
            <div
              className={`px-2.5 py-1.5 rounded-lg text-[10px] border ${
                shellFeedback.kind === "err"
                  ? "bg-rose-500/10 border-rose-500/20 text-rose-200"
                  : "bg-emerald-500/10 border-emerald-500/20 text-emerald-200"
              }`}
            >
              {shellFeedback.text}
            </div>
          )}
          {activeTab === "home" && (
            <HomeView
              telemetry={telemetry}
              extras={extras}
              ports={ports}
              cpuCelsius={cpuCelsius}
              gpuCelsius={gpuCelsius}
              sensors={sensors}
              fans={fans}
              battery={battery}
              processes={processes}
              unit={unit}
              alerts={preferences.alerts}
              enabledFeatures={enabledFeatures}
              thermalPolicy={thermalPolicy}
              fanActuationStatus={fanActuationStatus}
              historyWindow={historyWindow}
              windowedHistory={windowedHistory}
              netHistory={netHistory}
              memHistory={memHistory}
              recordedCount={recordedCount}
              sessionComparison={sessionComparison}
              sessionExportMsg={sessionExportMsg}
              showHealthReport={showHealthReport}
              setShowHealthReport={setShowHealthReport}
              setHistoryWindow={setHistoryWindow}
              handleToggleRecording={toggleRecording}
              handleExportHistory={exportHistory}
              setActiveTab={setActiveTab}
              handleSelectPolicyMode={handleSelectPolicyMode}
              handleTerminateProcess={terminateProcess}
              handleCleanupOrphans={cleanupOrphans}
            />
          )}

          {activeTab === "fans" && (
            <FansView
              telemetry={telemetry}
              policyError={policyError}
              thermalPolicy={thermalPolicy}
              autoThermal={preferences.auto_thermal}
              onUpdateAutoThermal={(next: AutoThermalTriggers) =>
                handleUpdatePreferences({ type: "set_auto_thermal", value: next })
              }
              sensors={sensors}
              fans={fans}
              cpuCelsius={cpuCelsius}
              gpuCelsius={gpuCelsius}
              unit={unit}
              fanActuationStatus={fanActuationStatus}
              dustBlastSecs={dustBlastSecs}
              handleSelectPolicyMode={handleSelectPolicyMode}
              handleSaveRule={handleSaveRule}
              handleDeleteRule={handleDeleteRule}
              handleSetFanSpeed={handleSetFanSpeed}
              handleSetFanMode={handleSetFanMode}
              handleEnableHelper={handleEnableHelper}
              handleStartDustBlast={handleStartDustBlast}
              handleCancelDustBlast={handleCancelDustBlast}
            />
          )}

          {activeTab === "system" && (
            <SystemView
              telemetry={telemetry}
              extras={extras}
              sensors={sensors}
              cpuCelsius={cpuCelsius}
              gpuCelsius={gpuCelsius}
              unit={unit}
              battery={battery}
              hasSmcAccess={hasSmcAccess}
              historyWindow={historyWindow}
              windowedHistory={windowedHistory}
              setHistoryWindow={setHistoryWindow}
              maintenanceMsg={systemTools.maintenanceMsg}
              handleRunMaintenance={systemTools.runMaintenance}
              cacheMsg={systemTools.cacheMsg}
              confirmingCacheId={systemTools.confirmingCacheId}
              cleaningCacheId={systemTools.cleaningCacheId}
              setConfirmingCacheId={systemTools.setConfirmingCacheId}
              handleCleanCache={systemTools.cleanCache}
              handleCleanStaleCaches={systemTools.cleanStaleCaches}
              quickSwitchMsg={systemTools.quickSwitchMsg}
              handleRunQuickSwitch={systemTools.runQuickSwitch}
              diskBench={systemTools.diskBench}
              runningDiskBench={systemTools.runningDiskBench}
              diskBenchErr={systemTools.diskBenchErr}
              handleRunDiskBenchmark={systemTools.runDiskBenchmark}
              showLaunchAgents={systemTools.showLaunchAgents}
              setShowLaunchAgents={systemTools.setShowLaunchAgents}
              thinningSnapshots={systemTools.thinningSnapshots}
              handleThinSnapshots={systemTools.thinSnapshots}
              togglingAgentPath={systemTools.togglingAgentPath}
              handleToggleLaunchAgent={systemTools.toggleLaunchAgent}
              copiedBrewCmd={systemTools.copiedBrewCmd}
              handleCopyBrewUpgrade={systemTools.copyBrewUpgrade}
              handleRevealInFinder={handleRevealInFinder}
              batteryHealthPercent={devices?.battery_health.health_percent ?? null}
            />
          )}

          {activeTab === "apps" && (
            <AppsView
              telemetry={telemetry}
              processes={processes}
              extras={extras}
              packageWatts={packageWatts}
              appSearch={appSearch}
              setAppSearch={setAppSearch}
              appSort={appSort}
              setAppSort={setAppSort}
              expandedAppName={expandedAppName}
              setExpandedAppName={setExpandedAppName}
              processInspections={processInspections}
              inspectingPid={inspectingPid}
              actionFeedback={actionFeedback}
              setActionFeedback={setActionFeedback}
              handleTerminateProcess={terminateProcess}
              handleTogglePauseProcess={togglePauseProcess}
              handleInspectProcess={inspectProcess}
              handleCleanupOrphans={cleanupOrphans}
              handleRevealInFinder={handleRevealInFinder}
            />
          )}

          {activeTab === "network" && (
            <NetworkView
              extras={extras}
              netHistory={netHistory}
              handleTerminateProcess={terminateProcess}
            />
          )}

          {activeTab === "devices" && (
            <DevicesView
              devices={devices}
              battery={battery}
              alerts={preferences.alerts}
              onUpdateAlerts={(next: AlertPreferences) =>
                handleUpdatePreferences({ type: "set_alerts", value: next })
              }
              chargeLimit={preferences.charge_limit}
              onUpdateChargeLimit={(next: ChargeLimitPreferences) =>
                handleUpdatePreferences({ type: "set_charge_limit", value: next })
              }
              chargeControl={chargeControl}
              onTriggerTopUp={handleTriggerChargeTopUp}
              powerMode={powerMode}
              onSetPowerMode={handleSetPowerMode}
              fanActuationStatus={fanActuationStatus}
              onEnableHelper={handleEnableHelper}
              loadingDevices={loadingDevices}
              refreshDevices={refreshDevices}
            />
          )}

          {activeTab === "volume" && (
            <VolumeView
              extras={extras}
              micMuteShortcutLabel={micShortcutLabel}
              autoDuckMedia={preferences.auto_duck_media_on_call}
              onToggleAutoDuck={(next: boolean) =>
                handleUpdatePreferences({ type: "set_auto_duck_media_on_call", value: next })
              }
              handleUpdateAudio={handleUpdateAudio}
              handleSetAudioDevice={handleSetAudioDevice}
              handleSetAppAudioVolume={handleSetAppAudioVolume}
              handleToggleMicMute={handleToggleMicMute}
              handleMediaControl={handleMediaControl}
            />
          )}

          {activeTab === "ports" && (
            <PortsView
              ports={ports}
              tunnels={extras?.network.ssh_tunnels ?? []}
              portSearch={portSearch}
              setPortSearch={setPortSearch}
              httpProbes={httpProbes}
              probingPorts={probingPorts}
              handleProbeHttpPorts={probeHttpPorts}
              copiedPort={copiedPort}
              handleCopyPortUrl={copyPortUrl}
              portsError={portsError}
              refreshPorts={refreshPorts}
              handleStopProjectStack={stopProjectStack}
              stackFeedback={stackFeedback}
              handleRevealInFinder={handleRevealInFinder}
              handleOpenInEditor={handleOpenInEditor}
              handleTerminateProcess={terminateProcess}
            />
          )}

          {activeTab === "agents" && (
            <AgentsView
              extras={extras}
              setExtras={setExtras}
              alerts={preferences.alerts}
              onUpdateAlerts={(next: AlertPreferences) =>
                handleUpdatePreferences({ type: "set_alerts", value: next })
              }
              setActiveTab={setActiveTab}
              handleTerminateProcess={terminateProcess}
              handleOpenInEditor={handleOpenInEditor}
              handleRevealInFinder={handleRevealInFinder}
              agentHookStatus={agentHookStatus}
              onResolveApproval={handleResolveApproval}
              onInstallClaudeHooks={handleInstallClaudeHooks}
              installingHooks={installingHooks}
            />
          )}

          {activeTab === "awake" && (
            <AwakeView
              awakeStatus={awakeStatus}
              awakeError={awakeError}
              focusRemainingSecs={focusRemainingSecs}
              focusTargetSecs={focusTargetSecs}
              handleStartFocusTimer={handleStartFocusTimer}
              handleSetKeepAwake={handleSetKeepAwake}
              handleToggleKeepAwakeRule={handleToggleKeepAwakeRule}
              refreshAwake={refreshAwake}
            />
          )}

          {activeTab === "design" && (
            <>
              {preferencesError && (
                <div className="px-3 py-2 rounded-lg bg-rose-500/10 border border-rose-500/20 text-[10px] text-rose-200">
                  Application preferences update failed: {preferencesError}
                </div>
              )}
              <DesignStudioModal
                preferences={preferences}
                telemetry={telemetry}
                history={windowedHistory}
                onUpdatePreferences={handleUpdatePreferences}
              />
            </>
          )}

          {activeTab === "settings" && (
            <>
              {preferencesError && (
                <div className="px-3 py-2 rounded-lg bg-rose-500/10 border border-rose-500/20 text-[10px] text-rose-200">
                  Application preferences update failed: {preferencesError}
                </div>
              )}
              <SettingsModal
                preferences={preferences}
                fanActuationStatus={fanActuationStatus}
                onUpdatePreferences={handleUpdatePreferences}
                onHelperInstalled={async () => {
                  const updated = await invoke<HardwareTelemetrySnapshot>("fetch_telemetry");
                  recordSnapshot(updated);
                }}
                onBundleImported={handleBundleImported}
                onShowUpdateModal={update.open}
              />
            </>
          )}
          </Suspense>
        </div>

            <div className="pp-foot">
              <span className="flex items-center gap-1 shrink-0">
                <ShieldCheck className={`w-3 h-3 ${hasSmcAccess ? "text-[var(--good)]" : "text-[var(--bad)]"}`} />
                SMC: {telemetry === null ? "Waiting" : hasSmcAccess ? "OK" : "Limited"}
              </span>

              {extras && (
                <span className="font-mono text-[9.5px] text-[var(--sec)] truncate">
                  self {extras.self_cost.cpu_percent.toFixed(1)}% · {Math.round(extras.self_cost.memory_mb)} MB
                </span>
              )}

              {update.release ? (
                <button
                  type="button"
                  onClick={() => update.open(update.release!)}
                  className="flex items-center gap-1 font-mono text-[var(--warn)] font-bold hover:underline shrink-0"
                >
                  <Sparkles className="w-3 h-3" />
                  v{update.release.version}
                </button>
              ) : (
                <span className="font-mono shrink-0">v{CURRENT_VERSION}</span>
              )}
            </div>
          </>
        )}

          {canShowOverlays && update.visible && update.release && (
            <Suspense fallback={null}>
              <UpdateModal
                currentVersion={CURRENT_VERSION}
                release={update.release}
                updateReady={update.ready}
                preparationError={update.preparationError}
                onHide={update.hide}
                onUpdatingChange={handleUpdateInstallingChange}
                onClose={update.dismiss}
              />
            </Suspense>
          )}

          {canShowOverlays && cmdOpen && (
            <Suspense fallback={null}>
              <CommandPalette
                open={cmdOpen}
                onClose={() => setCmdOpen(false)}
                enabledFeatures={enabledFeatures}
                ports={ports}
                processes={processes}
                audio={extras?.audio ?? null}
                containers={extras?.containers ?? []}
                ollamaModels={extras?.ollama_models ?? []}
                recordedCount={recordedCount}
                keepAwakeActive={awakeStatus.keep_awake_active}
                focusRemainingSecs={focusRemainingSecs}
                dustBlastSecs={dustBlastSecs}
                layoutDensity={preferences.layout_density}
                islandCollapsed={islandCollapsed}
                onUpdatePreferences={handleUpdatePreferences}
                onSelectPolicyMode={handleSelectPolicyMode}
                onSelectTab={setActiveTab}
                onOpenHealthReport={() => setShowHealthReport((v) => !v)}
                onTerminateProcess={terminateProcess}
                onTogglePauseProcess={togglePauseProcess}
                onOpenInEditor={handleOpenInEditor}
                onSetAudioDevice={handleSetAudioDevice}
                onToggleMicMute={handleToggleMicMute}
                onUnloadOllama={async (name) => {
                  try {
                    const remaining = await invoke<SystemExtrasSnapshot["ollama_models"]>(
                      "unload_ollama_model",
                      { name },
                    );
                    setExtras((prev) => (prev ? { ...prev, ollama_models: remaining } : prev));
                  } catch (err) {
                    flashShellFeedback({ kind: "err", text: String(err) });
                  }
                }}
                onControlContainer={async (id, action) => {
                  try {
                    const updated = await invoke<SystemExtrasSnapshot["containers"]>("control_container", {
                      id,
                      action,
                    });
                    setExtras((prev) => (prev ? { ...prev, containers: updated } : prev));
                  } catch (err) {
                    flashShellFeedback({ kind: "err", text: String(err) });
                  }
                }}
                onRunUserScript={async (scriptId) => {
                  try {
                    await invoke("run_user_script", { scriptId });
                  } catch (err) {
                    flashShellFeedback({ kind: "err", text: String(err) });
                  }
                }}
                onToggleRecording={toggleRecording}
                onRunMaintenance={systemTools.runMaintenance}
                onCleanupOrphans={cleanupOrphans}
                onSetKeepAwake={handleSetKeepAwake}
                onStartFocusTimer={handleStartFocusTimer}
                onMediaControl={handleMediaControl}
                onRunQuickSwitch={systemTools.runQuickSwitch}
                onStartDustBlast={handleStartDustBlast}
                onCancelDustBlast={handleCancelDustBlast}
                onRunDiskBenchmark={systemTools.runDiskBenchmark}
                onToggleIslandCollapsed={handleToggleIslandCollapsed}
                onTriggerChargeTopUp={() => handleTriggerChargeTopUp(true)}
                onThinSnapshots={systemTools.thinSnapshots}
                onSetPowerMode={handleSetPowerMode}
                onInstallClaudeHooks={() => handleInstallClaudeHooks(true)}
                onExportTelemetryMd={() => exportHistory("md")}
              />
            </Suspense>
          )}
        </div>
      </div>
    </div>
  );
}

export default App;
