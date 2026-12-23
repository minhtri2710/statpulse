import { Action, ActionPanel, Icon, List, showToast, Toast } from "@raycast/api";
import { useEffect, useState } from "react";
import { stillListening } from "./port-owner";
import { runStatPulseCli } from "./statpulse";

interface ListeningPort {
  port: number;
  pid: number;
  process_name: string;
  bind_address: string;
  is_exposed: boolean;
  project_path: string | null;
  launcher: string | null;
}

export default function Command() {
  const [ports, setPorts] = useState<ListeningPort[]>([]);
  const [isLoading, setIsLoading] = useState(true);

  const listPorts = async () => JSON.parse(await runStatPulseCli(["ports", "--json"])) as ListeningPort[];

  const load = async () => {
    setIsLoading(true);
    try {
      setPorts(await listPorts());
    } catch (err) {
      await showToast({ style: Toast.Style.Failure, title: "Failed to list ports", message: String(err) });
    } finally {
      setIsLoading(false);
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const killPort = async (picked: ListeningPort) => {
    const { port } = picked;
    try {
      if (!stillListening(ports, await listPorts(), picked)) {
        await showToast({ style: Toast.Style.Failure, title: `Port ${port} changed owner; nothing was killed` });
        await load();
        return;
      }
      const msg = await runStatPulseCli(["kill", String(port)]);
      await showToast({ style: Toast.Style.Success, title: msg });
      await load();
    } catch (err) {
      await showToast({ style: Toast.Style.Failure, title: "Kill failed", message: String(err) });
    }
  };

  return (
    <List isLoading={isLoading} searchBarPlaceholder="Filter port, process, or project...">
      {ports.map((p) => (
        <List.Item
          key={`${p.port}-${p.pid}`}
          icon={p.is_exposed ? Icon.Globe : Icon.Plug}
          title={`:${p.port} — ${p.process_name}`}
          subtitle={p.project_path ?? p.bind_address}
          accessories={[{ text: p.launcher ?? `pid ${p.pid}` }]}
          actions={
            <ActionPanel>
              <Action.OpenInBrowser url={`http://localhost:${p.port}`} />
              {p.project_path && (
                <Action.ShowInFinder title="Reveal Project in Finder" path={p.project_path} />
              )}
              <Action title="Kill Port Process" style={Action.Style.Destructive} onAction={() => killPort(p)} />
              <Action.CopyToClipboard title="Copy Localhost URL" content={`http://localhost:${p.port}`} />
              <Action title="Refresh" onAction={load} />
            </ActionPanel>
          }
        />
      ))}
    </List>
  );
}
