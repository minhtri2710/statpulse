// `statpulse kill <port>` signals whatever listens on the port when it runs, so the list the
// user picked from must still describe it.
export function stillListening(
  shown: { port: number; pid: number }[],
  current: { port: number; pid: number }[],
  picked: { port: number; pid: number },
): boolean {
  const seen = new Set(shown.filter((p) => p.port === picked.port).map((p) => p.pid));
  const now = current.filter((p) => p.port === picked.port);
  return now.some((p) => p.pid === picked.pid) && now.every((p) => seen.has(p.pid));
}
