import { open, showHUD } from "@raycast/api";

export default async function Command() {
  try {
    await open("statpulse://charge-topup");
    await showHUD("Requested Charge Top Up to 100%");
  } catch (err) {
    await showHUD(`Error: ${String(err)}`);
  }
}
