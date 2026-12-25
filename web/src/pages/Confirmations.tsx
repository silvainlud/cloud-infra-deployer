// Onglet « Confirmations » : confirmer ou infirmer les éléments « à confirmer » de cloud-infra, brouillon partagé, puis pull request.
import { CheckCircle2, CircleHelp, ExternalLink, FileText, GitPullRequest, Loader2, Network, RotateCcw, Search, XCircle } from "lucide-react";
import { useState } from "react";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import type { ConfirmationElement, ConfirmationState, ConfirmationsView, Me, ProposedPr } from "../types";

type Filter = "tous" | ConfirmationState | "flux" | "mention";
const FILTERS: { id: Filter; label: string }[] = [
  { id: "tous", label: "Tous" }, { id: "en_attente", label: "En attente" }, { id: "confirme", label: "Confirmés" },
  { id: "infirme", label: "Infirmés" }, { id: "flux", label: "Flux" }, { id: "mention", label: "Mentions" },
];
const STATE: Record<ConfirmationState, { label: string; badge: string; border: string; icon: typeof CheckCircle2 }> = {
  en_attente: { label: "En attente", badge: "badge-warning", border: "border-base-300", icon: CircleHelp },
  confirme: { label: "Confirmé", badge: "badge-success", border: "border-success/60", icon: CheckCircle2 },
  infirme: { label: "Infirmé", badge: "badge-error", border: "border-error/60", icon: XCircle },
};

function Card({ e, canDecide, busy, onDecide }: { e: ConfirmationElement; canDecide: boolean; busy: boolean; onDecide: (d: "confirme" | "infirme" | "attente") => void }) {
  const st = STATE[e.etat], Icon = st.icon;
  const KindIcon = e.kind === "flux" ? Network : FileText;
  const verbs = e.kind === "flux"
    ? { ok: "Confirmer : retire a_confirmer", ko: "Infirmer : supprime le flux" }
    : { ok: "Confirmer : retire la mention", ko: "Infirmer : marque « infirmé : à corriger »" };
  return (
    <article data-item={e.id} data-state={e.etat} aria-label={e.title} className={`card bg-base-100 border min-w-0 ${st.border}`}>
      <div className="card-body gap-3 p-4">
        <div className="flex items-start justify-between gap-2">
          <h3 className="font-semibold flex items-center gap-2 min-w-0"><KindIcon size={16} className="shrink-0 text-base-content/60" /><span className="truncate" title={e.title}>{e.title}</span></h3>
          <span className={`badge ${st.badge} gap-1 shrink-0`}><Icon size={13} />{st.label}</span>
        </div>
        {e.detail && <p className="text-sm text-base-content/70">{e.detail}</p>}
        <pre className="text-xs bg-base-200 rounded-box p-2 overflow-x-auto whitespace-pre-wrap break-words max-h-40" data-testid="extrait">{e.excerpt}</pre>
        <div className="text-xs text-base-content/60 flex flex-wrap items-center gap-x-3 gap-y-1">
          <code className="break-all" data-testid="source">{e.file}:{e.line}</code>
          <span className="badge badge-ghost badge-sm">{e.kind === "flux" ? "flux réseau" : "mention"}</span>
          {e.decide_par && <span>par {e.decide_par}{e.decide_le ? `, ${fmtDate(e.decide_le)}` : ""}</span>}
        </div>
        {e.proposee && (
          <a className="link link-info text-sm inline-flex items-center gap-1 w-fit" href={e.proposee} target="_blank" rel="noreferrer"><GitPullRequest size={14} /> Proposée dans une pull request <ExternalLink size={12} /></a>
        )}
        <div className="card-actions justify-end items-center gap-2">
          {e.etat !== "en_attente" && (
            <button className="btn btn-ghost btn-sm" disabled={!canDecide || busy} onClick={() => onDecide("attente")} title="Remettre en attente"><RotateCcw size={14} /> Remettre en attente</button>
          )}
          <button className={`btn btn-sm ${e.etat === "infirme" ? "btn-error" : "btn-outline btn-error"}`} aria-pressed={e.etat === "infirme"} disabled={!canDecide || busy} title={verbs.ko} onClick={() => onDecide("infirme")}><XCircle size={14} /> Infirmer</button>
          <button className={`btn btn-sm ${e.etat === "confirme" ? "btn-success" : "btn-outline btn-success"}`} aria-pressed={e.etat === "confirme"} disabled={!canDecide || busy} title={verbs.ok} onClick={() => onDecide("confirme")}><CheckCircle2 size={14} /> Confirmer</button>
        </div>
      </div>
    </article>
  );
}

function DiffView({ diff }: { diff: string }) {
  return (
    <pre className="text-xs bg-base-200 rounded-box p-2 overflow-x-auto" data-testid="diff">
      {diff.split("\n").map((l, i) => {
        const cls = l.startsWith("+++") || l.startsWith("---") ? "text-base-content/60" : l.startsWith("+") ? "text-success" : l.startsWith("-") ? "text-error" : l.startsWith("@@") ? "text-info" : "";
        return <div key={i} className={cls}>{l || " "}</div>;
      })}
    </pre>
  );
}

