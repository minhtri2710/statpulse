export interface IslandOverlayVisibilityInput {
  isDynamicIsland: boolean;
  islandCollapsed: boolean;
  islandCollapsing: boolean;
}

export interface IslandHideRequestInput {
  cmdOpen: boolean;
  updateVisible: boolean;
  updateInstalling: boolean;
}

export interface IslandHideRequestOutcome {
  closeCommandPalette: boolean;
  hideUpdateModal: boolean;
  dismissIsland: boolean;
}

export interface EscapeActionInput {
  cmdOpen: boolean;
  updateVisible: boolean;
  updateInstalling: boolean;
  isDynamicIsland: boolean;
  islandCollapsed: boolean;
}

export type EscapeAction =
  | "close_command_palette"
  | "hide_update_modal"
  | "dismiss_island"
  | "toggle_popover"
  | "noop";

export function canRenderIslandOverlay({
  isDynamicIsland,
  islandCollapsed,
  islandCollapsing,
}: IslandOverlayVisibilityInput): boolean {
  return !isDynamicIsland || (!islandCollapsed && !islandCollapsing);
}

export function shouldAutoRevealUpdateModal(
  input: IslandOverlayVisibilityInput,
): boolean {
  return canRenderIslandOverlay(input);
}

export function resolveIslandHideRequest({
  cmdOpen,
  updateVisible,
  updateInstalling,
}: IslandHideRequestInput): IslandHideRequestOutcome {
  if (updateInstalling) {
    return {
      closeCommandPalette: false,
      hideUpdateModal: false,
      dismissIsland: false,
    };
  }
  return {
    closeCommandPalette: cmdOpen,
    hideUpdateModal: updateVisible,
    dismissIsland: true,
  };
}

export function resolveEscapeAction({
  cmdOpen,
  updateVisible,
  updateInstalling,
  isDynamicIsland,
  islandCollapsed,
}: EscapeActionInput): EscapeAction {
  if (cmdOpen) return "close_command_palette";
  if (updateVisible) return updateInstalling ? "noop" : "hide_update_modal";
  if (isDynamicIsland) return islandCollapsed ? "noop" : "dismiss_island";
  return "toggle_popover";
}
