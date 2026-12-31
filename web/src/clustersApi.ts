// Clusters redémarrables : types et appels (spec docs/rust/CLUSTERS-REDEMARRAGE.md). Aucun secret ne transite : le serveur n'en renvoie pas.
import { ApiError } from "./api";

export type ModeEcritureCluster = "off" | "lecture" | "ecriture";
export type EtatGlobalCluster = "complet" | "degrade" | "enoperation" | "inconnu";
export type EtatControle = { etat: "ok" } | { etat: "ko" | "inconnu"; cause: string };
export type ControleEvalue = { libelle: string } & EtatControle;
export interface EtatMembreCluster { controles: ControleEvalue[]; groupe: ControleEvalue | null; version: string | null; commit: string | null }
export interface RessourceMembre { stack: string; role: string; groupe: string | null; uuid: string | null; equipe: string | null; statut: string }
export interface MembreCluster { id: string; titre: string; sain: boolean; injoignable: boolean; etat: EtatMembreCluster; ressources: RessourceMembre[] }
/** Ressource de la définition, avec sa liaison Coolify ; `lien` est absent sans URL publique configurée (motif_sans_lien dit pourquoi). */
export interface RessourceLiee { membre: string; serveur: string; uuid: string | null; equipe: string | null; type: string | null; lien: string | null; motif_code: "sans_liaison" | "url_publique" | null; motif_sans_lien: string | null; variable_url: string | null }
export interface EnOperationCluster { run_id: string; depuis: string; groupes_optionnels: string[] }
export interface GroupeOptionnelCluster { id: string; titre: string; description: string | null; ressources: Record<string, string[]>; impact: boolean }
export interface DerniereOperationCluster { run_id: string; statut: string; acteur: string; debut: string; resume: string }
export interface VueCluster {
  cluster: string; titre: string; mode_ecriture: ModeEcritureCluster; etat: EtatGlobalCluster; complet: boolean; lu_a: string; perime: boolean;
  taille_groupe: number | null; groupe_mesure: boolean; membres: MembreCluster[]; ordre: string[];
  dependance_du_deployer: boolean; groupes_optionnels: GroupeOptionnelCluster[]; impact: boolean; seuil_par_jour: number; operations_24h: number;
  en_operation: EnOperationCluster | null; derniere_operation: DerniereOperationCluster | null; alerte: string | null;
  retard_deploiement: boolean | null; versions: string[];
}
export interface ResumeCluster {
  cluster: string; titre: string; membres: { id: string; titre: string }[]; dependance_du_deployer: boolean;
  mode_ecriture: ModeEcritureCluster; peut_lancer: boolean; raison_refus?: string | null; en_operation: EnOperationCluster | null; etat: VueCluster | null; lecture_en_echec: boolean;
}
export interface ListeClusters { mode: ModeEcritureCluster; problemes: string[]; clusters: ResumeCluster[] }
export interface OperationCluster { id: string; statut: string; apercu: boolean; debut: string; fin: string | null; acteur: string; resume: string | null; reprenable: boolean }
export interface DefinitionCluster {
  cluster: string; titre: string; strategie: string; max_indisponibles: number; dependance_du_deployer: boolean;
  droits: { lancer: string[] }; exclusions: unknown[]; ordre: string[];
  groupes_optionnels: Record<string, { titre: string; description?: string | null }>;
  membres: Record<string, { titre: string; hote?: string | null; ressources: { stack: string; role: string; groupe?: string | null; impact?: string | null }[]; controles: string[] }>; groupe: string | null;
}
export interface VerificationSurveillance { at: string; ok: boolean; etat: EtatGlobalCluster; resume: string; causes: string[]; ignoree: boolean }
export interface SurveillanceCluster {
  active: boolean; run_id: string; debut: string; intervalle_min: number; duree_min: number; prochaine: string | null;
  alerte: boolean; arret: string | null; historique: VerificationSurveillance[];
}
export interface DetailCluster {
  definition: DefinitionCluster; etat: VueCluster | null; mode_ecriture: ModeEcritureCluster; peut_lancer: boolean; raison_refus?: string | null;
  en_operation: EnOperationCluster | null; lecture_en_echec: boolean; surveillance: SurveillanceCluster | null; derniers: OperationCluster[]; liens_coolify: Record<string, string>; ressources: Record<string, RessourceLiee>;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { credentials: "same-origin", ...init, headers: { "X-Requested-With": "deployer", ...init?.headers } });
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    throw new ApiError(r.status, body.message ?? `HTTP ${r.status}`, body.code);
  }
  return r.json() as Promise<T>;
}
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export interface ResultatMembreApercu { id: string; statut: string; impact?: boolean; stacks?: string[]; avant?: string; apres?: string; duree_s?: number }
export interface IssueTache {
  id: string; constats?: { code: string; severity: string; subject: string; message: string }[]; statut: "running" | "succeeded" | "failed" | "interrupted"; termine: boolean; resume: string | null;
  resultat: { membres?: ResultatMembreApercu[]; echec?: { etape: string; cause: string }; erreur?: { code?: string; message?: string; statut?: number } } | null;
}

