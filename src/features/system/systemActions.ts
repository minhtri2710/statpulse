import { invoke } from "@tauri-apps/api/core";
import type {
  DiskBenchmarkResult,
  QuickSwitchId,
  QuickSwitchState,
} from "../../types";

export async function runSystemMaintenanceAction(
  action: "flush_dns" | "purge_ram",
): Promise<string> {
  return invoke<string>("run_system_maintenance", { action });
}

export async function runQuickSwitchAction(
  switchId: QuickSwitchId,
): Promise<[QuickSwitchState, string]> {
  return invoke<[QuickSwitchState, string]>("run_quick_switch", { switchId });
}

export async function runDiskBenchmarkAction(): Promise<DiskBenchmarkResult> {
  return invoke<DiskBenchmarkResult>("run_disk_benchmark");
}

export async function thinApfsSnapshotsAction(): Promise<number> {
  return invoke<number>("thin_apfs_snapshots");
}
