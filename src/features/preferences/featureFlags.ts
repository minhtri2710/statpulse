import type { EnabledFeatures } from "../../types.ts";

export type FeatureKey = keyof EnabledFeatures;

export interface FeatureDefinition {
  key: FeatureKey;
  label: string;
  description: string;
}

export const FEATURE_DEFINITIONS: readonly FeatureDefinition[] = [
  { key: "fans", label: "Fans & Curve", description: "Fan speeds, curve rules & dust blast" },
  { key: "system", label: "System & Storage", description: "Caches, SSD health, Homebrew & switches" },
  { key: "apps", label: "Apps & Thermal", description: "Process list, freeze & orphan cleanup" },
  { key: "network", label: "Network & Speed", description: "Bandwidth, Wi-Fi, Tailscale & speed test" },
  { key: "devices", label: "Devices & Power", description: "Battery health, charge limit & Bluetooth" },
  { key: "volume", label: "Volume & Audio", description: "Audio mixer, mic mute & media control" },
  { key: "ports", label: "Open Ports", description: "Listening ports, HTTP probes & stacks" },
  { key: "agents", label: "AI Agents", description: "Claude/Codex hooks, Ollama & containers" },
  { key: "awake", label: "Keep Awake", description: "Caffeinate timers, auto rules & focus" },
  { key: "design", label: "Design Studio", description: "Themes, palettes, layout & menu bar" },
] as const;

const FEATURE_KEYS: readonly FeatureKey[] = FEATURE_DEFINITIONS.map((d) => d.key);
const FEATURE_KEY_SET = new Set<string>(FEATURE_KEYS);

/**
 * Returns whether a tab ID is enabled. Core tabs ("home", "settings") and
 * unknown tab IDs always remain enabled.
 */
export function isTabEnabled(tabId: string, features: EnabledFeatures): boolean {
  if (FEATURE_KEY_SET.has(tabId)) {
    return features[tabId as FeatureKey];
  }
  return true;
}

/**
 * Filters a tab list to those enabled by `features`, preserving declaration order.
 */
export function filterEnabledTabs<T extends { id: string }>(
  tabs: readonly T[],
  features: EnabledFeatures,
): T[] {
  return tabs.filter((tab) => isTabEnabled(tab.id, features));
}

/**
 * Resolves `currentTab` if enabled, otherwise falls back to `fallback`.
 */
export function resolveActiveTab<T extends string>(
  currentTab: T,
  features: EnabledFeatures,
  fallback: T,
): T {
  return isTabEnabled(currentTab, features) ? currentTab : fallback;
}

/**
 * Counts how many toggleable feature modules are enabled out of the total.
 */
export function countEnabledFeatures(features: EnabledFeatures): {
  enabled: number;
  total: number;
} {
  let enabled = 0;
  for (const key of FEATURE_KEYS) {
    if (features[key]) enabled += 1;
  }
  return { enabled, total: FEATURE_KEYS.length };
}

/**
 * Builds an `EnabledFeatures` object with every toggleable module set to `enabled`.
 */
export function toggleAllFeatures(enabled: boolean): EnabledFeatures {
  return {
    fans: enabled,
    system: enabled,
    apps: enabled,
    network: enabled,
    devices: enabled,
    volume: enabled,
    ports: enabled,
    agents: enabled,
    awake: enabled,
    design: enabled,
  };
}
