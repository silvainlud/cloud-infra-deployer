// Éléments communs à la liste des images Docker et à la page de détail : états, âges, logo selon l'image, résumé des analyses.
import { AlertTriangle, Check, CircleHelp, Clock3, Download, Hourglass, Package, ShieldAlert, ShieldCheck, ShieldOff } from "lucide-react";
import Avertissements from "../components/Avertissements";
import { AppLogo } from "../components/AppLogo";
import type { DockerImage, DockerImageUpdateStatus, ScanSlot, TreatmentState, VulnSeverity } from "../types";

export const STATUT: Record<DockerImageUpdateStatus, { label: string; tone: string; icon: typeof Check }> = {
  pending: { label: "En attente", tone: "text-base-content/60", icon: Hourglass },
  update_available: { label: "Mise à jour disponible", tone: "text-info", icon: Download },
  up_to_date: { label: "À jour", tone: "text-success", icon: Check },
  latest_by_convention: { label: "latest : à jour par convention", tone: "text-warning", icon: CircleHelp },
  age_blocked: { label: "Version trop récente", tone: "text-warning", icon: Clock3 },
  policy_blocked: { label: "Bloquée par la règle", tone: "text-warning", icon: ShieldAlert },
  policy_disabled: { label: "Vérification désactivée", tone: "text-base-content/60", icon: CircleHelp },
  registry_excluded: { label: "Registre exclu", tone: "text-base-content/60", icon: CircleHelp },
  not_comparable: { label: "Non comparable", tone: "text-base-content/60", icon: CircleHelp },
  variable_unresolved: { label: "Variable non résolue", tone: "text-warning", icon: CircleHelp },
  registry_unavailable: { label: "Registre indisponible", tone: "text-error", icon: AlertTriangle },
};
export const ETAT: Record<TreatmentState, string> = { pending: "en attente", running: "en cours", available: "disponible", stale: "périmé", error: "erreur" };
export const POLITIQUE = { major: "majeure autorisée", minor: "mineure max.", patch: "correctif max.", none: "désactivée" };
export const GRAVITE: VulnSeverity[] = ["critical", "high", "medium", "low", "unknown"];
export const GRAVITE_LABEL: Record<VulnSeverity, string> = { critical: "critique", high: "haute", medium: "moyenne", low: "basse", unknown: "inconnue" };
export const SOURCE_AGE = { built_in: "valeur intégrée", default: "defaults", image: "règle de l'image" };

export const dateFr = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleString("fr-FR") : "—");
export function ageFr(seconds: number) {
  if (seconds === 0) return "aucune attente";
  if (seconds % 86400 === 0) return `${seconds / 86400} j`;
  if (seconds % 3600 === 0) return `${seconds / 3600} h`;
  return `${Math.round(seconds / 60)} min`;
}

/** Identifiant d'URL d'une entrée (`stack/service`, segments encodés un à un). */
export const idPath = (id: string) => id.split("/").map(encodeURIComponent).join("/");

/** Noms essayés pour le logo : dernier segment du dépôt (`ghcr.io/immich-app/immich-server` → immich-server), son parent, le service, puis la stack. */
export function imageLogoNames(image: Pick<DockerImage, "repository" | "service" | "stack">): string[] {
  const parts = image.repository.split("/");
  return [parts[parts.length - 1], parts[parts.length - 2], image.service, ...image.stack.split("/").reverse()].filter((n): n is string => !!n);
}

/** Logo de l'image : embarqué, sinon CDN selfh.st, sinon pictogramme neutre. */
export function ImageLogoImg({ image, size }: { image: Pick<DockerImage, "repository" | "service" | "stack">; size: number }) {
  return <AppLogo names={imageLogoNames(image)} fallback={<Package size={size * 0.5} className="text-base-content/50" />} style={{ width: size * 0.62, height: size * 0.62 }} />;
}

export function ImageLogo({ image, size = 40 }: { image: Pick<DockerImage, "repository" | "service" | "stack">; size?: number }) {
  return (
    <span className="shrink-0 grid place-items-center rounded-box bg-base-200" style={{ width: size, height: size }} aria-hidden>
      <ImageLogoImg image={image} size={size} />
    </span>
  );
}

export function EtatBadge({ state }: { state: TreatmentState }) {
  const tone = state === "available" ? "badge-success" : state === "error" ? "badge-error" : state === "stale" ? "badge-warning" : "badge-ghost";
  return <span className={`badge badge-sm ${tone}`}>{state === "running" && <span className="loading loading-spinner loading-xs mr-1" />}{ETAT[state]}</span>;
}

export function StatutImage({ status }: { status: DockerImageUpdateStatus }) {
  const s = STATUT[status];
  const Icon = s.icon;
  return <span className={`inline-flex items-center gap-1.5 text-sm ${s.tone}`}><Icon size={15} className="shrink-0" />{s.label}</span>;
}

/** Statut compact (liste) : pictogramme coloré, le libellé et l'état de la recherche sont dans l'infobulle. */
export function StatutCompact({ status, state }: { status: DockerImageUpdateStatus; state: TreatmentState }) {
  const s = STATUT[status];
  const ton = s.tone.includes("success") ? "success" : s.tone.includes("error") ? "error" : s.tone.includes("warning") ? "warning" : s.tone.includes("info") ? "info" : "neutre";
  return <Avertissements messages={[`Recherche de versions : ${ETAT[state]}`]} titre={s.label} icon={s.icon} ton={ton} aligne="droite" testId="statut-image" />;
}

/** Résumé compact d'une analyse : état puis comptes par gravité. */
export function ScanChips({ slot }: { slot: ScanSlot }) {
  if (!slot.enabled) return <Avertissements messages={["Analyse désactivée pour cette image (scan: false)."]} titre="Non analysée" icon={ShieldOff} ton="neutre" />;
  if (slot.unavailable_reason) return <Avertissements messages={[slot.unavailable_reason]} titre="Non analysable" icon={ShieldOff} ton="neutre" />;
  const report = slot.report.result;
  return (
    <span className="inline-flex flex-wrap items-center gap-1" data-testid="scan-slot">
      {report ? (
        report.vulnerabilities.length === 0
          ? <span className="badge badge-xs badge-success gap-0.5"><ShieldCheck size={10} /> aucune</span>
          : GRAVITE.filter((g) => report.counts[g]).map((g) => <span key={g} className={`badge badge-xs ${g === "critical" || g === "high" ? "badge-error" : g === "medium" ? "badge-warning" : "badge-ghost"}`}>{report.counts[g]} {GRAVITE_LABEL[g]}</span>)
      ) : <EtatBadge state={slot.report.state} />}
    </span>
  );
}
