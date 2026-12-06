import test from "node:test";
import assert from "node:assert/strict";
import {
  countEnabledFeatures,
  FEATURE_DEFINITIONS,
  filterEnabledTabs,
  isTabEnabled,
  resolveActiveTab,
  toggleAllFeatures,
} from "./featureFlags.ts";

test("core tabs home and settings always remain enabled even when all modules are off", () => {
  const allOff = toggleAllFeatures(false);
  assert.equal(isTabEnabled("home", allOff), true);
  assert.equal(isTabEnabled("settings", allOff), true);
  for (const def of FEATURE_DEFINITIONS) {
    assert.equal(isTabEnabled(def.key, allOff), false);
  }
});

test("filterEnabledTabs preserves order and omits disabled tabs", () => {
  const features = {
    ...toggleAllFeatures(true),
    fans: false,
    agents: false,
    design: false,
  };
  const tabs = [
    { id: "home" },
    { id: "fans" },
    { id: "system" },
    { id: "agents" },
    { id: "design" },
    { id: "settings" },
  ];
  assert.deepEqual(
    filterEnabledTabs(tabs, features).map((t) => t.id),
    ["home", "system", "settings"],
  );
});

test("resolveActiveTab falls back when current tab is disabled", () => {
  const features = { ...toggleAllFeatures(true), ports: false };
  assert.equal(resolveActiveTab("ports", features, "home"), "home");
  assert.equal(resolveActiveTab("network", features, "home"), "network");
  assert.equal(resolveActiveTab("settings", toggleAllFeatures(false), "home"), "settings");
});

test("countEnabledFeatures and toggleAllFeatures handle all states", () => {
  const allOn = toggleAllFeatures(true);
  assert.deepEqual(countEnabledFeatures(allOn), { enabled: 10, total: 10 });

  const partial = { ...allOn, volume: false, awake: false };
  assert.deepEqual(countEnabledFeatures(partial), { enabled: 8, total: 10 });

  const allOff = toggleAllFeatures(false);
  assert.deepEqual(countEnabledFeatures(allOff), { enabled: 0, total: 10 });
});
