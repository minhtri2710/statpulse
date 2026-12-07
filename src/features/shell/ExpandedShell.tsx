import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Coffee, Mic, MicOff, Music, Pause, Play, ShieldCheck, Sparkles, Timer, Wind } from "lucide-react";
import { Header, NavigationRail } from "./Header";
import { AppTab, TABS, getTabBadge } from "../../navigation";
import { resolveActiveTab } from "../preferences/featureFlags";
import { POLICY_MODES } from "../thermals/policyModes";
import { unwrapTelemetry } from "../thermals/display";
import { formatDuration } from "../../services/format";
import { effectiveMicShortcutLabel } from "../../services/shortcutKeymap";
import type { HistorySample, HistoryWindow } from "../../services/thermalHistory";
import { useTelemetryHistory } from "../thermals/useTelemetryHistory";
import { usePortList } from "../ports/usePortList";
import { useProcessActions } from "../processes/useProcessList";
import { type ActionFeedback, useTransientValue } from "../useTransient";
import { CURRENT_VERSION } from "../updates/updater";
import type { useAppUpdate } from "../updates/useAppUpdate";
import {
  runDiskBenchmarkAction,
  runQuickSwitchAction,
  runSystemMaintenanceAction,
  thinApfsSnapshotsAction,
} from "../system/systemActions";
import { HomeView } from "../overview/HomeView";
import type {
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
  QuickSwitchId,
  SystemExtrasSnapshot,
  ThermalPolicyMode,
  ThermalPolicySettings,
  ThermalRule,
} from "../../types";

const CommandPalette = lazy(() =>
  import("../command-palette/CommandPalette").then((m) => ({ default: m.CommandPalette })),
);
const SettingsModal = lazy(() =>
  import("../preferences/SettingsModal").then((m) => ({ default: m.SettingsModal })),
);
const DesignStudioModal = lazy(() =>
  import("../preferences/DesignStudioModal").then((m) => ({ default: m.DesignStudioModal })),
);
const UpdateModal = lazy(() =>
  import("../updates/UpdateModal").then((m) => ({ default: m.UpdateModal })),
);
const FansView = lazy(() =>
  import("../thermals/FansView").then((m) => ({ default: m.FansView })),
);
const SystemView = lazy(() =>
  import("../system/SystemView").then((m) => ({ default: m.SystemView })),
);
const AppsView = lazy(() =>
  import("../processes/AppsView").then((m) => ({ default: m.AppsView })),
);
const NetworkView = lazy(() =>
  import("../network/NetworkView").then((m) => ({ default: m.NetworkView })),
);
const DevicesView = lazy(() =>
  import("../devices/DevicesView").then((m) => ({ default: m.DevicesView })),
);
const VolumeView = lazy(() =>
  import("../audio/VolumeView").then((m) => ({ default: m.VolumeView })),
);
const PortsView = lazy(() =>
  import("../ports/PortsView").then((m) => ({ default: m.PortsView })),
);
const AgentsView = lazy(() =>
  import("../agents/AgentsView").then((m) => ({ default: m.AgentsView })),
);
const AwakeView = lazy(() =>
  import("../awake/AwakeView").then((m) => ({ default: m.AwakeView })),
);

