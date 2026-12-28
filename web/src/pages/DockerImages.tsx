import { AlertTriangle, Check, CircleHelp, Clock3, PackageOpen, RefreshCw, Search, ShieldAlert } from "lucide-react";
import { useMemo, useState } from "react";
import { api } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import type { DockerImage, DockerImageUpdateStatus } from "../types";

const STATUT: Record<DockerImageUpdateStatus, { label: string; tone: string; icon: typeof Check }> = {
  update_available: { label: "Mise à jour disponible", tone: "text-info", icon: Clock3 },
  up_to_date: { label: "À jour", tone: "text-success", icon: Check },
  policy_blocked: { label: "Bloquée par la règle", tone: "text-warning", icon: ShieldAlert },
  policy_disabled: { label: "Vérification désactivée", tone: "text-base-content/60", icon: CircleHelp },
  not_comparable: { label: "Non comparable", tone: "text-base-content/60", icon: CircleHelp },
  registry_unavailable: { label: "Registre indisponible", tone: "text-error", icon: AlertTriangle },
};

const POLITIQUE = { major: "majeure autorisée", minor: "mineure max.", patch: "correctif max.", none: "désactivée" };

function Ordre({ image }: { image: DockerImage }) {
  const state = STATUT[image.status];
  const Icon = state.icon;
  return (
    <span className={`inline-flex items-start gap-1.5 text-sm ${state.tone}`} title={image.detail ?? undefined}>
      <Icon size={15} className="mt-0.5 shrink-0" />
      <span>{state.label}{image.detail && <span className="block text-xs text-base-content/55">{image.detail}</span>}</span>
    </span>
  );
}

function ImageRow({ image }: { image: DockerImage }) {
  return (
    <tr data-testid="docker-image">
      <td className="align-top">
        <div className="font-medium">{image.stack}</div>
        <div className="text-xs text-base-content/60">{image.service}</div>
      </td>
      <td className="align-top">
        <code className="break-all text-xs" title={image.reference}>{image.reference}</code>
        <div className="text-[11px] text-base-content/50">déclarée dans Compose</div>
      </td>
      <td className="font-mono text-sm align-top">{image.current_tag ?? "—"}</td>
      <td className="font-mono text-sm align-top">{image.latest_tag ?? "—"}</td>
      <td className="font-mono text-sm align-top">{image.suggested_tag ?? "—"}</td>
      <td className="text-xs align-top">{POLITIQUE[image.update_policy]}</td>
      <td className="align-top"><Ordre image={image} /></td>
    </tr>
  );
}

export default function DockerImages() {
  const result = useAsync(api.dockerImages, []);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("all");
  const images = result.data?.images ?? [];
  const filtered = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    return images
      .filter((image) => status === "all" || image.status === status)
      .filter((image) => !q || `${image.stack} ${image.service} ${image.reference} ${image.repository}`.toLocaleLowerCase().includes(q))
      .sort((a, b) =>
        Number(b.status === "update_available") - Number(a.status === "update_available")
        || a.stack.localeCompare(b.stack)
        || a.service.localeCompare(b.service),
      );
  }, [images, query, status]);
  const updates = images.filter((image) => image.status === "update_available").length;

  return (
    <div className="space-y-5">
      <PageHero
        icon={PackageOpen}
        titre="Images Docker"
        sousTitre="Inventaire des images déclarées et suivi informatif des tags."
        actions={<button className="btn btn-outline btn-sm" onClick={() => void result.reload()} disabled={result.loading} data-testid="actualiser-images"><RefreshCw size={15} className={result.loading ? "animate-spin" : ""} /> Actualiser</button>}
      />

      <div role="note" className="alert bg-base-100 border border-base-300 text-sm">
        <CircleHelp size={18} className="shrink-0 text-info" />
        <span>Les versions affichées sont celles déclarées dans les fichiers Compose, pas une mesure de l’image active. La consultation des registres est en lecture seule : aucune image, configuration ou ressource Coolify n’est modifiée et aucun déploiement ni PR n’est déclenché.</span>
      </div>

      {result.error && (
        <div role="alert" className="alert alert-error">
          <AlertTriangle size={18} />
          <span>Impossible de charger l’inventaire : {result.error.message}</span>
          <button className="btn btn-sm" onClick={() => void result.reload()}>Réessayer</button>
        </div>
      )}

      {result.data && (
        <>
          <div className="flex flex-wrap gap-2 text-sm">
            <span className="badge badge-outline">{images.length} image{images.length === 1 ? "" : "s"}</span>
            <span className={`badge ${updates ? "badge-info" : "badge-success"}`}>{updates} mise{updates === 1 ? "" : "s"} à jour disponible{updates === 1 ? "" : "s"}</span>
            <span className="text-xs text-base-content/50 self-center">Vérifié le {new Date(result.data.generated_at).toLocaleString("fr-FR")}</span>
          </div>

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
                <thead><tr><th>Stack / service</th><th>Référence déclarée</th><th>Tag actuel</th><th>Dernière version numérique</th><th>Suggestion selon la règle</th><th>Règle</th><th>État</th></tr></thead>
                <tbody>{filtered.map((image) => <ImageRow key={`${image.stack}/${image.service}/${image.reference}`} image={image} />)}</tbody>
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
    </div>
  );
}
