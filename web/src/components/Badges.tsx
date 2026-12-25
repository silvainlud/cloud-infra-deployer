import { CheckCircle2, CircleAlert, Info, Loader2, TriangleAlert, XCircle } from "lucide-react";
import type { RunStatus, Severity } from "../types";

export function StatusBadge({ status }: { status: RunStatus }) {
  const map = {
    running: { cls: "badge-info", icon: <Loader2 size={14} className="animate-spin" />, label: "En cours" },
    succeeded: { cls: "badge-success", icon: <CheckCircle2 size={14} />, label: "Réussi" },
    failed: { cls: "badge-error", icon: <XCircle size={14} />, label: "Échec" },
  }[status];
  return <span className={`badge ${map.cls} gap-1`}>{map.icon}{map.label}</span>;
}

export function SeverityBadge({ severity }: { severity: Severity }) {
  const map = {
    error: { cls: "badge-error", icon: <CircleAlert size={14} />, label: "Erreur" },
    warning: { cls: "badge-warning", icon: <TriangleAlert size={14} />, label: "Avertissement" },
    info: { cls: "badge-ghost", icon: <Info size={14} />, label: "Info" },
  }[severity];
  return <span className={`badge ${map.cls} gap-1`}>{map.icon}{map.label}</span>;
}