export interface ExpandedShellProps {
  preferences: ApplicationPreferences;
  preferencesError: string | null;
  onClearPreferencesError: () => void;
  onUpdatePreferences: (change: ApplicationPreferenceChange) => Promise<void>;
  activeTab: AppTab;
  setActiveTab: (tab: AppTab) => void;
  visibleTabs: readonly (typeof TABS)[number][];
  cmdOpen: boolean;
  setCmdOpen: (next: boolean | ((v: boolean) => boolean)) => void;
  isDynamicIsland: boolean;
  islandCollapsed: boolean;
  onToggleIslandCollapsed: (next?: boolean) => Promise<void>;
  canShowOverlays: boolean;
  update: ReturnType<typeof useAppUpdate>;
  onUpdateInstallingChange: (installing: boolean) => void;
  awakeStatus: AwakeStatus;
  awakeError: string | null;
  refreshAwake: () => Promise<void>;
  onSetKeepAwake: (enabled: boolean, durationSeconds: number | null) => Promise<void>;
  onToggleKeepAwakeRule: (key: keyof KeepAwakeRules) => Promise<void>;
  focusRemainingSecs: number | null;
  focusTargetSecs: number | null;
  onStartFocusTimer: (seconds: number | null) => void;
  agentHookStatus: AgentHookStatus | null;
  setAgentHookStatus: (status: AgentHookStatus) => void;
  onResolveApproval: (id: string, decision: "allow" | "deny" | "defer") => Promise<void>;
  dustBlastSecs: number;
  setDustBlastSecs: (secs: number) => void;
  latestTelemetryRef: MutableRefObject<HardwareTelemetrySnapshot | null>;
  pendingSamplesRef: MutableRefObject<HistorySample[]>;
  telemetrySinkRef: MutableRefObject<((snapshot: HardwareTelemetrySnapshot) => void) | null>;
  latestPillExtrasRef: MutableRefObject<SystemExtrasSnapshot | null>;
  audioSyncSinkRef: MutableRefObject<((audio: SystemExtrasSnapshot["audio"]) => void) | null>;
  netHistoryRef: MutableRefObject<{ rx: number; tx: number }[]>;
  memHistoryRef: MutableRefObject<number[]>;
  historyWindowRef: MutableRefObject<HistoryWindow>;
}

