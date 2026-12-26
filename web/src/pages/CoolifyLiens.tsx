// Liaisons stack ↔ Coolify : état de chaque .coolify.yaml contre ce que Coolify déclare (lecture seule), correction proposée, brouillon.
import { CircleCheck, CloudOff, ExternalLink, FileQuestion, FileX, GitPullRequest, ListChecks, Search, TriangleAlert, Undo2, Wrench, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useOutletContext } from "react-router-dom";
import { api, ApiError } from "../api";
import DiffView, { lineDiff } from "../components/DiffView";
import IconeTooltip from "../components/IconeTooltip";
import StackIcon from "../components/StackIcon";
import { equipeLabel } from "../format";
import { useAsync } from "../hooks";
import type { LienEtat, LienProposition, LienRessource, LienStack } from "../types";
import type { ConformiteCtx } from "./Conformite";

const ETAT: Record<LienEtat, { label: string; detail: string; icon: typeof CircleCheck; tone: "ok" | "warn" | "bad" | "muted"; border: string }> = {
  lie: { label: "Lié", detail: "le .coolify.yaml correspond à la ressource Coolify", icon: CircleCheck, tone: "ok", border: "border-base-300" },
  manquant: { label: "Liaison manquante", detail: "aucune entrée .coolify.yaml pour cette stack", icon: FileQuestion, tone: "warn", border: "border-warning/60" },
  incoherent: { label: "Incohérent avec Coolify", detail: "le fichier diffère de ce que Coolify déclare", icon: TriangleAlert, tone: "bad", border: "border-error/60" },
  illisible: { label: "Fichier illisible", detail: "le .coolify.yaml ne respecte pas le schéma", icon: FileX, tone: "bad", border: "border-error/60" },
  non_verifiable: { label: "Non vérifiable", detail: "l'API Coolify de l'équipe n'a pas pu être lue", icon: CloudOff, tone: "muted", border: "border-base-300" },
};
type Filter = "tous" | "a_corriger" | "lies";

const cle = (r: LienRessource) => `${r.equipe}/${r.uuid}`;
const libelle = (r: LienRessource) => `${r.nom} · ${r.type}${r.projet ? ` · ${r.projet}${r.environnement ? `/${r.environnement}` : ""}` : ""}${r.serveur ? ` · ${r.serveur}` : ""}`;

// Choix manuel parmi les ressources Coolify lues côté serveur (jetons jamais exposés) ; l'aperçu n'enregistre rien.
function Choix({ s, busy, ressources, onClose, onDraft }: { s: LienStack; busy: boolean; ressources: LienRessource[]; onClose: () => void; onDraft: (r: { equipe: string; uuid: string }) => void }) {
  const [sel, setSel] = useState("");
  const [apercu, setApercu] = useState<LienProposition>();
  const [err, setErr] = useState<string>();
  const r = ressources.find((x) => cle(x) === sel);
  const pick = async (k: string) => {
    setSel(k); setApercu(undefined); setErr(undefined);
    const x = ressources.find((y) => cle(y) === k);
    if (!x) return;
    try { setApercu(await api.conformiteApercu(s.stack, x.equipe, x.uuid)); } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); }
  };
  const equipes = [...new Set(ressources.map((x) => x.equipe))].sort();
  return (
    <div className="space-y-2 rounded-box border border-base-300 p-2" data-testid="choix-ressource">
      <div className="flex items-center gap-2">
        <select className="select select-sm select-bordered flex-1 min-w-0" aria-label="Ressource Coolify" value={sel} onChange={(e) => pick(e.target.value)} data-testid="liste-ressources">
          <option value="">Choisir une ressource Coolify…</option>
          {equipes.map((t) => (
            <optgroup key={t} label={`Équipe ${equipeLabel(t)}`}>
              {ressources.filter((x) => x.equipe === t).map((x) => (
                <option key={cle(x)} value={cle(x)} disabled={!!x.liee_a && x.liee_a !== s.stack}>{libelle(x)}{x.liee_a && x.liee_a !== s.stack ? ` (déjà liée : ${x.liee_a})` : ""}</option>
              ))}
            </optgroup>
          ))}
        </select>
        <button className="btn btn-ghost btn-xs btn-square" aria-label="Fermer le choix" onClick={onClose}><X size={14} /></button>
      </div>
      {ressources.length === 0 && <div className="text-xs text-base-content/60">Aucune ressource Coolify lisible (voir les équipes illisibles ci-dessus).</div>}
      {err && <div role="alert" className="text-xs text-error" data-testid="choix-erreur">{err}</div>}
      {apercu && (
        <div className="space-y-1" data-testid="apercu-choix">
          <div className="text-xs text-base-content/60"><code>{apercu.fichier}</code>{apercu.avant === null ? " (nouveau fichier)" : ""} — {apercu.explication}</div>
          <DiffView diff={lineDiff(apercu.avant, apercu.apres)} testId="diff-choix" />
        </div>
      )}
      <div className="flex justify-end">
        <button className="btn btn-primary btn-xs" disabled={!r || !apercu || busy} onClick={() => r && onDraft({ equipe: r.equipe, uuid: r.uuid })} data-testid="ajouter-choix"><GitPullRequest size={13} /> Ajouter au brouillon</button>
      </div>
    </div>
  );
}

