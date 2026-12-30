import { AlertTriangle, CircleHelp, GitPullRequest, PackageOpen, RefreshCw, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { api, ApiError } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { DockerImage, DockerImageInventory } from "../types";
import { ageFr, EtatBadge, idPath, ImageLogo, imageLogo, POLITIQUE, ScanChips, SOURCE_AGE, STATUT, StatutImage } from "./dockerImagesShared";

/** Ligne d'une image dans sa stack : logo, référence, versions, état, analyses. Tout est cliquable vers la page de détail. */
function ImageCard({ image, operator, onRefresh, refreshing }: { image: DockerImage; operator: boolean; onRefresh: () => void; refreshing: boolean }) {
  const selection = image.versions.result?.selection;
  // Les tags composés (`14-vectorchord0.4.3-pgvectors0.2.1`) peuvent être très longs : chaque bloc se replie (min-w-0, break-all)
  // et la ligne se découpe en deux niveaux au lieu de s'étaler sur une seule rangée.
  const tag = "badge badge-lg h-auto min-h-6 max-w-full whitespace-normal break-all py-1 font-mono text-xs";
  return (
    <div className="flex items-center gap-x-6 px-4 py-3" data-testid="docker-image">
     <div className="min-w-0 flex-1 space-y-2.5">
      <div className="flex items-center gap-3">
        <ImageLogo image={image} />
        <div className="min-w-0 flex-1">
          <Link to={`/images-docker/${idPath(image.id)}`} className="font-medium link link-hover" data-testid="ouvrir-image">{image.service}</Link>
          <div><code className="break-all text-xs text-base-content/70">{image.reference}</code></div>
          {image.resolution && (
            <div className="text-[11px] text-base-content/60 break-words">
              {image.resolution.variable} → {image.resolution.tag ?? "non résolue"}
              {image.resolution.source && <> · {image.resolution.source.kind === "deployer" ? `application ${image.resolution.source.application}` : `Coolify ${image.resolution.source.resource}`}</>}
            </div>
          )}
          <div className="text-[11px] text-base-content/50">âge min. {ageFr(image.min_age_seconds)} ({SOURCE_AGE[image.min_age_source]}) · règle {POLITIQUE[image.update_policy]}</div>
        </div>
      </div>
      <div className="pl-[52px] min-w-0 space-y-1">
        <div className="min-w-0 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className={`${tag} badge-ghost`} title="Tag effectif">{image.effective_tag ?? "—"}</span>
            {selection?.suggested && <><span className="text-base-content/40">→</span><span className={`${tag} badge-info badge-outline`} title="Version suggérée">{selection.suggested.tag}</span></>}
          </div>
          {selection?.more_precise && <div className="text-[11px] text-base-content/55 break-all">version plus précise de la série : <span className="font-mono">{selection.more_precise.tag}</span></div>}
          {image.versions.error && <div className="text-xs text-error break-words">{image.versions.error.message}</div>}
          {image.warnings.slice(0, 2).map((w) => <div key={w.code + w.message} className="text-[11px] text-warning break-words">{w.message}</div>)}
        </div>
      </div>
     </div>
      <div className="w-44 shrink-0 space-y-1 whitespace-nowrap" data-testid="colonne-analyses">
        <div><ScanChips slot={image.scan_current} titre="Actuelle" /></div>
        {image.scan_suggested && <div><ScanChips slot={image.scan_suggested} titre="Suggérée" /></div>}
      </div>
      <div className="w-56 shrink-0 flex items-center justify-end gap-2" data-testid="colonne-etat">
        <div className="text-right space-y-0.5">
          <StatutImage status={image.status} />
          <div><EtatBadge state={image.versions.state} /></div>
        </div>
        <button className="btn btn-ghost btn-sm btn-square" onClick={onRefresh} disabled={!operator || refreshing} title={operator ? "Actualiser cette image" : "Rôle opérateur requis"} aria-label={`Actualiser ${image.id}`} data-testid="actualiser-entree"><RefreshCw size={15} className={refreshing ? "animate-spin" : ""} /></button>
      </div>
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

export default function DockerImages() {
  const me = useAsync(api.me, []);
  // Tant qu'un traitement est en attente ou en cours, la vue est relue (aucun appel réseau côté serveur, cache seulement).
  const result = useAsync<DockerImageInventory>(api.dockerImages, [], (value) => (value?.busy ? 4000 : null));
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("all");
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
          <Link to="/images-docker/assistant" className={`btn btn-outline btn-sm ${operator ? "" : "btn-disabled"}`} aria-disabled={!operator} title={operator ? undefined : "Rôle opérateur requis"} data-testid="ouvrir-assistant"><GitPullRequest size={15} /> Préciser des versions</Link>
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
    </div>
  );
}
