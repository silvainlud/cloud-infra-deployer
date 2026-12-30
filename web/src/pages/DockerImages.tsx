import { AlertTriangle, Check, CircleHelp, Clock3, GitPullRequest, History, Hourglass, PackageOpen, RefreshCw, Search, ShieldAlert, ShieldCheck, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { api, ApiError } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { DockerImage, DockerImageDetail, DockerImageInventory, DockerImageUpdateStatus, ScanSlot, TreatmentState, VulnSeverity, WizardEntry, WizardPreview, WizardSelection } from "../types";

const STATUT: Record<DockerImageUpdateStatus, { label: string; tone: string; icon: typeof Check }> = {
  pending: { label: "En attente", tone: "text-base-content/60", icon: Hourglass },
  update_available: { label: "Mise à jour disponible", tone: "text-info", icon: Clock3 },
  up_to_date: { label: "À jour", tone: "text-success", icon: Check },
  latest_by_convention: { label: "latest : à jour par convention", tone: "text-warning", icon: CircleHelp },
  age_blocked: { label: "Version trop récente", tone: "text-warning", icon: Clock3 },
  policy_blocked: { label: "Bloquée par la règle", tone: "text-warning", icon: ShieldAlert },
  policy_disabled: { label: "Vérification désactivée", tone: "text-base-content/60", icon: CircleHelp },
  not_comparable: { label: "Non comparable", tone: "text-base-content/60", icon: CircleHelp },
  variable_unresolved: { label: "Variable non résolue", tone: "text-warning", icon: CircleHelp },
  registry_unavailable: { label: "Registre indisponible", tone: "text-error", icon: AlertTriangle },
};
const ETAT: Record<TreatmentState, string> = { pending: "en attente", running: "en cours", available: "disponible", stale: "périmé", error: "erreur" };
const POLITIQUE = { major: "majeure autorisée", minor: "mineure max.", patch: "correctif max.", none: "désactivée" };
const GRAVITE: VulnSeverity[] = ["critical", "high", "medium", "low", "unknown"];
const GRAVITE_LABEL: Record<VulnSeverity, string> = { critical: "critique", high: "haute", medium: "moyenne", low: "basse", unknown: "inconnue" };

const dateFr = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleString("fr-FR") : "—");
function ageFr(seconds: number) {
  if (seconds === 0) return "aucune attente";
  if (seconds % 86400 === 0) return `${seconds / 86400} j`;
  if (seconds % 3600 === 0) return `${seconds / 3600} h`;
  return `${Math.round(seconds / 60)} min`;
}
const SOURCE_AGE = { built_in: "valeur intégrée", default: "defaults", image: "règle de l'image" };

function EtatBadge({ state }: { state: TreatmentState }) {
  const tone = state === "available" ? "badge-success" : state === "error" ? "badge-error" : state === "stale" ? "badge-warning" : "badge-ghost";
  return <span className={`badge badge-sm ${tone}`}>{state === "running" && <span className="loading loading-spinner loading-xs mr-1" />}{ETAT[state]}</span>;
}

function Scan({ slot, titre }: { slot: ScanSlot; titre: string }) {
  if (!slot.enabled) return <div className="text-xs text-base-content/55">{titre} : scan désactivé</div>;
  if (slot.unavailable_reason) return <div className="text-xs text-base-content/55">{titre} : {slot.unavailable_reason}</div>;
  const report = slot.report.result;
  return (
    <div className="text-xs" data-testid="scan-slot">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="font-medium">{titre}</span><EtatBadge state={slot.report.state} />
        {report && GRAVITE.filter((g) => report.counts[g]).map((g) => <span key={g} className={`badge badge-xs ${g === "critical" || g === "high" ? "badge-error" : g === "medium" ? "badge-warning" : "badge-ghost"}`}>{report.counts[g]} {GRAVITE_LABEL[g]}</span>)}
        {report && report.vulnerabilities.length === 0 && <span className="text-success inline-flex items-center gap-0.5"><ShieldCheck size={12} /> aucune</span>}
      </div>
      {report && <div className="text-base-content/50">{report.method === "sbom" ? "SBOM" : "image"} · {dateFr(report.scanned_at)}</div>}
      {slot.identification.state === "error" && <div className="text-error">{slot.identification.error?.message}</div>}
      {slot.report.state === "error" && <div className="text-error">{slot.report.error?.message}</div>}
    </div>
  );
}

