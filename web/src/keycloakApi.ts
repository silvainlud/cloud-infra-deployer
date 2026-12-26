// Clients Keycloak : types et appels. Fichier à part pour ne pas toucher api.ts / types.ts ; aucun secret ne transite par ces types
// (le serveur n'en lit ni n'en renvoie jamais).
import { ApiError } from "./api";

export type ModeKeycloak = "off" | "lecture" | "ecriture";
export type RoleKeycloak = "aucun" | "operateur" | "admin";

export interface ClientKeycloak {
  realm: string; uuid: string; client_id: string; nom: string | null; actif: boolean; protocole: string;
  public: boolean; bearer_only: boolean; compte_de_service: boolean; redirections: string[];
}
export type ClasseKeycloak =
  | { classe: "systeme"; raison: string }
  | { classe: "gere"; realm: string; id: string; client_id: string; uuid: string; ressource: string | null }
  | { classe: "non_lie" }
  | { classe: "a_examiner"; raison: string };

export interface LigneClient { client: ClientKeycloak; classe: ClasseKeycloak; ressource: string | null }
export interface InventaireRealm { realm: string; couvert: boolean; erreur: string | null; clients: LigneClient[] }
export interface InventaireKeycloak { lu_a: string; realms: InventaireRealm[]; problemes: string[] }
export interface StatutKeycloak { actif: boolean; mode: ModeKeycloak; role_keycloak: RoleKeycloak; inventaire_lu_a: string | null }
export interface LienKeycloak { realm: string; client_id: string; ressource: string; cree_par: string; cree_a: string }

/** Libellé affiché pour la raison d'un client système (le serveur envoie la raison en clair dans `raison`). */
export const RAISONS_SYSTEME: Record<string, string> = {
  integre: "client intégré de Keycloak", client_de_realm: "client de realm (…-realm)", bearer_only: "client bearer-only natif",
  acces_deployer: "client d'accès du deployer", interface_deployer: "client de connexion à l'interface du deployer",
  realm_master: "realm master (non couvert)", fichier_central: "protégé par le fichier central", marquage_manuel: "marqué deployer.systeme dans Keycloak",
  compte_de_service_admin: "compte de service avec un rôle realm-management",
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { credentials: "same-origin", ...init, headers: { "X-Requested-With": "deployer", ...init?.headers } });
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    throw new ApiError(r.status, body.message ?? `HTTP ${r.status}`);
  }
  return r.json() as Promise<T>;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Lance une tâche Keycloak puis attend sa fin ; un refus constaté à l'exécution devient une `ApiError` avec son code HTTP. */
async function runTask<T>(pipeline: string, params: Record<string, unknown> = {}): Promise<T> {
  const { id } = await request<{ id: string }>("/api/tasks", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline, params }) });
  for (;;) {
    const r = await request<{ termine: boolean; statut: string; resume?: string | null; resultat: any }>(`/api/tasks/${encodeURIComponent(id)}/result`);
    if (r.termine) {
      const e = r.resultat?.erreur;
      if (e && typeof e === "object") throw new ApiError(e.statut ?? 500, e.message ?? "La tâche a échoué.");
      if (r.statut === "failed" || r.statut === "interrupted") throw new ApiError(500, r.resume ?? "La tâche a échoué.");
      return r.resultat as T;
    }
    await sleep(500);
  }
}

export const keycloakApi = {
  statut: () => request<StatutKeycloak>("/api/keycloak"),
  /** Dernier inventaire gardé par le service (aucune lecture de Keycloak) ; `null` tant qu'aucune lecture n'a eu lieu. */
  inventaire: async () => (await request<{ mode: ModeKeycloak; inventaire: InventaireKeycloak | null }>("/api/keycloak/inventaire")).inventaire,
  /** Tâche `keycloak-lecture` : lit Keycloak (lecture seule) et renvoie l'inventaire classé. */
  lire: async () => (await runTask<{ mode: ModeKeycloak; inventaire: InventaireKeycloak }>("keycloak-lecture")).inventaire,
  liens: async () => (await request<{ liens: LienKeycloak[] }>("/api/keycloak/liens")).liens,
  /** Tâche `keycloak-lien` : écrit dans la base du deployer seulement, jamais dans Keycloak. */
  lier: (realm: string, client_id: string, ressource: string) => runTask<{ lien: LienKeycloak }>("keycloak-lien", { realm, client_id, ressource }),
};
