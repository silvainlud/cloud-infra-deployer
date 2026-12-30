import { AlertTriangle, Check, CircleHelp, GitPullRequest, PackageOpen, RefreshCw, Search, X } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { api, ApiError } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { DockerImage, DockerImageInventory, WizardEntry, WizardPreview, WizardSelection } from "../types";
import { ageFr, EtatBadge, idPath, ImageLogo, imageLogo, POLITIQUE, ScanChips, SOURCE_AGE, STATUT, StatutImage } from "./dockerImagesShared";

/** Ligne d'une image dans sa stack : logo, référence, versions, état, analyses. Tout est cliquable vers la page de détail. */
function ImageCard({ image, operator, onRefresh, refreshing }: { image: DockerImage; operator: boolean; onRefresh: () => void; refreshing: boolean }) {
  const selection = image.versions.result?.selection;
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3" data-testid="docker-image">
      <ImageLogo image={image} />
      <div className="min-w-0 flex-1 basis-56">
        <Link to={`/images-docker/${idPath(image.id)}`} className="font-medium link link-hover" data-testid="ouvrir-image">{image.service}</Link>
        <div><code className="break-all text-xs text-base-content/70" title={image.reference}>{image.reference}</code></div>
        {image.resolution && (
          <div className="text-[11px] text-base-content/60">
            {image.resolution.variable} → {image.resolution.tag ?? "non résolue"}
            {image.resolution.source && <> · {image.resolution.source.kind === "deployer" ? `application ${image.resolution.source.application}` : `Coolify ${image.resolution.source.resource}`}</>}
          </div>
        )}
        <div className="text-[11px] text-base-content/50">âge min. {ageFr(image.min_age_seconds)} ({SOURCE_AGE[image.min_age_source]}) · règle {POLITIQUE[image.update_policy]}</div>
      </div>
      <div className="flex items-center gap-1.5 font-mono text-sm basis-40">
        <span className="badge badge-ghost">{image.effective_tag ?? "—"}</span>
        {selection?.suggested && <><span className="text-base-content/40">→</span><span className="badge badge-info badge-outline">{selection.suggested.tag}</span></>}
        {selection?.more_precise && <span className="badge badge-ghost badge-sm" title="Version plus précise de la même série">{selection.more_precise.tag}</span>}
      </div>
      <div className="basis-48 space-y-0.5">
        <StatutImage status={image.status} />
        <div className="flex items-center gap-1"><EtatBadge state={image.versions.state} />{image.versions.error && <span className="text-xs text-error truncate" title={image.versions.error.message}>{image.versions.error.message}</span>}</div>
        {image.warnings.slice(0, 1).map((w) => <div key={w.code + w.message} className="text-[11px] text-warning">{w.message}</div>)}
      </div>
      <div className="basis-48 space-y-1">
        <div><ScanChips slot={image.scan_current} titre="Actuelle" /></div>
        {image.scan_suggested && <div><ScanChips slot={image.scan_suggested} titre="Suggérée" /></div>}
      </div>
      <button className="btn btn-ghost btn-sm btn-square" onClick={onRefresh} disabled={!operator || refreshing} title={operator ? "Actualiser cette image" : "Rôle opérateur requis"} aria-label={`Actualiser ${image.id}`} data-testid="actualiser-entree"><RefreshCw size={15} className={refreshing ? "animate-spin" : ""} /></button>
    </div>
  );
}

/** Regroupement par ressource (stack) : logos, serveur, nombre de mises à jour, puis les images de la stack. */
function StackCard({ stack, images, operator, onRefresh, refreshing }: { stack: string; images: DockerImage[]; operator: boolean; onRefresh: (id: string) => void; refreshing?: string }) {
  const updates = images.filter((i) => i.status === "update_available").length;
  const [server, ...rest] = stack.split("/");
  const logos = [...new Set(images.map(imageLogo).filter((l): l is string => !!l))];
  return (
    <section className="rounded-box border border-base-300 bg-base-100 overflow-hidden" data-testid="stack-images">
      <header className="flex flex-wrap items-center gap-3 px-4 py-3 bg-base-200/50 border-b border-base-300">
        <div className="flex items-center -space-x-1.5" aria-hidden>
          {logos.slice(0, 4).map((l) => <span key={l} className="grid place-items-center w-8 h-8 rounded-full bg-base-100 border border-base-300"><img src={l} alt="" className="w-5 h-5 object-contain" /></span>)}
          {!logos.length && <span className="grid place-items-center w-8 h-8 rounded-full bg-base-100 border border-base-300"><PackageOpen size={16} className="text-base-content/50" /></span>}
        </div>
        <div>
          <h2 className="font-semibold leading-tight">{rest.length ? rest.join("/") : stack}</h2>
          {rest.length > 0 && <div className="text-xs text-base-content/60">serveur {server}</div>}
        </div>
        <span className="badge badge-outline badge-sm">{images.length} image{images.length > 1 ? "s" : ""}</span>
        {updates > 0 && <span className="badge badge-info badge-sm">{updates} mise{updates > 1 ? "s" : ""} à jour</span>}
      </header>
      <div className="divide-y divide-base-300">
        {images.map((image) => <ImageCard key={image.id} image={image} operator={operator} onRefresh={() => onRefresh(image.id)} refreshing={refreshing === image.id} />)}
      </div>
    </section>
  );
}

