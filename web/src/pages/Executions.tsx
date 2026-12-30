// Page « Exécutions » : la liste des tâches (GET /api/tasks) avec ses filtres. Tout l'état (filtres, tri, page) vit dans l'URL :
// copier l'adresse suffit à partager la vue. Les lectures périodiques de l'état courant sont écartées sauf demande.
import { PageHero } from "../components/PageHero";
import { Check, CornerDownRight, History, Link2, RefreshCw, Search, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { api, READ_TASKS, searchTasks } from "../api";
import { StatusBadge } from "../components/Badges";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { fmtMs, durationMs, ORIGINES, PERIODES, STATUTS } from "../stats";
import type { RunStatus, TaskQuery } from "../types";

const SIZES = [25, 50, 100];
const TRIS = [{ id: "debut", label: "Début" }, { id: "fin", label: "Fin" }, { id: "pipeline", label: "Pipeline" }, { id: "statut", label: "État" }];
const DAY_RE = /^\d{4}-\d{2}-\d{2}$/;

/** Filtres lus de l'URL (valeurs inconnues ignorées, jamais d'erreur). */
export interface Filtres {
  pipeline: string; statuts: RunStatus[]; origine: string; acteur: string; ressource: string; q: string;
  periode: string; depuis: string; avant: string; tri: string; ordre: "asc" | "desc"; page: number; taille: number; lectures: boolean; enfants: boolean;
}
export function lireFiltres(sp: URLSearchParams): Filtres {
  const g = (k: string) => sp.get(k) ?? "";
  const page = Number.parseInt(g("page"), 10), taille = Number.parseInt(g("taille"), 10);
  const custom = DAY_RE.test(g("depuis")) || DAY_RE.test(g("avant"));
  return {
    pipeline: g("pipeline"), origine: g("origine"), acteur: g("acteur"), ressource: g("ressource"), q: g("q"),
    statuts: g("statut").split(",").filter((s): s is RunStatus => STATUTS.some((x) => x.id === s)),
    periode: custom ? "perso" : PERIODES.some((p) => p.id === g("periode")) ? g("periode") : "tout",
    depuis: DAY_RE.test(g("depuis")) ? g("depuis") : "", avant: DAY_RE.test(g("avant")) ? g("avant") : "",
    tri: TRIS.some((t) => t.id === g("tri")) ? g("tri") : "debut", ordre: g("ordre") === "asc" ? "asc" : "desc",
    page: page > 0 ? page : 1, taille: SIZES.includes(taille) ? taille : 25, lectures: g("lectures") === "1", enfants: g("enfants") === "1",
  };
}

/** Requête `GET /api/tasks` correspondant aux filtres (la période prédéfinie se résout à l'instant `now`). */
export function requete(f: Filtres, now = Date.now()): TaskQuery {
  const q: TaskQuery = { limit: f.taille, offset: (f.page - 1) * f.taille, tri: f.tri as TaskQuery["tri"], ordre: f.ordre };
  if (f.pipeline) q.pipeline = f.pipeline; else if (!f.lectures) q.exclure = READ_TASKS.join(",");
  if (f.statuts.length) q.statut = f.statuts.join(",");
  if (f.origine) q.origine = f.origine;
  if (f.acteur) q.acteur = f.acteur;
  if (f.ressource) q.ressource = f.ressource;
  if (f.q) q.q = f.q;
  if (f.enfants) q.enfants = "oui";
  if (f.periode === "perso") {
    if (f.depuis) q.depuis = new Date(`${f.depuis}T00:00:00`).toISOString();
    if (f.avant) { const d = new Date(`${f.avant}T00:00:00`); d.setDate(d.getDate() + 1); q.avant = d.toISOString(); } // jour inclus
  } else { const ms = PERIODES.find((p) => p.id === f.periode)?.ms; if (ms) q.depuis = new Date(now - ms).toISOString(); }
  return q;
}

/** Champ texte dont la valeur n'atteint l'URL qu'après une courte pause de frappe. */
function ChampTexte({ nom, valeur, onChange, ...p }: { nom: string; valeur: string; onChange: (v: string) => void; placeholder: string; label: string; list?: string; icon?: boolean }) {
  const [v, setV] = useState(valeur);
  const last = useRef(valeur);
  useEffect(() => { if (valeur !== last.current) { last.current = valeur; setV(valeur); } }, [valeur]);
  useEffect(() => {
    if (v === last.current) return;
    const t = setTimeout(() => { last.current = v; onChange(v); }, 300);
    return () => clearTimeout(t);
  }, [v, onChange]);
  return (
    <label className="form-control min-w-0">
      <span className="label-text text-xs mb-1 block text-base-content/70">{p.label}</span>
      <span className="input input-sm w-full flex items-center gap-2">
        {p.icon && <Search size={14} className="text-base-content/50 shrink-0" />}
        <input className="grow min-w-0" value={v} onChange={(e) => setV(e.target.value)} placeholder={p.placeholder} list={p.list} spellCheck={false} data-testid={`filtre-${nom}`} />
        {v && <button type="button" className="text-base-content/50 hover:text-base-content" aria-label={`Effacer ${p.label}`} onClick={() => setV("")}><X size={14} /></button>}
      </span>
    </label>
  );
}

export default function Executions() {
  const [sp, setSp] = useSearchParams();
  const f = useMemo(() => lireFiltres(sp), [sp]);
  const pipelines = useAsync(api.pipelines, []);
  const [copied, setCopied] = useState(false);

  /** Dernière valeur des paramètres, tenue à jour de façon synchrone : deux changements rapprochés (avant le rendu suivant) se cumulent au lieu de s'écraser. */
  const courant = useRef(sp);
  courant.current = sp;
  /** Modifie des paramètres d'URL ; tout changement de filtre revient à la première page. */
  const set = (patch: Record<string, string | null>, keepPage = false) => {
    const n = new URLSearchParams(courant.current);
    for (const [k, v] of Object.entries(patch)) { if (v) n.set(k, v); else n.delete(k); }
    if (!keepPage || n.get("page") === "1") n.delete("page");
    if (n.get("tri") === "debut") n.delete("tri");
    if (n.get("ordre") === "desc") n.delete("ordre");
    if (n.get("taille") === "25") n.delete("taille");
    if (n.get("periode") === "tout") n.delete("periode");
    if (n.get("lectures") !== "1") n.delete("lectures");
    courant.current = n;
    setSp(n, { replace: true });
  };
  const reinit = () => { courant.current = new URLSearchParams(); setSp(courant.current, { replace: true }); };
  const toggleStatut = (s: RunStatus) => set({ statut: (f.statuts.includes(s) ? f.statuts.filter((x) => x !== s) : [...f.statuts, s]).join(",") || null });

  const qs = useMemo(() => JSON.stringify(requete(f)), [f]);
  const res = useAsync(() => searchTasks(requete(f)), [qs], (v) => (v?.taches.some((t) => t.status === "running") ? 3000 : null));
  // Suggestions d'acteurs et de ressources : ceux des tâches affichées, jamais une liste figée.
  const acteurs = useMemo(() => [...new Set((res.data?.taches ?? []).map((t) => t.trigger.actor).filter(Boolean))], [res.data]);

  const total = res.data?.total ?? 0;
  const pages = Math.max(1, Math.ceil(total / f.taille));
  const actifs = [f.pipeline, f.statuts.length ? "s" : "", f.origine, f.acteur, f.ressource, f.q, f.periode !== "tout" ? "p" : "", f.lectures ? "l" : "", f.enfants ? "e" : ""].filter(Boolean).length;
  const pipelineIds = useMemo(() => { const ids = (pipelines.data ?? []).map((p) => p.id); return f.pipeline && !ids.includes(f.pipeline) ? [f.pipeline, ...ids] : ids; }, [pipelines.data, f.pipeline]);
  const titre = (id: string) => pipelines.data?.find((p) => p.id === id)?.title;

  const copy = async () => {
    try { await navigator.clipboard.writeText(location.href); setCopied(true); setTimeout(() => setCopied(false), 1500); } catch { /* presse-papiers refusé : l'adresse reste dans la barre */ }
  };

  return (
    <div className="space-y-4">
      <PageHero icon={History} titre="Exécutions" actions={<div className="flex items-center gap-1">
          <button className="btn btn-ghost btn-sm" onClick={copy} data-testid="copier-lien">{copied ? <Check size={16} /> : <Link2 size={16} />} {copied ? "Lien copié" : "Copier le lien"}</button>
          <button className="btn btn-ghost btn-sm" onClick={res.reload}><RefreshCw size={16} /> Actualiser</button>
        </div>} />

      <section aria-label="Filtres" className="card bg-base-100 border border-base-300 ui-carte ui-neutre" data-testid="filtres">
        <div className="card-body p-4 gap-3">
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <ChampTexte nom="q" label="Recherche" placeholder="id, résumé, ressource…" valeur={f.q} onChange={(v) => set({ q: v.trim() || null })} icon />
            <label className="form-control min-w-0">
              <span className="label-text text-xs mb-1 block text-base-content/70">Pipeline</span>
              <select className="select select-sm w-full" value={f.pipeline} onChange={(e) => set({ pipeline: e.target.value || null })} data-testid="filtre-pipeline">
                <option value="">Toutes</option>
                {pipelineIds.map((id) => <option key={id} value={id}>{titre(id) ? `${titre(id)} (${id})` : id}</option>)}
              </select>
            </label>
            <label className="form-control min-w-0">
              <span className="label-text text-xs mb-1 block text-base-content/70">Origine</span>
              <select className="select select-sm w-full" value={f.origine} onChange={(e) => set({ origine: e.target.value || null })} data-testid="filtre-origine">
                <option value="">Toutes</option>
                {ORIGINES.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
                {f.origine && !ORIGINES.some((o) => o.id === f.origine) && <option value={f.origine}>{f.origine}</option>}
              </select>
            </label>
            <label className="form-control min-w-0">
              <span className="label-text text-xs mb-1 block text-base-content/70">Période</span>
              <select className="select select-sm w-full" value={f.periode} onChange={(e) => { const v = e.target.value; set({ periode: v === "tout" ? null : v === "perso" ? null : v, depuis: v === "perso" ? new Date().toISOString().slice(0, 10) : null, avant: null }); }} data-testid="filtre-periode">
                {PERIODES.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
                <option value="perso">Dates précises…</option>
              </select>
            </label>
            <ChampTexte nom="acteur" label="Acteur" placeholder="nom exact ou dépôt GitHub" valeur={f.acteur} onChange={(v) => set({ acteur: v.trim() || null })} list="acteurs-suggeres" />
            <ChampTexte nom="ressource" label="Ressource" placeholder="alias de ressources.yaml" valeur={f.ressource} onChange={(v) => set({ ressource: v.trim() || null })} />
            {f.periode === "perso" && (
              <>
                <label className="form-control"><span className="label-text text-xs mb-1 block text-base-content/70">Du</span>
                  <input type="date" className="input input-sm w-full" value={f.depuis} max={f.avant || undefined} onChange={(e) => set({ depuis: e.target.value || null })} data-testid="filtre-depuis" /></label>
                <label className="form-control"><span className="label-text text-xs mb-1 block text-base-content/70">Au (inclus)</span>
                  <input type="date" className="input input-sm w-full" value={f.avant} min={f.depuis || undefined} onChange={(e) => set({ avant: e.target.value || null })} data-testid="filtre-avant" /></label>
              </>
            )}
          </div>
          <datalist id="acteurs-suggeres">{acteurs.map((a) => <option key={a} value={a} />)}</datalist>
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs text-base-content/70 mr-1">État</span>
            {STATUTS.map((s) => (
              <button key={s.id} type="button" aria-pressed={f.statuts.includes(s.id)} data-testid={`statut-${s.id}`} onClick={() => toggleStatut(s.id)}
                className={`btn btn-xs ${f.statuts.includes(s.id) ? "btn-primary" : "btn-outline"}`}>{s.label}</button>
            ))}
            <label className="label cursor-pointer gap-2 text-xs ml-2" title={`Inclut ${READ_TASKS.join(", ")}`}>
              <input type="checkbox" className="checkbox checkbox-xs" checked={f.lectures} onChange={(e) => set({ lectures: e.target.checked ? "1" : null })} data-testid="filtre-lectures" />
              Lectures d'état
            </label>
            <label className="label cursor-pointer gap-2 text-xs" title="Les tâches enfants (lancées par une autre tâche) sont masquées par défaut">
              <input type="checkbox" className="checkbox checkbox-xs" checked={f.enfants} onChange={(e) => set({ enfants: e.target.checked ? "1" : null })} data-testid="filtre-enfants" />
              Tâches enfants
            </label>
            <div className="flex-1" />
            <label className="flex items-center gap-1 text-xs text-base-content/70 whitespace-nowrap">Trier par
              <select className="select select-xs" value={f.tri} onChange={(e) => set({ tri: e.target.value })} data-testid="filtre-tri">{TRIS.map((t) => <option key={t.id} value={t.id}>{t.label}</option>)}</select>
              <select className="select select-xs" value={f.ordre} onChange={(e) => set({ ordre: e.target.value })} aria-label="Ordre" data-testid="filtre-ordre"><option value="desc">décroissant</option><option value="asc">croissant</option></select>
            </label>
            {actifs > 0 && <button className="btn btn-ghost btn-xs" onClick={reinit} data-testid="reinitialiser"><X size={14} /> Réinitialiser ({actifs})</button>}
          </div>
        </div>
      </section>

      {res.error && <div role="alert" data-testid="erreur-executions" className="alert alert-error">Exécutions indisponibles : {res.error.message}</div>}
      <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
        <table className="table" data-testid="table-executions">
          <thead><tr><th>Exécution</th><th>Pipeline</th><th>État</th><th>Origine</th><th>Début</th><th>Durée</th><th>Résumé</th></tr></thead>
          <tbody>
            {res.data?.taches.map((r) => (
              <tr key={r.id} className="hover:bg-base-200" data-testid="ligne-execution">
                <td><Link className="link link-primary font-mono text-sm" to={`/runs/${r.id}`}>{r.id}</Link>{r.parent_id && <Link className="badge badge-ghost badge-sm ml-2 gap-1" to={`/runs/${r.parent_id}`} title={`Tâche enfant de ${r.parent_id}`} data-testid="badge-enfant"><CornerDownRight size={11} />enfant</Link>}</td>
                <td><button className="link link-hover" title="Filtrer sur cette pipeline" onClick={() => set({ pipeline: r.pipeline })}>{r.pipeline}</button></td>
                <td><StatusBadge status={r.status} /></td>
                <td className="text-sm"><button className="link link-hover" title="Filtrer sur cet acteur" onClick={() => set({ acteur: r.trigger.actor })}>{r.trigger.actor || "—"}</button><span className="text-base-content/50"> · {r.trigger.kind}</span></td>
                <td className="whitespace-nowrap">{fmtDate(r.started_at)}</td>
                <td className="whitespace-nowrap">{r.finished_at ? fmtMs(durationMs(r)) : "—"}</td>
                <td className="text-base-content/70">{typeof r.params?.ressource === "string" && <button className="badge badge-ghost badge-sm font-mono mr-2" title="Filtrer sur cette ressource" onClick={() => set({ ressource: r.params!.ressource })}>{r.params.ressource}</button>}{r.summary}</td>
              </tr>
            ))}
            {res.loading && !res.data && <tr><td colSpan={7} className="text-center py-8"><span className="loading loading-spinner" /></td></tr>}
            {res.data?.taches.length === 0 && (
              <tr><td colSpan={7} className="text-center text-base-content/60 py-8" data-testid="aucune-execution">
                {actifs ? "Aucune exécution ne correspond à ces filtres." : "Aucune exécution pour l'instant."}
                {actifs > 0 && <> <button className="link" onClick={reinit}>Réinitialiser les filtres</button></>}
              </td></tr>
            )}
          </tbody>
        </table>
      </div>

      {res.data && (
        <div className="flex flex-wrap items-center justify-between gap-2 text-sm" data-testid="pagination">
          <span className="text-base-content/70" data-testid="compteur">
            {total === 0 ? "0 exécution" : `${res.data.offset + 1}–${res.data.offset + res.data.taches.length} sur ${total}`}
          </span>
          <div className="flex items-center gap-2">
            <label className="flex items-center gap-1 text-xs text-base-content/70 whitespace-nowrap">Par page
              <select className="select select-xs" value={f.taille} onChange={(e) => set({ taille: e.target.value })} data-testid="taille">{SIZES.map((s) => <option key={s}>{s}</option>)}</select>
            </label>
            <div className="join">
              <button className="btn btn-sm join-item" disabled={f.page <= 1} onClick={() => set({ page: String(f.page - 1) }, true)} data-testid="page-precedente">Précédent</button>
              <span className="btn btn-sm join-item no-animation pointer-events-none">Page {f.page} / {pages}</span>
              <button className="btn btn-sm join-item" disabled={f.page >= pages} onClick={() => set({ page: String(f.page + 1) }, true)} data-testid="page-suivante">Suivant</button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
