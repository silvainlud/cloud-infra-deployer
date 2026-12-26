// Clusters redémarrables : types et appels (spec docs/rust/CLUSTERS-REDEMARRAGE.md). Aucun secret ne transite : le serveur n'en renvoie pas.
import { ApiError } from "./api";

export type ModeEcritureCluster = "off" | "lecture" | "ecriture";
export type ModeCluster = "redemarrer" | "redeployer";
export type EtatGlobalCluster = "complet" | "degrade" | "enoperation" | "inconnu";
export type EtatControle = { etat: "ok" } | { etat: "ko" | "inconnu"; cause: string };
export type ControleEvalue = { libelle: string } & EtatControle;
export interface EtatMembreCluster { controles: ControleEvalue[]; groupe: ControleEvalue | null; version: string | null; commit: string | null }
export interface RessourceMembre { stack: string; role: string; optionnelle: boolean; uuid: string | null; equipe: string | null; statut: string }
export interface MembreCluster { id: string; titre: string; sain: boolean; injoignable: boolean; etat: EtatMembreCluster; ressources: RessourceMembre[] }
export interface EnOperationCluster { run_id: string; depuis: string }
export interface DerniereOperationCluster { run_id: string; statut: string; mode: string; acteur: string; debut: string; resume: string }
export interface VueCluster {
  cluster: string; titre: string; mode_ecriture: ModeEcritureCluster; modes: ModeCluster[]; etat: EtatGlobalCluster; complet: boolean; lu_a: string;
  taille_groupe: number | null; groupe_mesure: boolean; membres: MembreCluster[]; ordre: Record<string, string[]>;
  dependance_du_deployer: boolean; optionnelles: boolean; impact: boolean; seuil_par_jour: number; operations_24h: number;
  en_operation: EnOperationCluster | null; derniere_operation: DerniereOperationCluster | null; alerte: string | null;
  retard_deploiement: boolean | null; versions: string[];
}
export interface ResumeCluster {
  cluster: string; titre: string; modes: ModeCluster[]; membres: { id: string; titre: string }[]; dependance_du_deployer: boolean;
  mode_ecriture: ModeEcritureCluster; peut_lancer: boolean; en_operation: EnOperationCluster | null; etat: VueCluster | null;
}
export interface ListeClusters { mode: ModeEcritureCluster; problemes: string[]; clusters: ResumeCluster[] }
export interface OperationCluster { id: string; statut: string; mode: string; apercu: boolean; debut: string; fin: string | null; acteur: string; resume: string | null; reprenable: boolean }
export interface DefinitionCluster {
  cluster: string; titre: string; modes: ModeCluster[]; strategie: string; max_indisponibles: number; dependance_du_deployer: boolean;
  droits: { lancer: string[] }; exclusions: unknown[]; ordre: Record<string, string[]>;
  membres: Record<string, { titre: string; hote?: string | null; ressources: unknown; controles: string[] }>; groupe: string | null;
}
export interface DetailCluster {
  definition: DefinitionCluster; etat: VueCluster | null; mode_ecriture: ModeEcritureCluster; peut_lancer: boolean;
  en_operation: EnOperationCluster | null; derniers: OperationCluster[]; liens_coolify: Record<string, string>;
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

export const clustersApi = {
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
