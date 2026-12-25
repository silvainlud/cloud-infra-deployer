// Liaisons stack ↔ Coolify : état de chaque .coolify.yaml contre ce que Coolify déclare (lecture seule), correction proposée, brouillon.
import { CircleCheck, CloudOff, ExternalLink, FileQuestion, FileX, GitPullRequest, Search, TriangleAlert, Undo2, Wrench } from "lucide-react";
import { useState } from "react";
import { useOutletContext } from "react-router-dom";
import { api, ApiError } from "../api";
import DiffView, { lineDiff } from "../components/DiffView";
import IconeTooltip from "../components/IconeTooltip";
import StackIcon from "../components/StackIcon";
import { useAsync } from "../hooks";
import type { LienEtat, LienStack } from "../types";
import type { ConformiteCtx } from "./Conformite";

const ETAT: Record<LienEtat, { label: string; detail: string; icon: typeof CircleCheck; tone: "ok" | "warn" | "bad" | "muted"; border: string }> = {
  lie: { label: "Lié", detail: "le .coolify.yaml correspond à la ressource Coolify", icon: CircleCheck, tone: "ok", border: "border-base-300" },
  manquant: { label: "Liaison manquante", detail: "aucune entrée .coolify.yaml pour cette stack", icon: FileQuestion, tone: "warn", border: "border-warning/60" },
  incoherent: { label: "Incohérent avec Coolify", detail: "le fichier diffère de ce que Coolify déclare", icon: TriangleAlert, tone: "bad", border: "border-error/60" },
  illisible: { label: "Fichier illisible", detail: "le .coolify.yaml ne respecte pas le schéma", icon: FileX, tone: "bad", border: "border-error/60" },
  non_verifiable: { label: "Non vérifiable", detail: "l'API Coolify de l'équipe n'a pas pu être lue", icon: CloudOff, tone: "muted", border: "border-base-300" },
};
type Filter = "tous" | "a_corriger" | "lies";

function Card({ s, canEdit, busy, onDraft }: { s: LienStack; canEdit: boolean; busy: boolean; onDraft: (a: "ajouter" | "retirer") => void }) {
  const e = ETAT[s.etat];
  const p = s.proposition;
  const why = !canEdit ? "Rôle opérateur requis" : !p ? "Aucune correction proposable (ambiguïté ou ressource introuvable dans Coolify)" : "";
  return (
    <div className={`card bg-base-100 border ${e.border}`} data-testid="carte-lien" data-stack={s.stack} data-etat={s.etat}>
      <div className="card-body gap-2 p-4">
        <div className="flex items-center gap-2">
          <StackIcon stack={s.stack} server={s.serveur} />
          <h3 className="font-mono text-sm font-semibold flex-1 truncate" title={s.stack}>{s.stack}</h3>
          <IconeTooltip icon={e.icon} tone={e.tone} size={18} label={e.label} detail={e.detail} testId="etat-lien" data={{ etat: s.etat }} />
        </div>
        {s.ressource && <div className="text-xs text-base-content/70">Ressource <code>{s.ressource.nom || s.ressource.uuid}</code> · {s.ressource.type} · équipe {s.equipe}</div>}
        {s.anomalies.length > 0 && (
          <ul className="text-xs space-y-1" data-testid="anomalies">
            {s.anomalies.map((a) => (
              <li key={a.code} className="flex gap-1.5 items-start" data-code={a.code}>
                <TriangleAlert size={13} className={`mt-0.5 shrink-0 ${a.gravite === "erreur" ? "text-error" : "text-warning"}`} /> <span>{a.message}</span>
              </li>
            ))}
          </ul>
        )}
        {s.candidats.length > 0 && !p && (
          <div className="text-xs text-base-content/70" data-testid="candidats">Candidats Coolify : {s.candidats.map((c) => `${c.nom} (${c.score})`).join(", ")}</div>
        )}
        {p && (
          <details className="space-y-1" data-testid="proposition" open={s.brouillon === "en_attente"}>
            <summary className="cursor-pointer text-xs font-medium inline-flex items-center gap-1"><Wrench size={12} /> {p.explication}</summary>
            <div className="text-xs text-base-content/60"><code>{p.fichier}</code>{p.avant === null ? " (nouveau fichier)" : ""}</div>
            <DiffView diff={lineDiff(p.avant, p.apres)} testId="diff-lien" />
          </details>
        )}
        <div className="card-actions items-center justify-between mt-1">
          <span className="text-xs">
            {s.brouillon === "en_attente" && <span className="badge badge-primary badge-soft badge-sm" data-testid="dans-brouillon">Dans le brouillon</span>}
            {s.brouillon === "obsolete" && <span className="badge badge-warning badge-sm" data-testid="brouillon-obsolete">Brouillon obsolète</span>}
            {s.brouillon === "propose" && s.pr && <a className="link inline-flex items-center gap-1" href={s.pr} target="_blank" rel="noreferrer" data-testid="pr-lien">Pull request proposée <ExternalLink size={11} /></a>}
          </span>
          {s.brouillon === "en_attente" || s.brouillon === "obsolete" ? (
            <button className="btn btn-ghost btn-xs" disabled={!canEdit || busy} onClick={() => onDraft("retirer")} data-testid="retirer"><Undo2 size={13} /> Retirer du brouillon</button>
          ) : p && s.brouillon !== "propose" ? (
            <span className="tooltip tooltip-left" data-tip={why} title={why}>
              <button className="btn btn-primary btn-xs" disabled={!canEdit || busy} onClick={() => onDraft("ajouter")} data-testid="ajouter"><GitPullRequest size={13} /> Ajouter au brouillon</button>
            </span>
          ) : null}
        </div>
      </div>
    </div>
  );
}

