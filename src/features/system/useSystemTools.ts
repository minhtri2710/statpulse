import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type {
  DiskBenchmarkResult,
  QuickSwitchId,
  SystemExtrasSnapshot,
} from "../../types";
import { useTransientValue } from "../useTransient";
import {
  runDiskBenchmarkAction,
  runQuickSwitchAction,
  runSystemMaintenanceAction,
  thinApfsSnapshotsAction,
} from "./systemActions";

type ExtrasSetter = React.Dispatch<React.SetStateAction<SystemExtrasSnapshot | null>>;

export function useSystemTools(
  setExtras: ExtrasSetter,
  refreshExtras: () => void,
  extras: SystemExtrasSnapshot | null,
) {
  const [cleaningCacheId, setCleaningCacheId] = useState<string | null>(null);
  const [confirmingCacheId, setConfirmingCacheId] = useState<string | null>(null);
  const [cacheMsg, setCacheMsg] = useState<string | null>(null);
  const [diskBench, setDiskBench] = useState<DiskBenchmarkResult | null>(null);
  const [runningDiskBench, setRunningDiskBench] = useState(false);
  const [diskBenchErr, setDiskBenchErr] = useState<string | null>(null);
  const [maintenanceMsg, flashMaintenanceMsg] = useTransientValue<string>(4500);
  const [quickSwitchMsg, flashQuickSwitchMsg] = useTransientValue<string>(3800);
  const [showLaunchAgents, setShowLaunchAgents] = useState(false);
  const [thinningSnapshots, setThinningSnapshots] = useState(false);
  const [togglingAgentPath, setTogglingAgentPath] = useState<string | null>(null);
  const [copiedBrewCmd, flashCopiedBrewCmd] = useTransientValue<boolean>(1800);

  // A refreshed inventory that no longer lists the pending target drops the
  // stale confirmation instead of confirming against a vanished leaf.
  useEffect(() => {
    if (confirmingCacheId !== null && !extras?.caches.some((item) => item.id === confirmingCacheId)) {
      setConfirmingCacheId(null);
    }
  }, [confirmingCacheId, extras]);

  const runMaintenance = async (action: "flush_dns" | "purge_ram") => {
    try {
      const msg = await runSystemMaintenanceAction(action);
      flashMaintenanceMsg(msg);
      refreshExtras();
    } catch (err) {
      flashMaintenanceMsg(String(err));
    }
  };

  const runQuickSwitch = async (switchId: QuickSwitchId) => {
    try {
      const [nextState, msg] = await runQuickSwitchAction(switchId);
      setExtras((prev) => (prev ? { ...prev, quick_switches: nextState } : prev));
      flashQuickSwitchMsg(msg);
      refreshExtras();
    } catch (err) {
      flashQuickSwitchMsg(String(err));
    }
  };

  const runDiskBenchmark = async () => {
    setRunningDiskBench(true);
    setDiskBenchErr(null);
    try {
      const res = await runDiskBenchmarkAction();
      setDiskBench(res);
    } catch (err) {
      setDiskBenchErr(String(err));
    } finally {
      setRunningDiskBench(false);
    }
  };

  const cleanCache = async (cacheId: string, label: string) => {
    setConfirmingCacheId(null);
    setCleaningCacheId(cacheId);
    setCacheMsg(null);
    try {
      const updated = await invoke<SystemExtrasSnapshot["caches"]>("clean_rebuildable_cache", {
        cacheId,
      });
      setExtras((prev) => (prev ? { ...prev, caches: updated } : prev));
      setCacheMsg(`Cleaned ${label}.`);
      refreshExtras();
    } catch (err) {
      setCacheMsg(`Error cleaning ${label}: ${String(err)}`);
    } finally {
      setCleaningCacheId(null);
    }
  };

  const cleanStaleCaches = async (minAgeDays = 30) => {
    setConfirmingCacheId(null);
    setCleaningCacheId("__stale__");
    setCacheMsg(null);
    try {
      const [cleanedCount, updated] = await invoke<[number, SystemExtrasSnapshot["caches"]]>(
        "clean_stale_caches",
        { minAgeDays },
      );
      setExtras((prev) => (prev ? { ...prev, caches: updated } : prev));
      setCacheMsg(
        cleanedCount > 0
          ? `Swept ${cleanedCount} stale cache${cleanedCount === 1 ? "" : "s"} (>${minAgeDays}d).`
          : `No caches older than ${minAgeDays} days.`,
      );
      refreshExtras();
    } catch (err) {
      setCacheMsg(`Error sweeping stale caches: ${String(err)}`);
    } finally {
      setCleaningCacheId(null);
    }
  };

  const thinSnapshots = async () => {
    setThinningSnapshots(true);
    setCacheMsg(null);
    try {
      const freed = await thinApfsSnapshotsAction();
      setCacheMsg(
        freed > 0
          ? `Thinned ${freed} local APFS snapshot${freed === 1 ? "" : "s"}.`
          : "APFS snapshot thin requested (no snapshots reclaimed).",
      );
      refreshExtras();
    } catch (err) {
      setCacheMsg(`Snapshot thin failed: ${String(err)}`);
    } finally {
      setThinningSnapshots(false);
    }
  };

  const toggleLaunchAgent = async (plistPath: string, enable: boolean) => {
    setTogglingAgentPath(plistPath);
    try {
      const updated = await invoke<SystemExtrasSnapshot["launch_agents"]>("toggle_launch_agent", {
        plistPath,
        enable,
      });
      setExtras((prev) => (prev ? { ...prev, launch_agents: updated } : prev));
    } catch (err) {
      flashMaintenanceMsg(String(err));
    } finally {
      setTogglingAgentPath(null);
    }
  };

  const copyBrewUpgrade = async () => {
    try {
      await navigator.clipboard.writeText("brew upgrade");
      flashCopiedBrewCmd(true);
    } catch {
    }
  };

  return {
    cleaningCacheId,
    confirmingCacheId,
    setConfirmingCacheId,
    cacheMsg,
    diskBench,
    runningDiskBench,
    diskBenchErr,
    maintenanceMsg,
    quickSwitchMsg,
    showLaunchAgents,
    setShowLaunchAgents,
    thinningSnapshots,
    togglingAgentPath,
    copiedBrewCmd,
    runMaintenance,
    runQuickSwitch,
    runDiskBenchmark,
    cleanCache,
    cleanStaleCaches,
    thinSnapshots,
    toggleLaunchAgent,
    copyBrewUpgrade,
  };
}
