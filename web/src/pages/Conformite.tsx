// Menu « Conformité » : en-tête de suivi commun (brouillon par source, aperçu du diff global, dernière pull request, bouton unique)
// et sous-pages (liaisons .coolify.yaml, confirmations). Aucune écriture dans cloud-infra hors de la pull request.
import { ExternalLink, FileCheck2, GitPullRequest, Link2, ListChecks, Loader2 } from "lucide-react";
import { useState } from "react";
import { NavLink, Outlet } from "react-router-dom";
import { api, ApiError } from "../api";
import DiffView from "../components/DiffView";
import IconeTooltip from "../components/IconeTooltip";
import { useAsync } from "../hooks";
import type { Me, ProposedPr } from "../types";

export interface ConformiteCtx { me: Me; refresh: () => void; version: number }

export default function Conformite({ me }: { me: Me }) {
  const t = useAsync(api.conformite, [], () => 20000);
  const [busy, setBusy] = useState(false);
  const [pr, setPr] = useState<ProposedPr>();
  const [err, setErr] = useState<string>();
  const [version, setVersion] = useState(0);
  const isAdmin = me.role === "operator";
  const d = t.data;
  const why = !isAdmin ? "Réservé au rôle opérateur (admin)." : d?.blocage ?? null;
  const propose = async () => {
    setBusy(true); setErr(undefined);
    try { setPr(await api.conformitePr()); await t.reload(); setVersion((v) => v + 1); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(false); }
  };
  const tab = ({ isActive }: { isActive: boolean }) => `tab ${isActive ? "tab-active font-semibold" : ""}`;
  return (
    <div className="space-y-4">
      <section aria-label="Suivi des changements" className="card bg-base-100 border border-base-300" data-testid="suivi">
        <div className="card-body gap-3 p-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h1 className="text-xl font-semibold flex items-center gap-2"><FileCheck2 size={20} /> Conformité</h1>
              <p className="text-sm text-base-content/70">Vos corrections s'accumulent dans un brouillon par source, puis partent dans <strong>une seule pull request</strong> (branche <code>conformite/…</code>). Rien n'est écrit dans cloud-infra autrement.</p>
            </div>
            <button className="btn btn-primary" disabled={busy || !!why || !d} onClick={propose} data-testid="proposer-pr">
              {busy ? <Loader2 size={16} className="animate-spin" /> : <GitPullRequest size={16} />} Proposer une pull request{d && d.total > 0 ? ` (${d.total})` : ""}
            </button>
          </div>
          {d && (
            <div className="flex flex-wrap items-center gap-2" data-testid="sources">
              {d.sources.map((s) => (
                <span key={s.id} className={`badge badge-lg gap-2 ${s.erreur ? "badge-warning" : s.nombre > 0 ? "badge-primary badge-soft" : "badge-ghost"}`} data-source={s.id} data-nombre={s.nombre}>
                  {s.libelle} <strong>{s.nombre}</strong>
                  {s.erreur && <IconeTooltip icon={Link2} tone="warn" label="Brouillon obsolète" detail={s.erreur} />}
                </span>
              ))}
              {d.derniere_pr && (
                <a className="link text-sm inline-flex items-center gap-1" href={d.derniere_pr} target="_blank" rel="noreferrer" data-testid="derniere-pr">
                  Dernière pull request proposée <ExternalLink size={12} />
                </a>
              )}
              <span className="text-xs text-base-content/50 ml-auto">Dépôt {d.publication.depot}, base {d.publication.base}</span>
            </div>
          )}
          {why && <div role="note" className="alert alert-soft text-sm" data-testid="pourquoi">{why}</div>}
          {err && <div role="alert" className="alert alert-error text-sm">{err}</div>}
          {pr && <div role="status" className="alert alert-success text-sm" data-testid="pr-creee">Pull request créée.&nbsp;<a className="link font-semibold" href={pr.url} target="_blank" rel="noreferrer">#{pr.numero} <ExternalLink size={12} className="inline" /></a>&nbsp;(branche {pr.branche})</div>}
          {d && d.apercu.length > 0 && (
            <details className="space-y-2" data-testid="apercu-global">
              <summary className="cursor-pointer text-sm font-medium">Aperçu du diff global ({d.apercu.length} fichier{d.apercu.length > 1 ? "s" : ""})</summary>
              {d.apercu.map((f) => (
                <div key={f.fichier} className="space-y-1">
                  <div className="text-xs text-base-content/70"><code>{f.fichier}</code> · {d.sources.find((s) => s.id === f.source)?.libelle}</div>
                  <DiffView diff={f.diff} testId="diff-global" />
                </div>
              ))}
            </details>
          )}
        </div>
      </section>
      <div role="tablist" className="tabs tabs-border">
        <NavLink to="/conformite/coolify" role="tab" className={tab} data-testid="onglet-coolify"><Link2 size={14} className="mr-1" /> Liaisons .coolify.yaml</NavLink>
        <NavLink to="/conformite/confirmations" role="tab" className={tab} data-testid="onglet-confirmations"><ListChecks size={14} className="mr-1" /> Confirmations</NavLink>
      </div>
      <Outlet context={{ me, refresh: t.reload, version } satisfies ConformiteCtx} />
    </div>
  );
}
