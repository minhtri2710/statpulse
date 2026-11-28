import { Action, ActionPanel, Icon, List, open } from "@raycast/api";

const MODES = [
  { id: "low", title: "Low Power Mode", subtitle: "Lower energy use, reduced performance", icon: Icon.Moon },
  { id: "auto", title: "Automatic", subtitle: "Default macOS power mode", icon: Icon.Gear },
  { id: "high", title: "High Power Mode", subtitle: "Maximum performance on supported Macs", icon: Icon.Bolt },
];

export default function Command() {
  return (
    <List searchBarPlaceholder="Select macOS power mode...">
      {MODES.map((mode) => (
        <List.Item
          key={mode.id}
          icon={mode.icon}
          title={mode.title}
          subtitle={mode.subtitle}
          actions={
            <ActionPanel>
              <Action title="Apply" onAction={() => open(`statpulse://power-mode/${mode.id}`)} />
            </ActionPanel>
          }
        />
      ))}
    </List>
  );
}
