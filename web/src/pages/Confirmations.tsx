// Page « Confirmations » : confirmer ou infirmer les éléments « à confirmer » de cloud-infra. Son brouillon et sa pull request lui sont propres.
import { CheckCircle2, CircleHelp, ExternalLink, GitPullRequest, ListChecks, Network, RotateCcw, Search, SearchX, XCircle } from "lucide-react";
import { useState } from "react";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { BarreBrouillon } from "../components/ValidationBrouillon";
import EnTete, { type Pastille } from "../components/EnTete";
import { EtatVide } from "../components/PageHero";
import type { ConfirmationElement, ConfirmationState, Me } from "../types";

type Filter = "tous" | ConfirmationState | "flux";
const FILTERS: { id: Filter; label: string }[] = [
  { id: "tous", label: "Tous" }, { id: "en_attente", label: "En attente" }, { id: "confirme", label: "Confirmés" },
  { id: "infirme", label: "Infirmés" }
];
const RANG: Record<ConfirmationState, number> = { en_attente: 0, infirme: 1, confirme: 2 };
const STATE: Record<ConfirmationState, { label: string; badge: string; border: string; icon: typeof CheckCircle2 }> = {
  en_attente: { label: "En attente", badge: "badge-warning", border: "border-base-300 ui-examiner", icon: CircleHelp },
  confirme: { label: "Confirmé", badge: "badge-success", border: "border-base-300 ui-ok", icon: CheckCircle2 },
  infirme: { label: "Infirmé", badge: "badge-error", border: "border-base-300 ui-erreur", icon: XCircle },
};

function Card({ e, canDecide, busy, onDecide }: { e: ConfirmationElement; canDecide: boolean; busy: boolean; onDecide: (d: "confirme" | "infirme" | "attente") => void }) {
  const st = STATE[e.etat], Icon = st.icon;
  const KindIcon = Network;
  const verbs = { ok: "Confirmer : retire a_confirmer", ko: "Infirmer : supprime le flux" };
  return (
    <article data-item={e.id} data-state={e.etat} aria-label={e.title} className={`card bg-base-100 border min-w-0 ui-carte ui-entree ${st.border}`}>
      <div className="card-body gap-3 p-4">
        <div className="flex items-start justify-between gap-2">
          <h3 className="font-semibold flex items-center gap-2 min-w-0"><KindIcon size={16} className="shrink-0 text-base-content/60" /><span className="truncate" title={e.title}>{e.title}</span></h3>
          <span className={`badge ${st.badge} gap-1 shrink-0`}><Icon size={13} />{st.label}</span>
        </div>
        {e.detail && <p className="text-sm text-base-content/70">{e.detail}</p>}
        <pre className="text-xs bg-base-200 rounded-box p-2 overflow-x-auto whitespace-pre-wrap break-words max-h-40" data-testid="extrait">{e.excerpt}</pre>
        <div className="text-xs text-base-content/60 flex flex-wrap items-center gap-x-3 gap-y-1">
          <code className="break-all" data-testid="source">{e.file}:{e.line}</code>
          <span className="badge badge-ghost badge-sm">flux réseau</span>
          {e.decide_par && <span>par {e.decide_par}{e.decide_le ? `, ${fmtDate(e.decide_le)}` : ""}</span>}
        </div>
        {e.proposee && (
          <a className="link link-info text-sm inline-flex items-center gap-1 w-fit" href={e.proposee} target="_blank" rel="noreferrer"><GitPullRequest size={14} /> Proposée dans une pull request <ExternalLink size={12} /></a>
        )}
        <div className="card-actions justify-between items-center gap-2 mt-auto">
          <span className="min-w-0">
            {e.etat !== "en_attente" && (
              <button className="btn btn-ghost btn-xs" disabled={!canDecide || busy} onClick={() => onDecide("attente")} title="Remettre en attente"><RotateCcw size={13} /> Remettre en attente</button>
            )}
          </span>
          <div className="join" role="group" aria-label="Décision">
            <button className={`btn btn-sm join-item ${e.etat === "infirme" ? "btn-error" : "btn-outline btn-error"}`} aria-pressed={e.etat === "infirme"} disabled={!canDecide || busy} title={verbs.ko} onClick={() => onDecide("infirme")}><XCircle size={14} /> Infirmer</button>
            <button className={`btn btn-sm join-item ${e.etat === "confirme" ? "btn-success" : "btn-outline btn-success"}`} aria-pressed={e.etat === "confirme"} disabled={!canDecide || busy} title={verbs.ok} onClick={() => onDecide("confirme")}><CheckCircle2 size={14} /> Confirmer</button>
          </div>
        </div>
      </div>
    </article>
  );
}