function ImageRow({ image, operator, onOpen, onRefresh, refreshing }: { image: DockerImage; operator: boolean; onOpen: () => void; onRefresh: () => void; refreshing: boolean }) {
  const state = STATUT[image.status];
  const Icon = state.icon;
  const selection = image.versions.result?.selection;
  return (
    <tr data-testid="docker-image">
      <td className="align-top">
        <button className="link link-hover font-medium text-left" onClick={onOpen} data-testid="ouvrir-image">{image.stack}</button>
        <div className="text-xs text-base-content/60">{image.service}</div>
      </td>
      <td className="align-top">
        <code className="break-all text-xs" title={image.reference}>{image.reference}</code>
        {image.resolution && (
          <div className="text-[11px] text-base-content/60">
            {image.resolution.variable} → {image.resolution.tag ?? "non résolue"}
            {image.resolution.source && <> · {image.resolution.source.kind === "deployer" ? `application ${image.resolution.source.application}` : `Coolify ${image.resolution.source.resource}`}</>}
          </div>
        )}
        <div className="text-[11px] text-base-content/50">âge min. {ageFr(image.min_age_seconds)} ({SOURCE_AGE[image.min_age_source]}) · règle {POLITIQUE[image.update_policy]}</div>
      </td>
      <td className="font-mono text-sm align-top">{image.effective_tag ?? "—"}</td>
      <td className="font-mono text-sm align-top">{selection?.suggested?.tag ?? "—"}{selection?.more_precise && <div className="text-[11px] text-base-content/55">précise : {selection.more_precise.tag}</div>}</td>
      <td className="align-top">
        <span className={`inline-flex items-start gap-1.5 text-sm ${state.tone}`}><Icon size={15} className="mt-0.5 shrink-0" />{state.label}</span>
        <div className="mt-0.5"><EtatBadge state={image.versions.state} /></div>
        {image.versions.error && <div className="text-xs text-error mt-0.5">{image.versions.error.message}</div>}
        {image.warnings.slice(0, 2).map((w) => <div key={w.code + w.message} className="text-[11px] text-warning mt-0.5">{w.message}</div>)}
      </td>
      <td className="align-top space-y-1.5">
        <Scan slot={image.scan_current} titre="Actuelle" />
        {image.scan_suggested && <Scan slot={image.scan_suggested} titre="Suggérée" />}
      </td>
      <td className="align-top">
        <button className="btn btn-ghost btn-xs" onClick={onRefresh} disabled={!operator || refreshing} title={operator ? "Actualiser cette image" : "Rôle opérateur requis"} data-testid="actualiser-entree"><RefreshCw size={13} className={refreshing ? "animate-spin" : ""} /></button>
      </td>
    </tr>
  );
}