export interface EntreeAuditCluster { id: number; at: string; acteur: string; action: string; realm: string; client_id: string; diff_redige: string; resultat: string; plan: string; ip?: string | null }
export interface AuditCluster { entrees: EntreeAuditCluster[]; chaine: { intacte: boolean; premiere_alteree?: number } }

/**
 * Causes précises d'une vérification refusée (jamais de secret : le serveur ne les consigne pas), dans l'ordre : erreur de la tâche, étape
 * et cause de l'échec, résumé, étapes en échec, constats d'erreur, derniers événements d'erreur. Sans doublon ; jamais vide.
 */
export function causesEchec(issue: IssueTache, run?: { report: { steps: { name: string; status: string; detail: string }[] } | null; events?: { level: string; step: string; message: string }[] }): string[] {
  const c: string[] = [];
  const ajoute = (t?: string | null) => { const x = t?.trim(); if (x && !c.includes(x)) c.push(x); };
  const r = issue.resultat;
  ajoute(r?.erreur?.message);
  if (r?.echec) ajoute(`${r.echec.etape} : ${r.echec.cause}`);
  if (!r?.echec) ajoute(issue.resume);
  for (const s of run?.report?.steps ?? []) if (s.status === "failed") ajoute(s.detail ? `${s.name} : ${s.detail}` : `${s.name} : échec`);
  for (const f of issue.constats ?? []) if (f.severity === "error") ajoute(f.message);
  if (c.length === 0) for (const e of (run?.events ?? []).filter((x) => x.level === "error").slice(-5)) ajoute(`${e.step} : ${e.message}`);
  if (c.length === 0) ajoute(issue.statut === "interrupted" ? "La tâche a été interrompue avant la fin des vérifications." : "La tâche s'est arrêtée sans indiquer de cause : consultez ses journaux.");
  return c;
}

export const clustersApi = {
  /** Journal d'audit du domaine « cluster » (administrateur) et état de la chaîne de hachage. */
  audit: () => request<AuditCluster>("/api/clusters/audit"),
  /** Soumet une tâche `cluster-redemarrage` (aperçu ou réelle) ; un refus d'admission devient une `ApiError` avec son code. */
  lancer: async (params: Record<string, unknown>): Promise<string> =>
    (await request<{ id: string }>("/api/tasks", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline: "cluster-redemarrage", params }) })).id,
  issue: async (id: string): Promise<IssueTache> => {
    const r = await request<Omit<IssueTache, "id"> & { id?: string }>(`/api/tasks/${encodeURIComponent(id)}/result`);
    return { ...r, id, resume: r.resume ?? null, resultat: r.resultat ?? null };
  },
  liste: () => request<ListeClusters>("/api/clusters"),
  detail: (nom: string) => request<DetailCluster>(`/api/clusters/${encodeURIComponent(nom)}`),
  /** Tâche `cluster-lecture` : lit l'état réel (Coolify et contrôles) ; lecture seule, ouverte au rôle lecteur. Le résultat est gardé par le service : relire ensuite `detail`. */
  lire: async (nom: string): Promise<void> => {
    const { id } = await request<{ id: string }>("/api/tasks", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline: "cluster-lecture", params: { cluster: nom } }) });
    for (;;) {
      const r = await request<{ termine: boolean; statut: string; resume?: string | null; resultat: any }>(`/api/tasks/${encodeURIComponent(id)}/result`);
      if (r.termine) {
        const e = r.resultat?.erreur;
        if (e && typeof e === "object") throw new ApiError(e.statut ?? 500, e.message ?? "La lecture a échoué.", e.code);
        if (r.statut !== "succeeded") throw new ApiError(500, r.resume ?? "La lecture a échoué.");
        return; // l'état lu est gardé par le service : on le relit par `detail`
      }
      await sleep(500);
    }
  },
};

export const ETAT_GLOBAL: Record<EtatGlobalCluster, { label: string; ton: "ok" | "warn" | "bad" | "info" | "neutre"; carte: string }> = {
  complet: { label: "Complet", ton: "ok", carte: "ui-ok" },
  degrade: { label: "Dégradé", ton: "warn", carte: "ui-examiner" },
  enoperation: { label: "Opération en cours", ton: "info", carte: "ui-info" },
  inconnu: { label: "Inconnu", ton: "neutre", carte: "ui-neutre" },
};
export const MODE_ECRITURE: Record<ModeEcritureCluster, string> = {
  off: "Désactivé", lecture: "Lecture seule", ecriture: "Écriture autorisée",
};