function Card({ s, canEdit, busy, ressources, onDraft }: { s: LienStack; canEdit: boolean; busy: boolean; ressources: LienRessource[] | undefined; onDraft: (a: "ajouter" | "retirer", r?: { equipe: string; uuid: string }) => void }) {
  const [choix, setChoix] = useState(false);
  const e = ETAT[s.etat];
  const p = s.proposition;
  const why = !canEdit ? "Rôle opérateur requis" : !p ? "Aucune correction proposable (ambiguïté ou ressource introuvable dans Coolify)" : "";
  return (
    <div className={`card bg-base-100 border ${s.attente ? "border-base-300" : e.border}`} data-testid="carte-lien" data-stack={s.stack} data-etat={s.attente ? "en_cours" : s.etat} aria-busy={!!s.attente}>
      <div className="card-body gap-2 p-4">
        <div className="flex items-center gap-2">
          <StackIcon stack={s.stack} server={s.serveur} />
          <h3 className="font-mono text-sm font-semibold flex-1 truncate" title={s.stack}>{s.stack}</h3>
          {s.attente
            ? <span className="loading loading-spinner loading-xs" role="status" aria-label="Lecture de Coolify en cours" data-testid="lien-en-cours" />
            : <IconeTooltip icon={e.icon} tone={e.tone} size={18} label={e.label} detail={e.detail} testId="etat-lien" data={{ etat: s.etat }} />}
        </div>
        {s.attente && (
          <div className="space-y-2" data-testid="squelette">
            <div className="skeleton h-3 w-3/4" />
            <div className="skeleton h-3 w-1/2" />
            <div className="text-xs text-base-content/60">{s.attente === "*" ? "Recherche de la ressource Coolify…" : `Lecture de Coolify (équipe ${equipeLabel(s.attente)})…`}</div>
          </div>
        )}
        {s.ressource && <div className="text-xs text-base-content/70">Ressource <code>{s.ressource.nom || s.ressource.uuid}</code> · {s.ressource.type} · équipe {equipeLabel(s.equipe ?? "")}</div>}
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
        {choix && ressources && <Choix s={s} busy={busy} ressources={ressources} onClose={() => setChoix(false)} onDraft={(r) => { onDraft("ajouter", r); setChoix(false); }} />}
        <div className={`card-actions items-center justify-between mt-1 ${s.attente ? "hidden" : ""}`}>
          <span className="text-xs">
            {s.brouillon === "en_attente" && <span className="badge badge-primary badge-soft badge-sm" data-testid="dans-brouillon">Dans le brouillon</span>}
            {s.brouillon === "obsolete" && <span className="badge badge-warning badge-sm" data-testid="brouillon-obsolete">Brouillon obsolète</span>}
            {s.brouillon === "propose" && s.pr && <a className="link inline-flex items-center gap-1" href={s.pr} target="_blank" rel="noreferrer" data-testid="pr-lien">Pull request proposée <ExternalLink size={11} /></a>}
          </span>
          {s.brouillon === "en_attente" || s.brouillon === "obsolete" ? (
            <button className="btn btn-ghost btn-xs" disabled={!canEdit || busy} onClick={() => onDraft("retirer")} data-testid="retirer"><Undo2 size={13} /> Retirer du brouillon</button>
          ) : s.brouillon !== "propose" ? (
            <span className="inline-flex gap-1">
              {s.etat !== "illisible" && !choix && (
                <span className="tooltip tooltip-left" data-tip={canEdit ? "Choisir à la main la ressource Coolify" : "Rôle opérateur requis"} title={canEdit ? "Choisir à la main la ressource Coolify" : "Rôle opérateur requis"}>
                  <button className="btn btn-ghost btn-xs" disabled={!canEdit || busy || !ressources} onClick={() => setChoix(true)} data-testid="choisir"><ListChecks size={13} /> Choisir…</button>
                </span>
              )}
              {p && (
                <span className="tooltip tooltip-left" data-tip={why} title={why}>
                  <button className="btn btn-primary btn-xs" disabled={!canEdit || busy} onClick={() => onDraft("ajouter")} data-testid="ajouter"><GitPullRequest size={13} /> Ajouter au brouillon</button>
                </span>
              )}
            </span>
          ) : null}
        </div>
      </div>
    </div>
  );
}