export default function Confirmations({ me }: { me: Me }) {
  const q = useAsync(api.confirmations, []);
  const t = useAsync(api.confirmationsSuivi, [], () => 20000);
  // Tant que l'utilisateur n'a pas choisi : « En attente » s'il reste des décisions à prendre, sinon tout.
  const [choix, setFilter] = useState<Filter>();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<string>();
  const [err, setErr] = useState<string>();
  const isAdmin = me.role === "operator";

  if ((q.loading && !q.data) || (t.loading && !t.data)) return <div className="space-y-3" aria-busy="true"><div className="skeleton h-10 w-full" /><div className="skeleton h-8 w-2/3" /></div>;
  if (!q.data || !t.data) return <div role="alert" className="alert alert-error">{(q.error ?? t.error)?.message ?? "Chargement impossible"}</div>;
  const v = q.data, d = t.data;
  const urlPr = d.derniere_pr;
  const erreurs = d.sources.filter((s) => s.erreur);
  const decide = async (id: string, dec: "confirme" | "infirme" | "attente") => {
    setBusy(id); setErr(undefined);
    try { await api.decide(id, dec); await Promise.all([q.reload(), t.reload()]); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(undefined); }
  };
  const pastilles: Pastille[] = [
    { id: "brouillon", label: "au brouillon", valeur: d.total, ton: (erreurs.length ? "warn" : d.total > 0 ? "info" : "muted") as Pastille["ton"], testId: "pastille-brouillon", data: { nombre: d.total } },
    { id: "attente", label: "à décider", valeur: v.brouillon.en_attente, ton: v.brouillon.en_attente > 0 ? "warn" : "muted", testId: "pastille-attente" },
  ];
  const needle = text.trim().toLowerCase();
  const filter: Filter = choix ?? (v.brouillon.en_attente > 0 ? "en_attente" : "tous");
  const shown = v.elements.filter((e) =>
    (filter === "tous" || e.etat === filter || e.kind === filter) &&
    (!needle || `${e.title} ${e.file} ${e.excerpt} ${e.detail ?? ""}`.toLowerCase().includes(needle)))
    .sort((a, b) => RANG[a.etat] - RANG[b.etat]);
  const total = v.elements.length, decides = v.brouillon.confirmes + v.brouillon.infirmes;
  const count = (f: Filter) => v.elements.filter((e) => f === "tous" || e.etat === f || e.kind === f).length;

  return (
    <div className="flex flex-col gap-10">
      <EnTete icon={ListChecks} titre="Confirmations" pastilles={pastilles} testId="entete-confirmations"
        actions={urlPr ? <a className="btn btn-primary btn-xs gap-1" href={urlPr} target="_blank" rel="noreferrer" data-testid="ouvrir-pr"><ExternalLink size={13} /> Ouvrir la PR</a> : undefined}>
        <p className="text-base-content/70" data-testid="brouillon-resume">
          {v.brouillon.a_proposer} décision{v.brouillon.a_proposer > 1 ? "s" : ""} à proposer · {v.brouillon.confirmes} confirmé{v.brouillon.confirmes > 1 ? "s" : ""} · {v.brouillon.infirmes} infirmé{v.brouillon.infirmes > 1 ? "s" : ""} · {v.brouillon.en_attente} en attente
          {v.brouillon.obsoletes > 0 && ` · ${v.brouillon.obsoletes} obsolète${v.brouillon.obsoletes > 1 ? "s" : ""} (élément disparu du dépôt)`}
        </p>
        <p className="text-xs text-base-content/60">Vos décisions forment un brouillon, proposé dans <strong>une pull request</strong> (branche <code>confirmations/…</code>) sur {d.publication.depot}, base {d.publication.base}, qui ne contient que ces décisions. Rien n'est écrit dans cloud-infra autrement.</p>
        {erreurs.map((s) => <div key={s.id} role="note" className="text-xs text-warning">{s.erreur}</div>)}
      </EnTete>
      {err && <div role="alert" className="alert alert-error text-sm">{err}</div>}
        {!isAdmin && <div role="note" className="alert alert-soft text-sm">Lecture seule : décider et proposer une pull request demandent un droit d'opération.</div>}
        <div className="ui-barre" role="toolbar" aria-label="Filtres">
          <div className="flex flex-wrap gap-2">
            {FILTERS.map((f) => (
              <button key={f.id} className={`btn btn-sm ${filter === f.id ? "btn-active btn-primary" : ""}`} aria-pressed={filter === f.id} onClick={() => setFilter(f.id)}>{f.label} <span className="opacity-60">{count(f.id)}</span></button>
            ))}
          </div>
          <label className="input input-sm input-bordered flex items-center gap-2 w-full sm:w-64">
            <Search size={14} /><input type="search" aria-label="Rechercher" placeholder="Rechercher" value={text} onChange={(e) => setText(e.target.value)} />
          </label>
          {total > 0 && (
            <div className="ml-auto flex items-center gap-2 min-w-40" title={`${decides} décidé${decides > 1 ? "s" : ""} sur ${total}`} data-testid="progression">
              <div className="ui-jauge flex-1" role="progressbar" aria-valuemin={0} aria-valuemax={total} aria-valuenow={decides} aria-label="Décisions prises">
                <span style={{ width: `${(100 * v.brouillon.confirmes) / total}%`, background: "var(--color-success)" }} />
                <span style={{ width: `${(100 * v.brouillon.infirmes) / total}%`, background: "var(--color-error)" }} />
              </div>
              <span className="text-xs text-base-content/70 tabular-nums">{decides}/{total}</span>
            </div>
          )}
        </div>
        {v.elements.length === 0 ? (
          <EtatVide icon={CheckCircle2} titre="Plus rien à confirmer" testId="vide">Tous les éléments « à confirmer » du dépôt sont traités.</EtatVide>
        ) : shown.length === 0 ? (
          <EtatVide icon={SearchX} titre="Aucun élément ne correspond au filtre" />
        ) : (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {shown.map((e) => <Card key={e.id} e={e} canDecide={isAdmin} busy={busy === e.id} onDecide={(dec) => decide(e.id, dec)} />)}
          </div>
        )}
      <BarreBrouillon titre="Confirmations" nombre={d.total} vers="/confirmations/valider" />
    </div>
  );
}
