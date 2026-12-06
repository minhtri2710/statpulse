import test from "node:test";
import assert from "node:assert/strict";
import {
  canRenderIslandOverlay,
  resolveEscapeAction,
  resolveIslandHideRequest,
  shouldAutoRevealUpdateModal,
} from "./overlayPolicy.ts";

test("canRenderIslandOverlay and shouldAutoRevealUpdateModal gate overlays on expanded Dynamic Island", () => {
  assert.equal(
    canRenderIslandOverlay({
      isDynamicIsland: false,
      islandCollapsed: true,
      islandCollapsing: true,
    }),
    true,
  );
  assert.equal(
    canRenderIslandOverlay({
      isDynamicIsland: true,
      islandCollapsed: false,
      islandCollapsing: false,
    }),
    true,
  );
  assert.equal(
    canRenderIslandOverlay({
      isDynamicIsland: true,
      islandCollapsed: true,
      islandCollapsing: false,
    }),
    false,
  );
  assert.equal(
    canRenderIslandOverlay({
      isDynamicIsland: true,
      islandCollapsed: false,
      islandCollapsing: true,
    }),
    false,
  );

  assert.equal(
    shouldAutoRevealUpdateModal({
      isDynamicIsland: true,
      islandCollapsed: true,
      islandCollapsing: false,
    }),
    false,
  );
  assert.equal(
    shouldAutoRevealUpdateModal({
      isDynamicIsland: true,
      islandCollapsed: false,
      islandCollapsing: false,
    }),
    true,
  );
});

test("resolveIslandHideRequest closes palette and hides modal unless update is installing", () => {
  assert.deepEqual(
    resolveIslandHideRequest({
      cmdOpen: true,
      updateVisible: false,
      updateInstalling: false,
    }),
    {
      closeCommandPalette: true,
      hideUpdateModal: false,
      dismissIsland: true,
    },
  );
  assert.deepEqual(
    resolveIslandHideRequest({
      cmdOpen: false,
      updateVisible: true,
      updateInstalling: false,
    }),
    {
      closeCommandPalette: false,
      hideUpdateModal: true,
      dismissIsland: true,
    },
  );
  assert.deepEqual(
    resolveIslandHideRequest({
      cmdOpen: true,
      updateVisible: true,
      updateInstalling: false,
    }),
    {
      closeCommandPalette: true,
      hideUpdateModal: true,
      dismissIsland: true,
    },
  );
  assert.deepEqual(
    resolveIslandHideRequest({
      cmdOpen: false,
      updateVisible: false,
      updateInstalling: false,
    }),
    {
      closeCommandPalette: false,
      hideUpdateModal: false,
      dismissIsland: true,
    },
  );
  assert.deepEqual(
    resolveIslandHideRequest({
      cmdOpen: true,
      updateVisible: true,
      updateInstalling: true,
    }),
    {
      closeCommandPalette: false,
      hideUpdateModal: false,
      dismissIsland: false,
    },
  );
});

test("resolveEscapeAction respects overlay priority and installing guard", () => {
  assert.equal(
    resolveEscapeAction({
      cmdOpen: true,
      updateVisible: true,
      updateInstalling: true,
      isDynamicIsland: true,
      islandCollapsed: false,
    }),
    "close_command_palette",
  );
  assert.equal(
    resolveEscapeAction({
      cmdOpen: false,
      updateVisible: true,
      updateInstalling: true,
      isDynamicIsland: true,
      islandCollapsed: false,
    }),
    "noop",
  );
  assert.equal(
    resolveEscapeAction({
      cmdOpen: false,
      updateVisible: true,
      updateInstalling: false,
      isDynamicIsland: true,
      islandCollapsed: false,
    }),
    "hide_update_modal",
  );
  assert.equal(
    resolveEscapeAction({
      cmdOpen: false,
      updateVisible: false,
      updateInstalling: false,
      isDynamicIsland: true,
      islandCollapsed: false,
    }),
    "dismiss_island",
  );
  assert.equal(
    resolveEscapeAction({
      cmdOpen: false,
      updateVisible: false,
      updateInstalling: false,
      isDynamicIsland: true,
      islandCollapsed: true,
    }),
    "noop",
  );
  assert.equal(
    resolveEscapeAction({
      cmdOpen: false,
      updateVisible: false,
      updateInstalling: false,
      isDynamicIsland: false,
      islandCollapsed: false,
    }),
    "toggle_popover",
  );
});