export function ExpandedShell({
  preferences,
  preferencesError,
  onClearPreferencesError,
  onUpdatePreferences,
  activeTab,
  setActiveTab,
  visibleTabs,
  cmdOpen,
  setCmdOpen,
  isDynamicIsland,
  islandCollapsed,
  onToggleIslandCollapsed,
  canShowOverlays,
  update,
  onUpdateInstallingChange,
  awakeStatus,
  awakeError,
  refreshAwake,
  onSetKeepAwake,
  onToggleKeepAwakeRule,
  focusRemainingSecs,
  focusTargetSecs,
  onStartFocusTimer,
  agentHookStatus,
  setAgentHookStatus,
  onResolveApproval,
  dustBlastSecs,
  setDustBlastSecs,
  latestTelemetryRef,
  pendingSamplesRef,
  telemetrySinkRef,
  latestPillExtrasRef,
  audioSyncSinkRef,
  netHistoryRef,
  memHistoryRef,
  historyWindowRef,
}: ExpandedShellProps) {
  const [extras, setExtras] = useState<SystemExtrasSnapshot | null>(
    () => latestPillExtrasRef.current,
  );
  const [netHistory, setNetHistory] = useState<{ rx: number; tx: number }[]>(
    () => netHistoryRef.current,
  );
  const [memHistory, setMemHistory] = useState<number[]>(() => memHistoryRef.current);
  const [devices, setDevices] = useState<DevicesSnapshot | null>(null);
  const [loadingDevices, setLoadingDevices] = useState(false);
  const [chargeControl, setChargeControl] = useState<ChargeControlState | null>(null);
  const [powerMode, setPowerMode] = useState<string>("auto");
  const [installingHooks, setInstallingHooks] = useState(false);
  const [showHealthReport, setShowHealthReport] = useState(false);
  const [thermalPolicy, setThermalPolicy] = useState<ThermalPolicySettings>({
    mode: "system_auto",
    rules: [],
  });
  const [policyError, setPolicyError] = useState<string | null>(null);
  const [shellFeedback, flashShellFeedback] = useTransientValue<ActionFeedback>(4000);

  const handleHistoryWindowChange = useCallback(
    (w: HistoryWindow) => {
      historyWindowRef.current = w;
    },
    [historyWindowRef],
  );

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
  } = useTelemetryHistory({
    initialTelemetry: latestTelemetryRef.current,
    pendingSamplesRef,
    initialWindow: historyWindowRef.current,
    onWindowChange: handleHistoryWindowChange,
  });

  useEffect(() => {
    telemetrySinkRef.current = recordSnapshot;
    if (latestTelemetryRef.current) {
      recordSnapshot(latestTelemetryRef.current);
    }
    return () => {
      telemetrySinkRef.current = null;
    };
  }, [telemetrySinkRef, latestTelemetryRef, recordSnapshot]);

  useEffect(() => {
    audioSyncSinkRef.current = (audio) => {
      setExtras((prev) => (prev ? { ...prev, audio } : prev));
    };
    return () => {
      audioSyncSinkRef.current = null;
    };
  }, [audioSyncSinkRef]);

  const extrasInFlightRef = useRef(false);
  const devicesInFlightRef = useRef(false);
  const activeTabRef = useRef<AppTab>(activeTab);
  const keepAwakeActiveRef = useRef(awakeStatus.keep_awake_active);
  const enabledFeatures = preferences.enabled_features;
  const enabledFeaturesRef = useRef<EnabledFeatures>(enabledFeatures);
  const prevEnabledFeaturesRef = useRef<EnabledFeatures>(enabledFeatures);

  activeTabRef.current = activeTab;
  keepAwakeActiveRef.current = awakeStatus.keep_awake_active;
  enabledFeaturesRef.current = enabledFeatures;

  const refreshExtras = useCallback(async () => {
    if (extrasInFlightRef.current) return;
    extrasInFlightRef.current = true;
    try {
      const snap = await invoke<SystemExtrasSnapshot>("fetch_system_extras");
      latestPillExtrasRef.current = snap;
      setExtras(snap);
      setNetHistory((prev) => {
        const next = [
          ...prev.slice(-30),
          { rx: snap.network.rx_bytes_per_sec, tx: snap.network.tx_bytes_per_sec },
        ];
        netHistoryRef.current = next;
        return next;
      });
      setMemHistory((prev) => {
        const next = [...prev.slice(-30), snap.memory.used_gb];
        memHistoryRef.current = next;
        return next;
      });
    } catch (error) {
      console.error("System extras fetch failed:", error);
    } finally {
      extrasInFlightRef.current = false;
    }
  }, [latestPillExtrasRef, netHistoryRef, memHistoryRef]);

  const { ports, portsError, setPortsError, refreshPorts } = usePortList();

  const refreshAfterSignal = useCallback(() => {
    void refreshPorts();
    void refreshExtras();
    invoke<HardwareTelemetrySnapshot>("fetch_telemetry")
      .then(recordSnapshot)
      .catch(() => {});
  }, [refreshPorts, refreshExtras, recordSnapshot]);

  const {
    actionFeedback,
    setActionFeedback,
    terminateProcess,
    togglePauseProcess,
    cleanupOrphans,
  } = useProcessActions(refreshAfterSignal);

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

  useEffect(() => {
    let cancelled = false;

    invoke<ThermalPolicySettings>("thermal_policy_settings")
      .then((settings) => {
        if (!cancelled) setThermalPolicy(settings);
      })
      .catch((error) => console.error("Thermal policy settings fetch failed:", error));

    const unlistenPolicy = listen<ThermalPolicySettings>("thermal-policy-updated", (event) => {
      if (!cancelled) setThermalPolicy(event.payload);
    });

    const initialTimer = isDynamicIsland
      ? window.setTimeout(() => {
          void refreshExtras();
          if (enabledFeaturesRef.current.ports) void refreshPorts();
          if (enabledFeaturesRef.current.awake) void refreshAwake();
        }, 220)
      : null;

    if (!isDynamicIsland) {
      void refreshExtras();
      if (enabledFeaturesRef.current.ports) void refreshPorts();
      if (enabledFeaturesRef.current.awake) void refreshAwake();
      if (enabledFeaturesRef.current.devices) void refreshDevices();
    }

    const onFocusOrVisible = () => {
      if (document.hidden) return;
      void refreshExtras();
      if (enabledFeaturesRef.current.ports) void refreshPorts();
      if (enabledFeaturesRef.current.awake) void refreshAwake();
    };
    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);

    let slowTick = 0;
    const extrasInterval = window.setInterval(() => {
      if (document.hidden) return;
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
        (activeTabRef.current === "awake" || keepAwakeActiveRef.current || slowTick === 0)
      ) {
        void refreshAwake();
      }
    }, 3500);

    const devicesInterval = window.setInterval(() => {
      if (document.hidden) return;
      if (enabledFeaturesRef.current.devices && activeTabRef.current === "devices") {
        void refreshDevices();
      }
    }, 18000);

    return () => {
      cancelled = true;
      if (initialTimer !== null) window.clearTimeout(initialTimer);
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
      unlistenPolicy.then((unlisten) => unlisten()).catch(() => {});
      window.clearInterval(extrasInterval);
      window.clearInterval(devicesInterval);
    };
  }, [isDynamicIsland, refreshExtras, refreshPorts, refreshAwake, refreshDevices]);

  useEffect(() => {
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
  }, [enabledFeatures, refreshExtras, refreshPorts, refreshAwake, refreshDevices]);

  useEffect(() => {
    if (activeTab === "ports" && enabledFeatures.ports) void refreshPorts();
    else if (activeTab === "awake" && enabledFeatures.awake) void refreshAwake();
    else if (activeTab === "devices" && enabledFeatures.devices) void refreshDevices();
  }, [
    activeTab,
    enabledFeatures.ports,
    enabledFeatures.awake,
    enabledFeatures.devices,
    refreshPorts,
    refreshAwake,
    refreshDevices,
  ]);

  const handleEnableHelper = useCallback(async () => {
    try {
      await invoke("install_fan_actuation_helper");
      const updated = await invoke<HardwareTelemetrySnapshot>("fetch_telemetry");
      recordSnapshot(updated);
      setPolicyError(null);
    } catch (err) {
      setPolicyError(String(err));
    }
  }, [recordSnapshot]);

  const handleSetFanSpeed = useCallback(async (fanId: number, rpm: number) => {
    try {
      await invoke("set_fan_speed", { fanId, rpm });
    } catch (err) {
      setPolicyError(String(err));
    }
  }, []);

  const handleSetFanMode = useCallback(
    async (fanId: number, mode: "auto" | "manual", rpm?: number) => {
      try {
        await invoke("set_fan_mode", { fanId, mode, rpm });
      } catch (err) {
        setPolicyError(String(err));
      }
    },
    [],
  );

  const handleHideWindow = useCallback(() => {
    invoke("toggle_popover").catch(() => {});
  }, []);

  const handleSelectPolicyMode = useCallback(async (mode: ThermalPolicyMode) => {
    try {
      const updated = await invoke<ThermalPolicySettings>("select_thermal_policy_mode", { mode });
      setThermalPolicy(updated);
      setPolicyError(null);
    } catch (error) {
      setPolicyError(String(error));
      console.error("Select Thermal policy mode failed:", error);
    }
  }, []);

  const handleCyclePolicy = useCallback(() => {
    const idx = POLICY_MODES.findIndex((mode) => mode.id === thermalPolicy.mode);
    const next = POLICY_MODES[(idx + 1) % POLICY_MODES.length].id;
    void handleSelectPolicyMode(next);
  }, [thermalPolicy.mode, handleSelectPolicyMode]);

  const handleSaveRule = useCallback(async (rule: ThermalRule) => {
    try {
      const updated = await invoke<ThermalPolicySettings>("upsert_thermal_rule", { rule });
      setThermalPolicy(updated);
      setPolicyError(null);
    } catch (error) {
      setPolicyError(String(error));
      console.error("Save Thermal rule failed:", error);
    }
  }, []);

  const handleDeleteRule = useCallback(async (ruleId: string) => {
    try {
      const updated = await invoke<ThermalPolicySettings>("delete_thermal_rule", { ruleId });
      setThermalPolicy(updated);
      setPolicyError(null);
    } catch (error) {
      setPolicyError(String(error));
      console.error("Delete Thermal rule failed:", error);
    }
  }, []);

  const handleBundleImported = useCallback(() => {
    onClearPreferencesError();
    setPolicyError(null);
  }, [onClearPreferencesError]);

  const handleRevealInFinder = useCallback(
    async (path: string) => {
      try {
        await invoke("reveal_in_finder", { path });
      } catch (err) {
        flashShellFeedback({ kind: "err", text: String(err) });
      }
    },
    [flashShellFeedback],
  );

  const handleOpenInEditor = useCallback(
    async (path: string) => {
      try {
        await invoke<string>("open_in_editor", { path, editor: null });
      } catch (err) {
        flashShellFeedback({ kind: "err", text: String(err) });
      }
    },
    [flashShellFeedback],
  );

  const handleUpdateAudio = useCallback(
    async (outputVolume: number | null, inputVolume: number | null, muted: boolean | null) => {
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
    },
    [flashShellFeedback],
  );

  const handleSetAudioDevice = useCallback(
    async (deviceId: number, kind: "output" | "input") => {
      try {
        const updated = await invoke<SystemExtrasSnapshot["audio"]>("set_audio_device", {
          deviceId,
          kind,
        });
        setExtras((prev) => (prev ? { ...prev, audio: updated } : prev));
      } catch (err) {
        flashShellFeedback({ kind: "err", text: String(err) });
      }
    },
    [flashShellFeedback],
  );

  const handleToggleMicMute = useCallback(async () => {
    try {
      const updated = await invoke<SystemExtrasSnapshot["audio"]>("toggle_mic_mute");
      setExtras((prev) => (prev ? { ...prev, audio: updated } : prev));
    } catch (err) {
      flashShellFeedback({ kind: "err", text: String(err) });
    }
  }, [flashShellFeedback]);

  const handleSetAppAudioVolume = useCallback(
    async (pid: number, objectId: number, volume: number, muted: boolean) => {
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
    },
    [flashShellFeedback],
  );

  const handleTriggerChargeTopUp = useCallback(
    async (enabled: boolean) => {
      try {
        const next = await invoke<ChargeControlState>("trigger_charge_top_up", { enabled });
        setChargeControl(next);
        flashShellFeedback({
          kind: "ok",
          text: enabled
            ? "Battery Top Up to 100% enabled for this charge."
            : "Charge Limit resumed.",
        });
      } catch (err) {
        flashShellFeedback({ kind: "err", text: String(err) });
      }
    },
    [flashShellFeedback],
  );

  const handleSetPowerMode = useCallback(
    async (mode: "low" | "auto" | "high") => {
      try {
        const actual = await invoke<string>("set_macos_power_mode", { mode });
        setPowerMode(actual);
        setChargeControl((prev) => (prev ? { ...prev, power_mode: actual } : prev));
        flashShellFeedback({ kind: "ok", text: `macOS Power Mode set to ${actual.toUpperCase()}.` });
      } catch (err) {
        flashShellFeedback({ kind: "err", text: String(err) });
      }
    },
    [flashShellFeedback],
  );

  const handleInstallClaudeHooks = useCallback(
    async (enable: boolean) => {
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
    },
    [setAgentHookStatus, flashShellFeedback],
  );

  const handleStartDustBlast = useCallback(async () => {
    try {
      await invoke("start_fan_dust_blast");
      setDustBlastSecs(15);
      setPolicyError(null);
    } catch (err) {
      setPolicyError(String(err));
    }
  }, [setDustBlastSecs]);

  const handleCancelDustBlast = useCallback(async () => {
    try {
      await invoke("cancel_fan_dust_blast");
      setDustBlastSecs(0);
      setPolicyError(null);
    } catch (err) {
      setPolicyError(String(err));
    }
  }, [setDustBlastSecs]);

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

  const handleOpenAwakeTab = useCallback(() => setActiveTab("awake"), [setActiveTab]);
  const handleToggleCmd = useCallback(() => setCmdOpen((v) => !v), [setCmdOpen]);
  const handleCloseCmd = useCallback(() => setCmdOpen(false), [setCmdOpen]);
  const handleToggleHealthReport = useCallback(
    () => setShowHealthReport((v) => !v),
    [],
  );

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
  const packageWatts = extras?.silicon_power.package_watts || battery?.power_watts || 0;
  const agents = useMemo(
    () => (enabledFeatures.agents ? (extras?.agents ?? []) : []),
    [enabledFeatures.agents, extras?.agents],
  );
  const cameraActive = enabledFeatures.volume && Boolean(extras?.audio.camera_in_use);
  const effectiveDustBlastSecs = enabledFeatures.fans ? dustBlastSecs : 0;
  const effectiveMicInUseBy = enabledFeatures.volume ? (extras?.audio.mic_in_use_by ?? null) : null;
  const effectiveFocusRemainingSecs = enabledFeatures.awake ? focusRemainingSecs : null;
  const micShortcutLabel = effectiveMicShortcutLabel(preferences);

  const renderLiveActivityChip = () => (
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
        if (islandCollapsed) void onToggleIslandCollapsed(false);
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

  const mainContent = (
    <>
      {isDynamicIsland ? (
        <>
          <div className="flex items-center justify-between gap-2 px-3 py-1 border-b border-white/5">
            {renderLiveActivityChip()}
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
      ) : (
        <Header
          activeTab={activeTab}
          enabledFeatures={enabledFeatures}
          hasAccess={hasSmcAccess}
          policyMode={thermalPolicy.mode}
          keepAwakeActive={awakeStatus.keep_awake_active}
          keepAwakeRemainingSeconds={awakeStatus.remaining_seconds}
          focusRemainingSecs={focusRemainingSecs}
          onOpenAwake={handleOpenAwakeTab}
          onCyclePolicy={handleCyclePolicy}
          onOpenCommandPalette={handleToggleCmd}
          onHideWindow={handleHideWindow}
        />
      )}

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
                onUpdatePreferences({ type: "set_auto_thermal", value: next })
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
              setExtras={setExtras}
              refreshExtras={refreshExtras}
              sensors={sensors}
              cpuCelsius={cpuCelsius}
              gpuCelsius={gpuCelsius}
              unit={unit}
              battery={battery}
              hasSmcAccess={hasSmcAccess}
              historyWindow={historyWindow}
              windowedHistory={windowedHistory}
              setHistoryWindow={setHistoryWindow}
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
              actionFeedback={actionFeedback}
              setActionFeedback={setActionFeedback}
              handleTerminateProcess={terminateProcess}
              handleTogglePauseProcess={togglePauseProcess}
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
                onUpdatePreferences({ type: "set_alerts", value: next })
              }
              chargeLimit={preferences.charge_limit}
              onUpdateChargeLimit={(next: ChargeLimitPreferences) =>
                onUpdatePreferences({ type: "set_charge_limit", value: next })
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
                onUpdatePreferences({ type: "set_auto_duck_media_on_call", value: next })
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
              portsError={portsError}
              setPortsError={setPortsError}
              refreshPorts={refreshPorts}
              refreshExtras={refreshExtras}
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
                onUpdatePreferences({ type: "set_alerts", value: next })
              }
              setActiveTab={setActiveTab}
              handleTerminateProcess={terminateProcess}
              handleOpenInEditor={handleOpenInEditor}
              handleRevealInFinder={handleRevealInFinder}
              agentHookStatus={agentHookStatus}
              onResolveApproval={onResolveApproval}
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
              handleStartFocusTimer={onStartFocusTimer}
              handleSetKeepAwake={onSetKeepAwake}
              handleToggleKeepAwakeRule={onToggleKeepAwakeRule}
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
                onUpdatePreferences={onUpdatePreferences}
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
                onUpdatePreferences={onUpdatePreferences}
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
          <ShieldCheck
            className={`w-3 h-3 ${hasSmcAccess ? "text-[var(--good)]" : "text-[var(--bad)]"}`}
          />
          SMC: {telemetry === null ? "Waiting" : hasSmcAccess ? "OK" : "Limited"}
        </span>

        {extras && (
          <span className="font-mono text-[9.5px] text-[var(--sec)] truncate">
            self {extras.self_cost.cpu_percent.toFixed(1)}% ·{" "}
            {Math.round(extras.self_cost.memory_mb)} MB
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

      {canShowOverlays && update.visible && update.release && (
        <Suspense fallback={null}>
          <UpdateModal
            currentVersion={CURRENT_VERSION}
            release={update.release}
            updateReady={update.ready}
            preparationError={update.preparationError}
            onHide={update.hide}
            onUpdatingChange={onUpdateInstallingChange}
            onClose={update.dismiss}
          />
        </Suspense>
      )}

      {canShowOverlays && cmdOpen && (
        <Suspense fallback={null}>
          <CommandPalette
            open={cmdOpen}
            onClose={handleCloseCmd}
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
            onUpdatePreferences={onUpdatePreferences}
            onSelectPolicyMode={handleSelectPolicyMode}
            onSelectTab={setActiveTab}
            onOpenHealthReport={handleToggleHealthReport}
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
                const updated = await invoke<SystemExtrasSnapshot["containers"]>(
                  "control_container",
                  { id, action },
                );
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
            onRunMaintenance={async (action) => {
              try {
                const msg = await runSystemMaintenanceAction(action);
                flashShellFeedback({ kind: "ok", text: msg });
                void refreshExtras();
              } catch (err) {
                flashShellFeedback({ kind: "err", text: String(err) });
              }
            }}
            onCleanupOrphans={cleanupOrphans}
            onSetKeepAwake={onSetKeepAwake}
            onStartFocusTimer={onStartFocusTimer}
            onMediaControl={handleMediaControl}
            onRunQuickSwitch={async (switchId: QuickSwitchId) => {
              try {
                const [nextState, msg] = await runQuickSwitchAction(switchId);
                setExtras((prev) => (prev ? { ...prev, quick_switches: nextState } : prev));
                flashShellFeedback({ kind: "ok", text: msg });
                void refreshExtras();
              } catch (err) {
                flashShellFeedback({ kind: "err", text: String(err) });
              }
            }}
            onStartDustBlast={handleStartDustBlast}
            onCancelDustBlast={handleCancelDustBlast}
            onRunDiskBenchmark={async () => {
              try {
                const res = await runDiskBenchmarkAction();
                flashShellFeedback({
                  kind: "ok",
                  text: `Disk benchmark: ${res.read_mb_per_sec.toFixed(0)} MB/s read · ${res.write_mb_per_sec.toFixed(0)} MB/s write`,
                });
              } catch (err) {
                flashShellFeedback({ kind: "err", text: String(err) });
              }
            }}
            onToggleIslandCollapsed={onToggleIslandCollapsed}
            onTriggerChargeTopUp={() => handleTriggerChargeTopUp(true)}
            onThinSnapshots={async () => {
              try {
                const freed = await thinApfsSnapshotsAction();
                flashShellFeedback({
                  kind: "ok",
                  text:
                    freed > 0
                      ? `Thinned ${freed} local APFS snapshot${freed === 1 ? "" : "s"}.`
                      : "APFS snapshot thin requested (no snapshots reclaimed).",
                });
                void refreshExtras();
              } catch (err) {
                flashShellFeedback({ kind: "err", text: String(err) });
              }
            }}
            onSetPowerMode={handleSetPowerMode}
            onInstallClaudeHooks={() => handleInstallClaudeHooks(true)}
            onExportTelemetryMd={() => exportHistory("md")}
          />
        </Suspense>
      )}
    </>
  );

  if (isDynamicIsland) {
    return mainContent;
  }

  return (
    <>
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
      <div className="pp-main">
        <div className="contents">{mainContent}</div>
      </div>
    </>
  );
}