function Detail({ id, onClose }: { id: string; onClose: () => void }) {
  const detail = useAsync<DockerImageDetail>(() => api.dockerImageDetail(id), [id]);
  const d = detail.data;
  return (
    <div className="modal modal-open" role="dialog" aria-label="Détail de l'image" data-testid="fiche-image">
      <div className="modal-box max-w-3xl">
        <button className="btn btn-sm btn-circle btn-ghost absolute right-2 top-2" onClick={onClose} aria-label="Fermer"><X size={16} /></button>
        <h3 className="font-semibold text-lg">{id}</h3>
        {detail.error && <div role="alert" className="alert alert-error mt-3 text-sm">{detail.error.message}</div>}
        {d && (
          <div className="mt-3 space-y-4 text-sm">
            <section>
              <div className="font-medium">Ressource</div>
              <div className="text-base-content/70">Serveur {d.resource.server ?? "inconnu"} · stack {d.resource.stack} · <code>{d.resource.file}</code></div>
              {d.resource.coolify ? <div className="text-base-content/70">Coolify : {d.resource.coolify.coolify} / {d.resource.coolify.name} ({d.resource.coolify.kind})</div> : <div className="text-base-content/55">Aucun lien Coolify dans le catalogue.</div>}
            </section>
            <section>
              <div className="font-medium">Référence</div>
              <code className="text-xs break-all">{d.entry.reference}</code>
              {d.entry.warnings.map((w) => <div key={w.code + w.message} className="text-xs text-warning">{w.message}</div>)}
            </section>
            <section>
              <div className="font-medium flex items-center gap-1"><History size={15} /> Historique Git</div>
              <p className="text-xs text-base-content/60">{d.history_notice}</p>
              {d.history.limits.map((l) => <div key={l} className="alert alert-warning py-1 px-2 text-xs mt-1" data-testid="limite-historique">{l}</div>)}
              {d.history.entries.length ? (
                <ul className="mt-2 space-y-1.5">
                  {d.history.entries.map((e) => (
                    <li key={e.commit} className="text-xs">
                      <span className="font-mono">{e.commit}</span> · {dateFr(e.date)} · {e.author}
                      <div>{e.subject}</div>
                      <div className="font-mono text-base-content/70">{e.before ?? "∅"} → {e.after ?? "∅"}</div>
                    </li>
                  ))}
                </ul>
              ) : <div className="text-xs text-base-content/55 mt-1">Aucun changement de référence connu.</div>}
            </section>
            <section className="space-y-1.5">
              <Scan slot={d.entry.scan_current} titre="Analyse actuelle" />
              {d.entry.scan_suggested && <Scan slot={d.entry.scan_suggested} titre="Analyse suggérée" />}
              {d.entry.scan_current.report.result?.vulnerabilities.slice(0, 20).map((v) => (
                <div key={v.id + v.package} className="text-xs"><span className="font-mono">{v.id}</span> · {v.package} {v.installed_version}{v.fixed_version && ` → ${v.fixed_version}`} · {GRAVITE_LABEL[v.severity]}</div>
              ))}
            </section>
          </div>
        )}
        {detail.loading && !d && <span className="loading loading-spinner" />}
      </div>
      <div className="modal-backdrop" onClick={onClose} />
    </div>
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
  const [detail, setDetail] = useState<string>();
  const [assistant, setAssistant] = useState(false);
  const [refreshing, setRefreshing] = useState<string>();
  const [actionError, setActionError] = useState<string>();
  const operator = me.data?.role === "operator";
  const images = result.data?.images ?? [];
  const pending = useRef(0);
  const refresh = async (entree?: string) => {
    setActionError(undefined); setRefreshing(entree ?? "*"); pending.current += 1;
    try { await api.refreshDockerImages(entree); setTimeout(() => void result.reload(), 800); }
    catch (e) { setActionError(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setRefreshing(undefined); }
  };
  const filtered = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    return images
      .filter((image) => status === "all" || image.status === status)
      .filter((image) => !q || `${image.stack} ${image.service} ${image.reference} ${image.repository}`.toLocaleLowerCase().includes(q))
      .sort((a, b) => Number(b.status === "update_available") - Number(a.status === "update_available") || a.stack.localeCompare(b.stack) || a.service.localeCompare(b.service));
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

          {filtered.length ? (
            <div className="overflow-x-auto rounded-box border border-base-300 bg-base-100">
              <table className="table table-zebra">
                <thead><tr><th>Stack / service</th><th>Référence</th><th>Tag effectif</th><th>Suggestion</th><th>État</th><th>Vulnérabilités</th><th /></tr></thead>
                <tbody>{filtered.map((image) => <ImageRow key={image.id} image={image} operator={operator} onOpen={() => setDetail(image.id)} onRefresh={() => void refresh(image.id)} refreshing={refreshing === image.id} />)}</tbody>
              </table>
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
      {detail && <Detail id={detail} onClose={() => setDetail(undefined)} />}
      {assistant && <Assistant onClose={() => { setAssistant(false); void result.reload(); }} />}
    </div>
  );
}
