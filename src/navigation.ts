import type { QuickSwitchId } from "./types";

export const QUICK_SWITCHES = [
  { id: "toggle_dark_mode", label: "Dark Mode", commandLabel: "Switch: Toggle macOS Dark Mode" },
  { id: "toggle_hidden_files", label: "Hidden Files", commandLabel: "Switch: Toggle Hidden Finder Files" },
  { id: "toggle_desktop_icons", label: "Desktop Icons", commandLabel: "Switch: Toggle Desktop Icons" },
  { id: "clear_clipboard", label: "Clear Clipboard", commandLabel: "Switch: Clear Clipboard" },
  { id: "empty_trash", label: "Empty Trash", commandLabel: "Switch: Empty macOS Trash" },
] as const satisfies readonly { id: QuickSwitchId; label: string; commandLabel: string }[];

export const TABS = [
  { id: "home", label: "Home", title: "Home" },
  { id: "fans", label: "Fans", title: "Fans & Curve" },
  { id: "system", label: "System", title: "System & Storage" },
  { id: "apps", label: "Apps", title: "Apps & Thermal Load" },
  { id: "network", label: "Network", title: "Network & Speed" },
  { id: "devices", label: "Devices", title: "Devices & Power" },
  { id: "volume", label: "Volume", title: "Volume & Audio" },
  { id: "ports", label: "Ports", title: "Open Ports" },
  { id: "agents", label: "Agents", title: "AI Agents" },
  { id: "awake", label: "Awake", title: "Keep Awake" },
  { id: "design", label: "Design", title: "Design Studio" },
  { id: "settings", label: "Settings", title: "Settings & Backup" },
] as const satisfies readonly { id: string; label: string; title: string }[];

export type AppTab = (typeof TABS)[number]["id"];

export interface TabCounts {
  fans: number;
  apps: number;
  ports: number;
  agents: number;
}

export function getTabBadge(tabId: AppTab, counts: TabCounts): number | undefined {
  switch (tabId) {
    case "fans":
      return counts.fans > 0 ? counts.fans : undefined;
    case "apps":
      return counts.apps > 0 ? counts.apps : undefined;
    case "ports":
      return counts.ports > 0 ? counts.ports : undefined;
    case "agents":
      return counts.agents > 0 ? counts.agents : undefined;
    default:
      return undefined;
  }
}
