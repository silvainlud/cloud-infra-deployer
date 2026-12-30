import { ArrowLeft, Check, GitPullRequest } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { api, ApiError } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { WizardEntry, WizardPreview, WizardSelection } from "../types";

export default function DockerImagesAssistant() {
  const wizard = useAsync(api.dockerImagesWizard, []);
  const [choice, setChoice] = useState<Record<string, { tag: string; confirm: boolean }>>({});
  const [preview, setPreview] = useState<WizardPreview>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [pr, setPr] = useState<{ url: string; number: number }>();
  const editable = (wizard.data?.entries ?? []).filter((e) => e.editable);
  const others = (wizard.data?.entries ?? []).filter((e) => !e.editable);
  const selections = useMemo<WizardSelection[]>(() => Object.entries(choice).filter(([, c]) => c.tag.trim()).map(([id, c]) => ({ id, tag: c.tag.trim(), confirm: c.confirm })), [choice]);
  const run = async (publish: boolean) => {
    setBusy(true); setError(undefined);
    try {
      if (publish) setPr(await api.dockerImagesPublish(selections));
      else setPreview(await api.dockerImagesPreview(selections));
    } catch (e) { setError(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setBusy(false); }
  };
  /** Cocher la confirmation recalcule l'aperçu : « publiable » dépend de cette confirmation. */
  const setConfirm = (id: string, confirm: boolean) => {
    const next = { ...choice, [id]: { ...(choice[id] ?? { tag: "", confirm: false }), confirm } };
    setChoice(next);
    const list = Object.entries(next).filter(([, c]) => c.tag.trim()).map(([k, c]) => ({ id: k, tag: c.tag.trim(), confirm: c.confirm }));
    api.dockerImagesPreview(list).then(setPreview).catch((e) => setError(e instanceof ApiError ? e.message : (e as Error).message));
  };
  const set = (id: string, patch: Partial<{ tag: string; confirm: boolean }>) => { setPreview(undefined); setChoice((c) => ({ ...c, [id]: { ...(c[id] ?? { tag: "", confirm: false }), ...patch } })); };
  const row = (e: WizardEntry) => (
    <div key={e.id} className="rounded-box border border-base-300 p-3 space-y-1.5" data-testid="assistant-entree">
      <div className="font-medium text-sm">{e.id} <code className="text-xs text-base-content/60">{e.reference}</code></div>
      <div className="flex flex-wrap gap-1.5">
        {e.candidates.map((c) => <button key={c.tag} className="btn btn-xs btn-outline" title={c.label} onClick={() => set(e.id, { tag: c.tag })}>{c.tag}</button>)}
        {e.prefill && !choice[e.id] && <button className="btn btn-xs btn-primary" onClick={() => set(e.id, { tag: e.prefill! })}>Pré-remplir {e.prefill}</button>}
      </div>
      <input className="input input-bordered input-sm w-full max-w-xs font-mono" placeholder="Version cible" aria-label={`Version cible de ${e.id}`} value={choice[e.id]?.tag ?? ""} onChange={(ev) => set(e.id, { tag: ev.target.value })} />
      {e.reason && <div className="text-xs text-warning">{e.reason}</div>}
    </div>
  );
  return (
    <div className="space-y-4" data-testid="assistant-images">
      <Link to="/images-docker" className="btn btn-ghost btn-sm gap-1 -ml-2"><ArrowLeft size={15} /> Images Docker</Link>
      <PageHero icon={GitPullRequest} titre="Préciser des versions" sousTitre="Une seule pull request : rien n'est fusionné, déployé ni modifié dans Coolify. Les entrées pilotées par une variable ne sont jamais remplacées." />
      {pr ? (
        <div role="status" className="alert alert-success"><Check size={18} /><a className="link" href={pr.url} target="_blank" rel="noreferrer">Pull request #{pr.number} créée</a><Link to="/images-docker" className="btn btn-sm ml-auto">Retour aux images</Link></div>
      ) : (
        <>
          {error && <div role="alert" className="alert alert-error text-sm">{error}</div>}
          <div className="space-y-2">
            {wizard.loading && !wizard.data && <span className="loading loading-spinner" />}
            {editable.map(row)}
            {!editable.length && wizard.data && <div className="text-sm text-base-content/60">Aucune entrée modifiable : `latest` et tags numériques à moins de trois composants uniquement.</div>}
            {others.length > 0 && <details className="text-xs text-base-content/60"><summary>{others.length} entrée(s) non modifiable(s)</summary>{others.map((e) => <div key={e.id}>{e.id} : {e.reason}</div>)}</details>}
          </div>
          {preview && (
            <section className="space-y-2 rounded-box border border-base-300 bg-base-100 p-4" data-testid="apercu-assistant">
              <h2 className="font-semibold">Aperçu</h2>
              {preview.selections.map((s) => (
                <div key={s.id} className="text-xs">
                  <span className="font-medium">{s.id}</span>
                  {s.change && <div className="font-mono">- {s.change.before.trim()}<br />+ {s.change.after.trim()}</div>}
                  {s.blocking.map((b) => <div key={b} className="text-error">{b}</div>)}
                  {s.warnings.map((w) => <div key={w} className="text-warning">{w}</div>)}
                  {s.needs_confirmation && (
                    <label className="label cursor-pointer justify-start gap-2"><input type="checkbox" className="checkbox checkbox-xs" checked={choice[s.id]?.confirm ?? false} onChange={(ev) => setConfirm(s.id, ev.target.checked)} /><span className="text-warning">Je confirme : {s.needs_confirmation}</span></label>
                  )}
                </div>
              ))}
              {preview.files.map((f) => <pre key={f.path} className="bg-base-200 rounded p-2 text-xs overflow-x-auto">{f.diff}</pre>)}
              {preview.publisher_unavailable && <div className="text-xs text-warning">{preview.publisher_unavailable}</div>}
            </section>
          )}
          <div className="flex flex-wrap gap-2 justify-end">
            <Link to="/images-docker" className="btn btn-ghost">Annuler</Link>
            <button className="btn btn-outline" disabled={busy || !selections.length} onClick={() => void run(false)} data-testid="apercu">Aperçu</button>
            <button className="btn btn-primary" disabled={busy || !preview?.publishable} onClick={() => void run(true)} data-testid="publier">{busy && <span className="loading loading-spinner loading-sm" />} Créer la pull request</button>
          </div>
        </>
      )}
    </div>
  );
}