export default function CoolifyLiens() {
  const { me, refresh, version } = useOutletContext<ConformiteCtx>();
  const q = useAsync(api.conformiteCoolify, [version]);
  const [filter, setFilter] = useState<Filter>("tous");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<string>();
  const [err, setErr] = useState<string>();
  if (q.loading && !q.data) return <div className="grid place-items-center p-10"><span className="loading loading-spinner loading-lg" /></div>;
  if (!q.data) return <div role="alert" className="alert alert-error">{q.error?.message ?? "Chargement impossible"}</div>;
  const v = q.data;
  const draft = async (stack: string, a: "ajouter" | "retirer") => {
    setBusy(stack); setErr(undefined);
    try { await api.conformiteBrouillon(stack, a); await q.reload(); refresh(); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(undefined); }
  };
  const needle = text.trim().toLowerCase();
  const match = (s: LienStack) => filter === "tous" || (filter === "lies" ? s.etat === "lie" : s.etat !== "lie");
  const shown = v.stacks.filter((s) => match(s) && (!needle || s.stack.toLowerCase().includes(needle)));
  const servers = [...new Set(shown.map((s) => s.serveur))].sort();
  const r = v.resume;
  const count = (f: Filter) => v.stacks.filter((s) => f === "tous" || (f === "lies" ? s.etat === "lie" : s.etat !== "lie")).length;
  return (
    <div className="space-y-4">
      <p className="text-sm text-base-content/70">Chaque stack déployable doit avoir une entrée <code>.coolify.yaml</code> qui la relie à sa ressource Coolify. L'état est comparé à Coolify en <strong>lecture seule</strong> ; la correction proposée n'est écrite dans cloud-infra que par la pull request.</p>
      <div className="flex flex-wrap items-center gap-2" data-testid="resume-liens">
        <span className="badge badge-success badge-soft">{r.lies} liées</span>
        {r.manquants > 0 && <span className="badge badge-warning badge-soft">{r.manquants} manquantes</span>}
        {r.incoherents > 0 && <span className="badge badge-error badge-soft">{r.incoherents} incohérentes</span>}
        {r.illisibles > 0 && <span className="badge badge-error badge-soft">{r.illisibles} illisibles</span>}
        {r.non_verifiables > 0 && <span className="badge badge-ghost">{r.non_verifiables} non vérifiables</span>}
      </div>
      {Object.entries(v.equipes_illisibles).map(([t, m]) => (
        <div key={t} role="note" className="alert alert-soft text-sm" data-testid="equipe-illisible"><CloudOff size={16} /> Équipe Coolify « {t} » illisible : {m}. Seuls les contrôles locaux ont été faits pour ses stacks.</div>
      ))}
      <div className="flex flex-wrap items-center gap-2" role="toolbar" aria-label="Filtres">
        {([["tous", "Toutes"], ["a_corriger", "À corriger"], ["lies", "Liées"]] as [Filter, string][]).map(([id, l]) => (
          <button key={id} className={`btn btn-sm ${filter === id ? "btn-active btn-primary" : ""}`} aria-pressed={filter === id} onClick={() => setFilter(id)}>{l} <span className="opacity-60">{count(id)}</span></button>
        ))}
        <label className="input input-sm input-bordered flex items-center gap-2 w-full sm:w-64"><Search size={14} /><input type="search" aria-label="Rechercher" placeholder="Rechercher une stack" value={text} onChange={(e) => setText(e.target.value)} /></label>
      </div>
      {err && <div role="alert" className="alert alert-error text-sm">{err}</div>}
      {shown.length === 0 && <div className="alert">Aucune stack ne correspond.</div>}
      {servers.map((srv) => (
        <section key={srv} className="space-y-2" data-testid={`liens-${srv}`}>
          <h2 className="font-semibold">{srv} <span className="badge badge-ghost badge-sm">{shown.filter((s) => s.serveur === srv).length}</span></h2>
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
            {shown.filter((s) => s.serveur === srv).map((s) => <Card key={s.stack} s={s} canEdit={me.role === "operator"} busy={busy === s.stack} onDraft={(a) => draft(s.stack, a)} />)}
          </div>
        </section>
      ))}
    </div>
  );
}