function Assistant({ onClose }: { onClose: () => void }) {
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
    <div className="modal modal-open" role="dialog" aria-label="Assistant de pull request" data-testid="assistant-images">
      <div className="modal-box max-w-4xl">
        <button className="btn btn-sm btn-circle btn-ghost absolute right-2 top-2" onClick={onClose} aria-label="Fermer"><X size={16} /></button>
        <h3 className="font-semibold text-lg flex items-center gap-2"><GitPullRequest size={18} /> Préciser des versions par pull request</h3>
        <p className="text-sm text-base-content/70 mt-1">Une seule pull request est créée : rien n'est fusionné, déployé ni modifié dans Coolify. Les entrées pilotées par une variable ne sont jamais remplacées.</p>
        {pr ? (
          <div role="status" className="alert alert-success mt-4"><Check size={18} /><a className="link" href={pr.url} target="_blank" rel="noreferrer">Pull request #{pr.number} créée</a></div>
        ) : (
          <>
            {error && <div role="alert" className="alert alert-error mt-3 text-sm">{error}</div>}
            <div className="mt-3 space-y-2 max-h-[40vh] overflow-y-auto">
              {wizard.loading && !wizard.data && <span className="loading loading-spinner" />}
              {editable.map(row)}
              {!editable.length && wizard.data && <div className="text-sm text-base-content/60">Aucune entrée modifiable : `latest` et tags numériques à moins de trois composants uniquement.</div>}
              {others.length > 0 && <details className="text-xs text-base-content/60"><summary>{others.length} entrée(s) non modifiable(s)</summary>{others.map((e) => <div key={e.id}>{e.id} : {e.reason}</div>)}</details>}
            </div>
            {preview && (
              <div className="mt-4 space-y-2" data-testid="apercu-assistant">
                {preview.selections.map((s) => (
                  <div key={s.id} className="text-xs">
                    <span className="font-medium">{s.id}</span>
                    {s.change && <div className="font-mono">- {s.change.before.trim()}<br />+ {s.change.after.trim()}</div>}
                    {s.blocking.map((b) => <div key={b} className="text-error">{b}</div>)}
                    {s.warnings.map((w) => <div key={w} className="text-warning">{w}</div>)}
                    {s.needs_confirmation && (
                      <label className="label cursor-pointer justify-start gap-2"><input type="checkbox" className="checkbox checkbox-xs" checked={choice[s.id]?.confirm ?? false} onChange={(ev) => set(s.id, { confirm: ev.target.checked })} /><span className="text-warning">Je confirme : {s.needs_confirmation}</span></label>
                    )}
                  </div>
                ))}
                {preview.files.map((f) => <pre key={f.path} className="bg-base-200 rounded p-2 text-xs overflow-x-auto">{f.diff}</pre>)}
                {preview.publisher_unavailable && <div className="text-xs text-warning">{preview.publisher_unavailable}</div>}
              </div>
            )}
            <div className="modal-action">
              <button className="btn btn-ghost" onClick={onClose}>Fermer</button>
              <button className="btn btn-outline" disabled={busy || !selections.length} onClick={() => void run(false)} data-testid="apercu">Aperçu</button>
              <button className="btn btn-primary" disabled={busy || !preview?.publishable} onClick={() => void run(true)} data-testid="publier">{busy && <span className="loading loading-spinner loading-sm" />} Créer la pull request</button>
            </div>
          </>
        )}
      </div>
      <div className="modal-backdrop" onClick={onClose} />
    </div>
  );
}