function DraftPanel({ v, isAdmin, onProposed }: { v: ConfirmationsView; isAdmin: boolean; onProposed: () => void }) {
  const [busy, setBusy] = useState(false);
  const [pr, setPr] = useState<ProposedPr>();
  const [err, setErr] = useState<string>();
  const { brouillon: b, publication: p } = v;
  const why = !isAdmin ? "Réservé au rôle opérateur (admin)." : !p.disponible ? (p.raison ?? "Publication indisponible.") : b.a_proposer === 0 ? "Aucune décision à proposer : confirmez ou infirmez au moins un élément." : v.apercu_erreur ? v.apercu_erreur : null;
  const propose = async () => {
    setBusy(true); setErr(undefined);
    try { setPr(await api.proposePr()); onProposed(); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(false); }
  };
  return (
    <section aria-label="Brouillon" className="card bg-base-100 border border-base-300">
      <div className="card-body gap-3 p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="card-title text-base">Brouillon</h2>
            <p className="text-sm text-base-content/70" data-testid="brouillon-resume">
              {b.a_proposer} décision{b.a_proposer > 1 ? "s" : ""} à proposer · {b.confirmes} confirmé{b.confirmes > 1 ? "s" : ""} · {b.infirmes} infirmé{b.infirmes > 1 ? "s" : ""} · {b.en_attente} en attente
              {b.obsoletes > 0 && ` · ${b.obsoletes} obsolète${b.obsoletes > 1 ? "s" : ""} (élément disparu du dépôt)`}
            </p>
            <p className="text-xs text-base-content/50">Dépôt {p.depot}, branche de base {p.base}. Rien n'est écrit dans cloud-infra hors de la pull request.</p>
          </div>
          <button className="btn btn-primary" disabled={busy || !!why} onClick={propose} data-testid="proposer">
            {busy ? <Loader2 size={16} className="animate-spin" /> : <GitPullRequest size={16} />} Proposer une pull request
          </button>
        </div>
        {why && <div role="note" className="alert alert-soft text-sm" data-testid="pourquoi">{why}</div>}
        {err && <div role="alert" className="alert alert-error text-sm">{err}</div>}
        {pr && (
          <div role="status" className="alert alert-success text-sm" data-testid="pr-creee">
            Pull request créée.&nbsp;<a className="link font-semibold" href={pr.url} target="_blank" rel="noreferrer">#{pr.numero} <ExternalLink size={12} className="inline" /></a>&nbsp;(branche {pr.branche})
          </div>
        )}
        {v.apercu.length > 0 && (
          <details open className="space-y-2" data-testid="apercu">
            <summary className="cursor-pointer text-sm font-medium">Aperçu des changements ({v.apercu.length} fichier{v.apercu.length > 1 ? "s" : ""})</summary>
            {v.apercu.map((f) => (
              <div key={f.fichier} className="space-y-1">
                <div className="text-xs text-base-content/70"><code>{f.fichier}</code> · {f.decisions} décision{f.decisions > 1 ? "s" : ""}</div>
                <DiffView diff={f.diff} />
              </div>
            ))}
          </details>
        )}
      </div>
    </section>
  );
}

/** `embedded` : affiché dans le menu Conformité, dont l'en-tête commun porte le brouillon et le bouton de pull request. */
export default function Confirmations({ me, embedded = false, onChange }: { me: Me; embedded?: boolean; onChange?: () => void }) {
  const q = useAsync(api.confirmations, []);
  const [filter, setFilter] = useState<Filter>("tous");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<string>();
  const [err, setErr] = useState<string>();
  const isAdmin = me.role === "operator";

  if (q.loading && !q.data) return <div className="grid place-items-center p-10"><span className="loading loading-spinner loading-lg" /></div>;
  if (!q.data) return <div role="alert" className="alert alert-error">{q.error?.message ?? "Chargement impossible"}</div>;
  const v = q.data;
  const decide = async (id: string, d: "confirme" | "infirme" | "attente") => {
    setBusy(id); setErr(undefined);
    try { await api.decide(id, d); await q.reload(); onChange?.(); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(undefined); }
  };
  const needle = text.trim().toLowerCase();
  const shown = v.elements.filter((e) =>
    (filter === "tous" || e.etat === filter || e.kind === filter) &&
    (!needle || `${e.title} ${e.file} ${e.excerpt} ${e.detail ?? ""}`.toLowerCase().includes(needle)));
  const count = (f: Filter) => v.elements.filter((e) => f === "tous" || e.etat === f || e.kind === f).length;

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-xl font-semibold">Confirmations</h1>
        <p className="text-sm text-base-content/70">Éléments « à confirmer » de cloud-infra : flux en pointillés du diagramme et mentions des notes. Vos décisions forment un brouillon partagé, proposé ensuite dans une pull request.</p>
      </div>
      {!isAdmin && <div role="note" className="alert alert-soft text-sm">Lecture seule : décider et proposer une pull request demandent le rôle opérateur.</div>}
      {!embedded && <DraftPanel v={v} isAdmin={isAdmin} onProposed={q.reload} />}
      <div className="flex flex-wrap items-center gap-2" role="toolbar" aria-label="Filtres">
        <div className="flex flex-wrap gap-1">
          {FILTERS.map((f) => (
            <button key={f.id} className={`btn btn-sm ${filter === f.id ? "btn-active btn-primary" : ""}`} aria-pressed={filter === f.id} onClick={() => setFilter(f.id)}>{f.label} <span className="opacity-60">{count(f.id)}</span></button>
          ))}
        </div>
        <label className="input input-sm input-bordered flex items-center gap-2 w-full sm:w-64">
          <Search size={14} /><input type="search" aria-label="Rechercher" placeholder="Rechercher" value={text} onChange={(e) => setText(e.target.value)} />
        </label>
      </div>
      {err && <div role="alert" className="alert alert-error text-sm">{err}</div>}
      {v.elements.length === 0 ? (
        <div className="alert" data-testid="vide"><CheckCircle2 size={16} /> Plus rien à confirmer dans le dépôt.</div>
      ) : shown.length === 0 ? (
        <div className="alert">Aucun élément ne correspond au filtre.</div>
      ) : (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
          {shown.map((e) => <Card key={e.id} e={e} canDecide={isAdmin} busy={busy === e.id} onDecide={(d) => decide(e.id, d)} />)}
        </div>
      )}
    </div>
  );
}