type EtatEquipe = "en_cours" | "ok" | "erreur";

export default function CoolifyLiens() {
  const { me, refresh, version } = useOutletContext<ConformiteCtx>();
  const res = useAsync(api.conformiteRessources, [version]);
  const [stacks, setStacks] = useState<LienStack[]>();
  const [equipes, setEquipes] = useState<Record<string, EtatEquipe>>({});
  const [illisibles, setIllisibles] = useState<Record<string, string>>({});
  const [erreurs, setErreurs] = useState<Record<string, string>>({});
  const [fatal, setFatal] = useState<string>();
  const [filter, setFilter] = useState<Filter>("tous");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<string>();
  const [err, setErr] = useState<string>();
  const token = useRef(0);
  const known = useRef<{ equipes: string[]; manquantes: boolean } | undefined>(undefined);

  // Fusionne des cartes complétées par une étape dans la liste (par stack).
  const merge = (list: LienStack[]) => setStacks((cur) => (cur ? cur.map((c) => list.find((n) => n.stack === c.stack) ?? c) : cur));

  // Étape Coolify d'une équipe puis des stacks sans fichier ; une équipe en erreur (429…) n'arrête pas les autres.
  const steps = useCallback(async (tk: number, eq: string[], manquantes: boolean) => {
    setEquipes(Object.fromEntries(eq.map((t) => [t, "en_cours" as EtatEquipe])));
    setErreurs({});
    await Promise.all(eq.map(async (t) => {
      try {
        const r = await api.conformiteEtape(t);
        if (tk !== token.current) return;
        merge(r.stacks);
        setIllisibles((cur) => ({ ...Object.fromEntries(Object.entries(cur).filter(([k]) => k !== t)), ...r.equipes_illisibles }));
        setEquipes((cur) => ({ ...cur, [t]: "ok" }));
      } catch (e) {
        if (tk !== token.current) return;
        setErreurs((cur) => ({ ...cur, [t]: e instanceof ApiError ? e.message : String(e) }));
        setEquipes((cur) => ({ ...cur, [t]: "erreur" }));
        setStacks((cur) => cur?.map((c) => (c.attente === t ? { ...c, attente: undefined, etat: "non_verifiable" } : c)));
      }
    }));
    if (tk !== token.current || !manquantes) return;
    try { merge((await api.conformiteEtape()).stacks); } catch { setStacks((cur) => cur?.map((c) => (c.attente === "*" ? { ...c, attente: undefined } : c))); }
  }, []);

  const load = useCallback(async (initial: boolean) => {
    const tk = ++token.current;
    try {
      if (initial || !known.current) {
        const l = await api.conformiteLocal();
        if (tk !== token.current) return;
        known.current = { equipes: l.equipes, manquantes: l.manquantes };
        setStacks(l.stacks); setFatal(undefined);
      }
      await steps(tk, known.current.equipes, known.current.manquantes);
    } catch (e) { if (tk === token.current) setFatal(e instanceof ApiError ? e.message : String(e)); }
  }, [steps]);

  // Premier affichage et changement de version : stacks locales tout de suite, Coolify ensuite.
  useEffect(() => { load(true); return () => { token.current++; }; }, [load, version]);

  if (!stacks) return fatal
    ? <div role="alert" className="alert alert-error">{fatal}</div>
    : <div className="space-y-3" data-testid="chargement-liens" aria-busy="true">{[0, 1, 2].map((i) => <div key={i} className="skeleton h-20 w-full" />)}</div>;
  const draft = async (stack: string, a: "ajouter" | "retirer", r?: { equipe: string; uuid: string }) => {
    setBusy(stack); setErr(undefined);
    try {
      await api.conformiteBrouillon(stack, a, r);
      // Tout de suite sur la carte ; les étapes Coolify (mises en cache côté serveur) confirment ensuite.
      setStacks((cur) => cur?.map((c) => (c.stack === stack ? { ...c, brouillon: a === "ajouter" ? "en_attente" : null } : c)));
      refresh(); load(false);
    } catch (e) { setErr(e instanceof ApiError ? e.message : String(e)); } finally { setBusy(undefined); }
  };
  const needle = text.trim().toLowerCase();
  const pending = (s: LienStack) => !!s.attente;
  const isFix = (s: LienStack) => !pending(s) && s.etat !== "lie";
  const match = (s: LienStack) => filter === "tous" || (filter === "lies" ? !pending(s) && s.etat === "lie" : isFix(s));
  const shown = stacks.filter((s) => match(s) && (!needle || s.stack.toLowerCase().includes(needle)));
  const servers = [...new Set(shown.map((s) => s.serveur))].sort();
  const done = stacks.filter((s) => !pending(s));
  const n = (e: LienEtat) => done.filter((s) => s.etat === e).length;
  const enCours = stacks.length - done.length;
  const count = (f: Filter) => stacks.filter((s) => f === "tous" || (f === "lies" ? !pending(s) && s.etat === "lie" : isFix(s))).length;
  return (
    <div className="space-y-4">
      <p className="text-sm text-base-content/70">Chaque stack déployable doit avoir une entrée <code>.coolify.yaml</code> qui la relie à sa ressource Coolify. L'état est comparé à Coolify en <strong>lecture seule</strong> ; la correction proposée n'est écrite dans cloud-infra que par la pull request.</p>
      <div className="flex flex-wrap items-center gap-2" data-testid="resume-liens">
        <span className="badge badge-success badge-soft">{n("lie")} liées</span>
        {n("manquant") > 0 && <span className="badge badge-warning badge-soft">{n("manquant")} manquantes</span>}
        {n("incoherent") > 0 && <span className="badge badge-error badge-soft">{n("incoherent")} incohérentes</span>}
        {n("illisible") > 0 && <span className="badge badge-error badge-soft">{n("illisible")} illisibles</span>}
        {n("non_verifiable") > 0 && <span className="badge badge-ghost">{n("non_verifiable")} non vérifiables</span>}
        {enCours > 0 && <span className="badge badge-info badge-soft gap-1" data-testid="resume-en-cours"><span className="loading loading-spinner loading-xs" /> {enCours} en cours de lecture</span>}
      </div>
      {Object.keys(equipes).length > 0 && (
        <div className="flex flex-wrap items-center gap-2 text-xs" data-testid="equipes-chargement" aria-live="polite">
          <span className="text-base-content/60">Coolify :</span>
          {Object.entries(equipes).map(([t, e]) => (
            <span key={t} className={`badge badge-sm gap-1 ${e === "erreur" ? "badge-error badge-soft" : e === "ok" && !illisibles[t] ? "badge-success badge-soft" : e === "ok" ? "badge-warning badge-soft" : "badge-ghost"}`} data-testid="equipe-etat" data-equipe={t} data-etat={e === "ok" && illisibles[t] ? "illisible" : e}>
              {e === "en_cours" && <span className="loading loading-spinner loading-xs" />}{equipeLabel(t)}
            </span>
          ))}
        </div>
      )}
      {Object.entries(illisibles).map(([t, m]) => (
        <div key={t} role="note" className="alert alert-soft text-sm" data-testid="equipe-illisible"><CloudOff size={16} /> Équipe Coolify « {equipeLabel(t)} » illisible : {m}. Seuls les contrôles locaux ont été faits pour ses stacks.</div>
      ))}
      {Object.entries(erreurs).map(([t, m]) => (
        <div key={t} role="alert" className="alert alert-error alert-soft text-sm" data-testid="equipe-erreur"><TriangleAlert size={16} /> Lecture de l'équipe « {equipeLabel(t)} » impossible : {m}</div>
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
            {shown.filter((s) => s.serveur === srv).map((s) => <Card key={s.stack} s={s} canEdit={me.role === "operator"} busy={busy === s.stack} ressources={res.data?.ressources} onDraft={(a, r) => draft(s.stack, a, r)} />)}
          </div>
        </section>
      ))}
    </div>
  );
}
