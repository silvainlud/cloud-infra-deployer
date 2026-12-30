// Assistant « Préciser des versions » : étape 1, choisir une version par image (groupées par stack) ; étape 2, relire l'aperçu
// (lignes modifiées, avertissements, confirmations, diff) puis créer une seule pull request. Rien n'est fusionné ni déployé.
import Avertissements from "../components/Avertissements";
import { AlertTriangle, ArrowLeft, ArrowRight, Check, Clock3, GitPullRequest, Pencil } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { api, ApiError } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { WizardCandidate, WizardEntry, WizardPreview, WizardSelection } from "../types";
import { ImageLogo } from "./dockerImagesShared";

type Choice = { enabled: boolean; tag: string; confirm: boolean };

const split = (id: string) => { const i = id.lastIndexOf("/"); return { stack: id.slice(0, i), service: id.slice(i + 1) }; };
const repositoryOf = (reference: string) => { const i = reference.lastIndexOf(":"); return i > reference.lastIndexOf("/") ? reference.slice(0, i) : reference; };
const tagOf = (reference: string) => { const i = reference.lastIndexOf(":"); return i > reference.lastIndexOf("/") ? reference.slice(i + 1) : "latest"; };
const asImage = (e: WizardEntry) => ({ ...split(e.id), repository: repositoryOf(e.reference) });

function Etiquette({ c }: { c: WizardCandidate }) {
  if (c.eligibility.state === "too_recent") return <span className="badge badge-warning badge-xs gap-0.5"><Clock3 size={10} /> trop récente</span>;
  if (c.eligibility.state === "policy_blocked") return <span className="badge badge-warning badge-xs">hors règle</span>;
  if (c.eligibility.state === "age_unknown") return <span className="badge badge-ghost badge-xs">date inconnue</span>;
  return null;
}

function EntryCard({ entry, state, onToggle, onTag }: { entry: WizardEntry; state: Choice; onToggle: () => void; onTag: (tag: string) => void }) {
  const { enabled, tag } = state;
  const hasTag = tag.trim() !== "";
  return (
    <div className="flex items-start gap-3 px-4 py-3" data-testid="assistant-entree" data-active={enabled}>
      <input type="checkbox" className="checkbox checkbox-primary mt-2" checked={enabled} onChange={onToggle} aria-label={`Mettre à jour ${entry.id}`} data-testid="activer-entree" />
      <div className={`min-w-0 flex-1 space-y-2.5 transition-opacity ${enabled ? "" : "opacity-45"}`}>
        <div className="flex flex-wrap items-center gap-3">
          <ImageLogo image={asImage(entry)} size={36} />
          <div className="min-w-0 flex-1 basis-56">
            <div className="font-medium">{split(entry.id).service}</div>
            <code className="text-xs text-base-content/60 break-all">{entry.reference}</code>
          </div>
          <div className="flex flex-wrap items-center gap-1.5 font-mono text-sm min-w-0 max-w-full">
            <span className="badge badge-ghost h-auto min-h-6 max-w-full whitespace-normal break-all py-1 text-xs">{tagOf(entry.reference)}</span>
            <ArrowRight size={14} className="text-base-content/40" />
            <span className={`badge h-auto min-h-6 max-w-full whitespace-normal break-all py-1 text-xs ${hasTag ? "badge-info" : "badge-ghost badge-outline"}`}>{hasTag ? tag : "à choisir"}</span>
            {entry.reason && <Avertissements messages={[entry.reason]} />}
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 sm:pl-12">
          {entry.candidates.map((c) => (
            <button key={c.tag} type="button" disabled={!enabled} onClick={() => onTag(c.tag)}
              title={`${c.label}${c.published_at ? ` · publiée le ${new Date(c.published_at).toLocaleDateString("fr-FR")}` : ""}`}
              className={`btn btn-xs h-auto min-h-6 max-w-full whitespace-normal break-all py-1 gap-1 font-mono ${tag === c.tag ? "btn-info" : "btn-outline"} ${c.tag === entry.prefill ? "ring-1 ring-info/40" : ""}`} aria-pressed={tag === c.tag}>
              {c.tag}{c.tag === entry.prefill && <span className="badge badge-info badge-xs">suggérée</span>}<Etiquette c={c} />
            </button>
          ))}
          <input className="input input-bordered input-xs w-40 font-mono" placeholder="autre version" disabled={!enabled} aria-label={`Version cible de ${entry.id}`} value={entry.candidates.some((c) => c.tag === tag) ? "" : tag} onChange={(ev) => onTag(ev.target.value)} />
          {entry.prefill && tag !== entry.prefill && enabled && <button type="button" className="btn btn-ghost btn-xs" onClick={() => onTag(entry.prefill!)}>Revenir à la suggestion</button>}
        </div>
      </div>
    </div>
  );
}

