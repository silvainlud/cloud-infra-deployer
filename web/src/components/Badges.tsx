import { CheckCircle2, CircleAlert, Info, Loader2, OctagonX, RotateCw, TriangleAlert, XCircle } from "lucide-react";
import type { RunStatus, Severity } from "../types";

/** `reprise` : la tâche attend d'être reprise après le redémarrage voulu du service (redéploiement du deployer par lui-même). */
export function StatusBadge({ status, reprise = false }: { status: RunStatus; reprise?: boolean }) {
  if (status === "running" && reprise)
    return <span className="badge badge-info gap-1" data-testid="statut-reprise"><RotateCw size={14} className="animate-spin" />Reprise en attente</span>;
  const map = {
    running: { cls: "badge-info", icon: <Loader2 size={14} className="animate-spin" />, label: "En cours" },
    succeeded: { cls: "badge-success", icon: <CheckCircle2 size={14} />, label: "Réussi" },
    failed: { cls: "badge-error", icon: <XCircle size={14} />, label: "Échec" },
    interrupted: { cls: "badge-warning", icon: <OctagonX size={14} />, label: "Interrompue" },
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