export default function DockerImages() {
  const me = useAsync(api.me, []);
  // Tant qu'un traitement est en attente ou en cours, la vue est relue (aucun appel réseau côté serveur, cache seulement).
  const result = useAsync<DockerImageInventory>(api.dockerImages, [], (value) => (value?.busy ? 4000 : null));
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("all");
  const [assistant, setAssistant] = useState(false);
  const [refreshing, setRefreshing] = useState<string>();
  const [actionError, setActionError] = useState<string>();
  const operator = me.data?.role === "operator";
  const images = result.data?.images ?? [];
  const refresh = async (entree?: string) => {
    setActionError(undefined); setRefreshing(entree ?? "*");
    try { await api.refreshDockerImages(entree); setTimeout(() => void result.reload(), 800); }
    catch (e) { setActionError(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setRefreshing(undefined); }
  };
  const groups = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    const byStack = new Map<string, DockerImage[]>();
    for (const image of images) {
      if (status !== "all" && image.status !== status) continue;
      if (q && !`${image.stack} ${image.service} ${image.reference} ${image.repository}`.toLocaleLowerCase().includes(q)) continue;
      byStack.set(image.stack, [...(byStack.get(image.stack) ?? []), image]);
    }
    const count = (l: DockerImage[]) => l.filter((i) => i.status === "update_available").length;
    return [...byStack.entries()]
      .map(([stack, list]) => [stack, [...list].sort((a, b) => a.service.localeCompare(b.service))] as [string, DockerImage[]])
      .sort((a, b) => count(b[1]) - count(a[1]) || a[0].localeCompare(b[0]));
  }, [images, query, status]);
  const updates = images.filter((image) => image.status === "update_available").length;

  return (
    <div className="space-y-5">
      <PageHero
        icon={PackageOpen}
        titre="Images Docker"
        sousTitre="Inventaire des images déclarées, versions disponibles et vulnérabilités."
        actions={<div className="flex gap-2">
          <button className="btn btn-outline btn-sm" onClick={() => setAssistant(true)} disabled={!operator} title={operator ? undefined : "Rôle opérateur requis"} data-testid="ouvrir-assistant"><GitPullRequest size={15} /> Préciser des versions</button>
          <button className="btn btn-outline btn-sm" onClick={() => void refresh()} disabled={!operator || refreshing === "*"} title={operator ? "Actualiser toutes les images" : "Rôle opérateur requis"} data-testid="actualiser-images"><RefreshCw size={15} className={refreshing === "*" || result.data?.busy ? "animate-spin" : ""} /> Actualiser</button>
        </div>}
      />

      <div role="note" className="alert bg-base-100 border border-base-300 text-sm">
        <CircleHelp size={18} className="shrink-0 text-info" />
        <span>Les versions affichées sont celles déclarées dans les fichiers Compose, pas une mesure de l’image active. Les registres sont consultés en lecture seule ; seul l’assistant peut proposer une pull request, jamais un déploiement ni une action Coolify.</span>
      </div>

      {actionError && <div role="alert" className="alert alert-error text-sm">{actionError}</div>}
      {result.error && (
        <div role="alert" className="alert alert-error">
          <AlertTriangle size={18} />
          <span>Impossible de charger l’inventaire : {result.error.message}</span>
          <button className="btn btn-sm" onClick={() => void result.reload()}>Réessayer</button>
        </div>
      )}

      {result.data && (
        <>
          <div className="flex flex-wrap gap-2 text-sm items-center">
            <span className="badge badge-outline">{images.length} image{images.length === 1 ? "" : "s"}</span>
            <span className={`badge ${updates ? "badge-info" : "badge-success"}`}>{updates} mise{updates === 1 ? "" : "s"} à jour disponible{updates === 1 ? "" : "s"}</span>
            <span className="text-xs text-base-content/50">Cache {result.data.cache.kind} · actualisation toutes les {ageFr(result.data.interval_seconds)}</span>
            {result.data.busy && <span className="badge badge-ghost gap-1"><span className="loading loading-spinner loading-xs" /> traitements en cours</span>}
          </div>
          {!result.data.cache.available && <div role="alert" className="alert alert-warning text-sm">Cache indisponible : {result.data.cache.error}. Les résultats ne peuvent pas être affichés.</div>}
          {result.data.cache.kind === "memory" && <div className="text-xs text-base-content/55">Cache mémoire du processus : les résultats sont perdus à chaque redémarrage (configurez DEPLOYER_REDIS_URL).</div>}

          <div className="flex flex-wrap gap-2">
            <label className="input input-bordered input-sm flex items-center gap-2 min-w-64">
              <Search size={15} className="text-base-content/50" />
              <input aria-label="Rechercher une image Docker" placeholder="Stack, service ou image" value={query} onChange={(event) => setQuery(event.target.value)} />
            </label>
            <select className="select select-bordered select-sm" aria-label="Filtrer par état" value={status} onChange={(event) => setStatus(event.target.value)}>
              <option value="all">Tous les états</option>
              {Object.entries(STATUT).map(([key, value]) => <option key={key} value={key}>{value.label}</option>)}
            </select>
          </div>

          {groups.length ? (
            <div className="space-y-4">
              {groups.map(([stack, list]) => <StackCard key={stack} stack={stack} images={list} operator={operator} onRefresh={(id) => void refresh(id)} refreshing={refreshing} />)}
            </div>
          ) : (
            <div className="rounded-box border border-base-300 bg-base-100">
              <div className="flex flex-col items-center gap-2 p-10 text-center text-base-content/65">
                <PackageOpen size={30} />
                <div className="font-medium">{images.length ? "Aucune image ne correspond aux filtres" : "Aucune image déclarée dans les fichiers Compose"}</div>
                {images.length > 0 && <button className="btn btn-ghost btn-sm" onClick={() => { setQuery(""); setStatus("all"); }}>Effacer les filtres</button>}
              </div>
            </div>
          )}
        </>
      )}
      {result.loading && !result.data && <div className="grid place-items-center py-12"><span className="loading loading-spinner loading-lg" aria-label="Chargement de l’inventaire" /></div>}
      {assistant && <Assistant onClose={() => { setAssistant(false); void result.reload(); }} />}
    </div>
  );
}
