import { GitCommitHorizontal, RefreshCw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { api } from "../api";
import { useAsync } from "../hooks";
import type { Me } from "../types";

export function ageText(s: number | null): string {
  if (s === null) return "date inconnue";
  if (s < 90) return "il y a quelques secondes";
  if (s < 5400) return `il y a ${Math.round(s / 60)} min`;
  if (s < 172800) return `il y a ${Math.round(s / 3600)} h`;
  return `il y a ${Math.round(s / 86400)} j`;
}

/** Révision du clone cloud-infra lu (SHA court, âge) et bouton « Synchroniser maintenant » (opérateur) ; bandeau séparé quand les données sont périmées. */
export function useDepot() {
  return useAsync(api.depot, [], () => 30000);
}

export function DepotChip({ me, depot }: { me: Me; depot: ReturnType<typeof useDepot> }) {
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<string>();
  const nav = useNavigate();
  const d = depot.data;
  if (!d) return null;
  const r = d.revision;
  const canSync = me.role === "operator" && d.synchro.disponible;
  const why = me.role !== "operator" ? "Rôle opérateur requis" : d.synchro.raison ?? "";
  const run = async () => {
    setBusy(true); setMsg(undefined);
    try { const { id } = await api.submitTask("depot-synchronisation", {}); depot.reload(); nav(`/runs/${id}`); }
    catch (e) { setMsg((e as Error).message); }
    finally { setBusy(false); }
  };
  const tip = r ? [r.sujet, r.date ? "commit du " + new Date(r.date).toLocaleString("fr-FR") + (r.date_source === "fichier" ? " (dernière mise à jour du clone)" : "") : null, d.derniere_synchro ? "dernière synchronisation le " + new Date(d.derniere_synchro).toLocaleString("fr-FR") : null, r.cible ? `worktree ${r.cible}` : null].filter(Boolean).join(" · ") : "Révision du clone inconnue";
  return (
    <span className="inline-flex items-center gap-1 text-xs whitespace-nowrap" data-testid="depot">
      <span className="tooltip tooltip-bottom tooltip-left inline-flex items-center gap-1" data-tip={tip} title={tip}>
        <GitCommitHorizontal size={14} className={d.perime ? "text-warning" : "text-base-content/60"} />
        <span className="font-mono" data-testid="depot-sha">{r?.court ?? "?"}</span>
        <span className="text-base-content/60" data-testid="depot-age">{ageText(d.age_secondes)}</span>
      </span>
      <span className="tooltip tooltip-bottom tooltip-left inline-flex" data-tip={canSync ? "Synchroniser le clone maintenant" : why} title={canSync ? "Synchroniser le clone maintenant" : why}>
        <button className="btn btn-ghost btn-xs btn-square" disabled={!canSync || busy} onClick={run} aria-label="Synchroniser maintenant" data-testid="depot-sync">
          <RefreshCw size={13} className={busy ? "animate-spin" : ""} />
        </button>
      </span>
      {msg && <span className="text-base-content/60" role="status">{msg}</span>}
    </span>
  );
}

export function DepotBandeau({ depot }: { depot: ReturnType<typeof useDepot> }) {
  const d = depot.data;
  if (!d?.perime) return null;
  return (
    <div role="alert" className="alert alert-warning rounded-none py-2 text-sm" data-testid="depot-perime">
      <TriangleAlert size={16} />
      <span>Données périmées : {d.age_source === "synchronisation"
        ? <>la dernière synchronisation du clone de cloud-infra lu par le service a eu lieu {ageText(d.age_secondes)}</>
        : <>le clone de cloud-infra lu par le service n'a pas été synchronisé depuis ce démarrage (dernier commit lu {ageText(d.age_secondes)})</>} (seuil {Math.round(d.seuil_secondes / 60)} min). Les écrans reflètent la dernière révision récupérée, pas forcément la branche principale ; « Synchroniser maintenant » la met à jour.</span>
    </div>
  );
}