export default function DockerImagesAssistant() {
  const wizard = useAsync(api.dockerImagesWizard, []);
  const [choice, setChoice] = useState<Record<string, Choice>>({});
  /** Par défaut : mise à jour désactivée, version cible = version suggérée (si elle existe). */
  const stateOf = (e: WizardEntry, c: Record<string, Choice> = choice): Choice => c[e.id] ?? { enabled: false, tag: e.prefill ?? "", confirm: false };
  const [preview, setPreview] = useState<WizardPreview>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [pr, setPr] = useState<{ url: string; number: number }>();
  const entries = wizard.data?.entries ?? [];
  const editable = entries.filter((e) => e.editable);
  const others = entries.filter((e) => !e.editable);
  const toList = (c: Record<string, Choice>): WizardSelection[] => editable.map((e) => ({ e, v: stateOf(e, c) })).filter(({ v }) => v.enabled && v.tag.trim()).map(({ e, v }) => ({ id: e.id, tag: v.tag.trim(), confirm: v.confirm }));
  const selections = useMemo(() => toList(choice), [choice, editable]);
  const incompletes = editable.filter((e) => { const v = stateOf(e); return v.enabled && !v.tag.trim(); }).length;
  const groups = useMemo(() => {
    const m = new Map<string, WizardEntry[]>();
    for (const e of editable) m.set(split(e.id).stack, [...(m.get(split(e.id).stack) ?? []), e]);
    return [...m.entries()].sort((a, b) => a[0].localeCompare(b[0]));
  }, [editable]);
  const fail = (e: unknown) => setError(e instanceof ApiError ? e.message : (e as Error).message);

  const update = (e: WizardEntry, patch: Partial<Choice>) => { setPreview(undefined); setChoice((c) => ({ ...c, [e.id]: { ...stateOf(e, c), confirm: false, ...patch } })); };
  const setMany = (list: WizardEntry[], enabled: boolean) => { setPreview(undefined); setChoice((c) => { const n = { ...c }; for (const e of list) { const v = stateOf(e, c); n[e.id] = { ...v, enabled: enabled && !!v.tag.trim(), confirm: false }; } return n; }); };
  const showPreview = async (next = choice) => {
    setBusy(true); setError(undefined);
    try { setPreview(await api.dockerImagesPreview(toList(next))); } catch (e) { fail(e); } finally { setBusy(false); }
  };
  /** Cocher une confirmation recalcule l'aperçu : « publiable » en dépend. */
  const confirm = (id: string, value: boolean) => {
    const e = editable.find((x) => x.id === id);
    if (!e) return;
    const next = { ...choice, [id]: { ...stateOf(e), confirm: value } };
    setChoice(next);
    void showPreview(next);
  };
  const publish = async () => {
    setBusy(true); setError(undefined);
    try { setPr(await api.dockerImagesPublish(selections)); } catch (e) { fail(e); } finally { setBusy(false); }
  };

  return (
    <div className="space-y-4" data-testid="assistant-images">
      <Link to="/images-docker" className="btn btn-ghost btn-sm gap-1 -ml-2"><ArrowLeft size={15} /> Images Docker</Link>
      <PageHero icon={GitPullRequest} titre="Préciser des versions" sousTitre="Choisissez une version par image : une seule pull request est créée. Rien n'est fusionné, déployé ni modifié dans Coolify ; une référence pilotée par variable n'est jamais remplacée." />

      {pr && (
        <div role="status" className="alert alert-success"><Check size={18} /><a className="link" href={pr.url} target="_blank" rel="noreferrer">Pull request #{pr.number} créée</a><Link to="/images-docker" className="btn btn-sm ml-auto">Retour aux images</Link></div>
      )}
      {error && <div role="alert" className="alert alert-error text-sm"><AlertTriangle size={16} />{error}</div>}

      {!pr && !preview && (
        <>
          {wizard.loading && !wizard.data && <span className="loading loading-spinner" />}
          {wizard.error && <div role="alert" className="alert alert-error text-sm">{wizard.error.message}</div>}
          <div className="space-y-4">
            {groups.map(([stack, list]) => {
              const actives = list.filter((e) => stateOf(e).enabled).length;
              return (
                <section key={stack} className="rounded-box border border-base-300 bg-base-100">
                  <header className="rounded-t-box flex items-center gap-3 px-4 py-2 bg-base-200/50 border-b border-base-300">
                    <input type="checkbox" className="checkbox checkbox-sm" aria-label={`Tout activer dans ${stack}`} checked={actives === list.length} ref={(el) => { if (el) el.indeterminate = actives > 0 && actives < list.length; }} onChange={(ev) => setMany(list, ev.target.checked)} />
                    <span className="font-semibold">{stack}</span>
                    <span className="text-xs text-base-content/55">{actives} sur {list.length} activée{actives > 1 ? "s" : ""}</span>
                  </header>
                  <div className="divide-y divide-base-300">
                    {list.map((e) => <EntryCard key={e.id} entry={e} state={stateOf(e)} onToggle={() => update(e, { enabled: !stateOf(e).enabled })} onTag={(tag) => update(e, { tag, enabled: tag.trim() ? true : stateOf(e).enabled })} />)}
                  </div>
                </section>
              );
            })}
            {!editable.length && wizard.data && <div className="rounded-box border border-base-300 bg-base-100 p-8 text-center text-sm text-base-content/65">Aucune image à préciser : seuls <code>latest</code> et les tags numériques à moins de trois composants sont proposés.</div>}
            {others.length > 0 && (
              <details className="rounded-box border border-base-300 bg-base-100 px-4 py-2 text-sm">
                <summary className="cursor-pointer text-base-content/70">{others.length} image{others.length > 1 ? "s" : ""} non modifiable{others.length > 1 ? "s" : ""}</summary>
                <ul className="mt-2 space-y-1.5">{others.map((e) => <li key={e.id} className="flex items-center gap-2 text-xs"><ImageLogo image={asImage(e)} size={24} /><span className="font-medium">{e.id}</span><span className="text-base-content/60">{e.reason}</span></li>)}</ul>
              </details>
            )}
          </div>
          <div className="sticky bottom-2 z-10 rounded-box border border-base-300 shadow bg-base-100/95 backdrop-blur px-4 py-3 flex flex-wrap items-center gap-3 justify-end">
            <span className="text-sm text-base-content/70 mr-auto">{selections.length} mise{selections.length > 1 ? "s" : ""} à jour activée{selections.length > 1 ? "s" : ""}{incompletes > 0 && <span className="text-warning"> · {incompletes} sans version</span>}</span>
            <button className="btn btn-ghost btn-sm" onClick={() => setMany(editable.filter((e) => e.prefill), true)}>Activer toutes les suggestions</button>
            <button className="btn btn-ghost btn-sm" disabled={!selections.length} onClick={() => setMany(editable, false)}>Tout désactiver</button>
            <Link to="/images-docker" className="btn btn-ghost btn-sm">Annuler</Link>
            <button className="btn btn-primary btn-sm" disabled={busy || !selections.length} onClick={() => void showPreview()} data-testid="apercu">{busy && <span className="loading loading-spinner loading-xs" />} Voir l'aperçu <ArrowRight size={15} /></button>
          </div>
        </>
      )}

      {!pr && preview && (
        <>
          <div className="space-y-3" data-testid="apercu-assistant">
            {preview.selections.map((s) => {
              const { stack, service } = split(s.id);
              const entry = entries.find((e) => e.id === s.id);
              return (
                <section key={s.id} className="rounded-box border border-base-300 bg-base-100 p-4 space-y-1.5">
                  <div className="flex items-center gap-3">
                    {entry && <ImageLogo image={asImage(entry)} size={32} />}
                    <div><div className="font-medium">{service}</div><div className="text-xs text-base-content/60">{stack}</div></div>
                    <Avertissements messages={s.warnings} />
                  </div>
                  {s.change && <div className="font-mono text-xs rounded bg-base-200 p-2"><div className="text-error">- {s.change.before.trim()}</div><div className="text-success">+ {s.change.after.trim()}</div></div>}
                  {s.blocking.map((b) => <div key={b} className="text-xs text-error flex items-center gap-1"><AlertTriangle size={12} />{b}</div>)}
                  {s.needs_confirmation && (
                    <label className="label cursor-pointer justify-start gap-2 py-0"><input type="checkbox" className="checkbox checkbox-xs" checked={choice[s.id]?.confirm ?? false} onChange={(ev) => confirm(s.id, ev.target.checked)} /><span className="text-xs text-warning">Je confirme : {s.needs_confirmation}</span></label>
                  )}
                </section>
              );
            })}
            {preview.files.map((f) => (
              <details key={f.path} className="rounded-box border border-base-300 bg-base-100 px-4 py-2">
                <summary className="cursor-pointer text-sm"><code className="text-xs">{f.path}</code> · diff complet</summary>
                <pre className="mt-2 bg-base-200 rounded p-2 text-xs overflow-x-auto">{f.diff}</pre>
              </details>
            ))}
            {preview.publisher_unavailable && <div className="alert alert-warning text-sm">{preview.publisher_unavailable}</div>}
          </div>
          <div className="sticky bottom-2 z-10 rounded-box border border-base-300 shadow bg-base-100/95 backdrop-blur px-4 py-3 flex flex-wrap items-center gap-3 justify-end">
            <span className="text-sm text-base-content/70 mr-auto">{preview.publishable ? "Prête à publier" : <>Publication bloquée : {raisonsBlocage(preview).join(" ; ")}</>}</span>
            <button className="btn btn-ghost btn-sm" onClick={() => setPreview(undefined)}><Pencil size={14} /> Modifier le choix</button>
            <button className="btn btn-primary btn-sm" disabled={busy || !preview.publishable} onClick={() => void publish()} data-testid="publier">{busy && <span className="loading loading-spinner loading-xs" />} Créer la pull request</button>
          </div>
        </>
      )}
    </div>
  );
}

/** Raisons concrètes d'une publication impossible (aucune ne doit rester implicite). */
function raisonsBlocage(p: WizardPreview): string[] {
  const r: string[] = [];
  const bloquees = p.selections.filter((s) => s.blocking.length).length;
  if (bloquees) r.push(`${bloquees} image${bloquees > 1 ? "s" : ""} en erreur (voir ci-dessus)`);
  const sansChangement = p.selections.filter((s) => !s.blocking.length && !s.change).length;
  if (sansChangement) r.push(`${sansChangement} image${sansChangement > 1 ? "s" : ""} sans modification à appliquer`);
  const aConfirmer = p.selections.filter((s) => s.needs_confirmation).length;
  if (aConfirmer) r.push(`${aConfirmer} confirmation${aConfirmer > 1 ? "s" : ""} à cocher`);
  if (p.publisher_unavailable) r.push(p.publisher_unavailable);
  if (!p.files.length && !r.length) r.push("aucun fichier à modifier");
  return r.length ? r : ["raison inconnue"];
}
