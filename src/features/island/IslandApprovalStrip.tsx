import { ShieldAlert } from "lucide-react";
import type { AgentApprovalRequest } from "../../types";

interface IslandApprovalStripProps {
  request: AgentApprovalRequest;
  onResolve: (id: string, decision: "allow" | "deny" | "defer") => Promise<void>;
}

export const IslandApprovalStrip = ({ request, onResolve }: IslandApprovalStripProps) => {
  return (
    <div
      className="px-2.5 pb-2 pt-1 border-t border-white/10 flex flex-col gap-1"
      onClick={(e) => e.stopPropagation()}
    >
      <div className="flex items-center justify-between gap-2 text-[10px]">
        <span className="flex items-center gap-1.5 min-w-0 text-amber-300 font-semibold">
          <ShieldAlert className="w-3 h-3 shrink-0" />
          <span className="truncate">{request.tool_name}</span>
          <span className="text-[9px] font-mono text-[var(--sec)] shrink-0">{request.source}</span>
        </span>
        <div className="flex items-center gap-1 shrink-0">
          <button
            type="button"
            onClick={() => void onResolve(request.id, "allow")}
            className="px-1.5 py-0.5 rounded bg-emerald-500/25 hover:bg-emerald-500/40 border border-emerald-400/40 text-emerald-200 font-mono text-[9px] cursor-pointer"
          >
            Allow
          </button>
          <button
            type="button"
            onClick={() => void onResolve(request.id, "deny")}
            className="px-1.5 py-0.5 rounded bg-rose-500/25 hover:bg-rose-500/40 border border-rose-400/40 text-rose-200 font-mono text-[9px] cursor-pointer"
          >
            Deny
          </button>
          <button
            type="button"
            onClick={() => void onResolve(request.id, "defer")}
            className="px-1.5 py-0.5 rounded bg-white/10 hover:bg-white/20 border border-white/15 text-[var(--sec)] font-mono text-[9px] cursor-pointer"
          >
            Defer
          </button>
        </div>
      </div>
      <div className="text-[9.5px] font-mono text-[var(--sec)] truncate">{request.summary}</div>
    </div>
  );
};
