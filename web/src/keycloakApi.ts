// Clients Keycloak : types et appels. Fichier à part pour ne pas toucher api.ts / types.ts ; aucun secret ne transite par ces types
// (le serveur n'en lit ni n'en renvoie jamais).
import type { ConformiteTracking, ProposedPr } from "./types";
import { ApiError } from "./api";

export type ModeKeycloak = "off" | "lecture" | "ecriture";
export type RoleKeycloak = "aucun" | "lecture" | "operateur" | "admin";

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
export interface DiagnosticDroit { groupes_operateur: string[]; groupes_admin: string[]; claim: string | null; realm_connexion: string | null; groupes_lus: string[] }
export interface StatutKeycloak { actif: boolean; mode: ModeKeycloak; role_keycloak: RoleKeycloak; inventaire_lu_a: string | null; perimetres?: string[]; diagnostic_droit?: DiagnosticDroit }
/** Lien déduit d'un keycloak.yaml du dépôt (aucune base). `observe` : simple lien, rien n'est géré. */
export interface LienKeycloak { realm: string; client_id: string; ressource: string | null; fichier: string; observe: boolean }
export interface DeclarationKeycloak { fichier: string; id: string; realm: string; client_id: string; nom: string | null; mode: "observe" | "gere"; profil: string | null; ressource: string | null; racine: string | null }
/** Changement du dépôt préparé par la tâche `keycloak-lien-brouillon` (rien n'est écrit). */
export type ActionPlan = "creer" | "mettre_a_jour" | "conforme" | "adoption_requise" | "refuse" | "supprimer_role";
export interface LignePlan { realm: string; client_id: string; id: string; fichier: string; action: ActionPlan; raison: string | null; ecarts: { champ: string; actuel: string; voulu: string }[]; role?: string; agrege?: string }
/** Clé de sélection d'une ligne de suppression de rôle (identique à celle du serveur). */
export const cleSuppression = (l: LignePlan) => `${l.realm}/${l.client_id}#role:${l.role}${l.agrege ? `#agrege:${l.agrege}` : ""}`;
/** Ce qu'il faut retaper pour confirmer : le rôle, ou rôle/agrégat. */
export const confirmationSuppression = (l: LignePlan) => (l.agrege ? `${l.role}/${l.agrege}` : `${l.role}`);
export interface PlanKeycloak { lignes: LignePlan[]; empreinte: string; cree_a: string; expire_a: string }
export type EtatVariable = "ok" | "divergent" | "absent" | "illisible" | "non_verifiable";
export interface RessourceCoolify { equipe: string; uuid: string; type: string; nom: string }
export interface LigneVariable { realm: string; client_id: string; ressource: string; variable: string; information: string; confidentielle: boolean; etat: EtatVariable; coolify: RessourceCoolify | null; motif: string }
export interface EntreeAuditKeycloak { id: number; at: string; acteur: string; role: string; action: string; realm: string; client_id: string; diff_redige: string; resultat: string; plan: string; hash: string }
export interface LigneRapport { section: string; origine: "repris" | "deduit" | "non_repris"; detail: string }
export interface FicheClient { realm: string; client_id: string; lue: boolean; entree: string; rapport: LigneRapport[] }
export interface ImpactSuppression { realm: string; client_id: string; nom: string | null; actif: boolean; redirections: string[]; fiche: FicheClient; variables: string[]; delai_minimal_s: number; valide_minutes: number }
export interface ConfirmationSuppression { client_id: string; realm: string; comprend: boolean }
export interface LienPrepare { realm: string; client_id: string; ressource: string; id: string; fichier: string; nouveau: boolean; entree: string; contenu: string; diff: string; rapport: LigneRapport[] }

/** Écart entre le keycloak.yaml d'un client lié et le client réel : `ajoute` = dans Keycloak mais pas dans le fichier, `retire` = dans le fichier mais plus dans Keycloak. */
export interface EcartFichier { cle: string; section: string; element: string; genre: "ajoute" | "modifie" | "retire"; avant: string | null; apres: string | null; documentaire: boolean; au_brouillon?: boolean }
export interface ResyncEcarts { realm: string; client_id: string; fichier: string; observe: boolean; ecarts: EcartFichier[]; avertissements: string[]; rapport: LigneRapport[] }
export interface ResyncPrepare { realm: string; client_id: string; fichier: string; ecarts: EcartFichier[]; entree: string; contenu: string; diff: string; avertissements: string[] }

/** Libellé affiché pour la raison d'un client système (le serveur envoie la raison en clair dans `raison`). */
export const RAISONS_SYSTEME: Record<string, string> = {
  integre: "client intégré de Keycloak", client_de_realm: "client de realm (…-realm)", bearer_only: "client bearer-only natif",
  acces_deployer: "client d'accès du deployer", interface_deployer: "client de connexion à l'interface du deployer",
  realm_master: "realm master (non couvert)", fichier_central: "protégé par le fichier central", marquage_manuel: "marqué deployer.systeme dans Keycloak",
  compte_de_service_admin: "compte de service avec un rôle realm-management", redirige_vers_keycloak: "redirige vers Keycloak lui-même",
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { credentials: "same-origin", ...init, headers: { "X-Requested-With": "deployer", ...init?.headers } });
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    throw new ApiError(r.status, body.message ?? `HTTP ${r.status}`, body.code);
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
      if (e && typeof e === "object") throw new ApiError(e.statut ?? 500, e.message ?? "La tâche a échoué.", e.code);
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
  /** Liens et déclarations lus dans les keycloak.yaml du dépôt (aucun appel à Keycloak). */
  liens: () => request<{ liens: LienKeycloak[]; declarations: DeclarationKeycloak[]; problemes: string[] }>("/api/keycloak/liens"),
  /** Tâche `keycloak-lien-brouillon` : ajoute au brouillon l'entrée `mode: observe` du client dans le keycloak.yaml de la stack ; n'écrit ni Keycloak ni le dépôt. */
  apercuLien: (realm: string, client_id: string, ressource: string) => runTask<{ lien: LienPrepare }>("keycloak-lien-brouillon", { realm, client_id, ressource, apercu: true }).then((r) => r.lien),
  ajouterAuBrouillon: (realm: string, client_id: string, ressource: string) => runTask<{ lien: LienPrepare }>("keycloak-lien-brouillon", { realm, client_id, ressource }).then((r) => r.lien),
  /** Tâche `keycloak-resync` (opérateur) : resynchronise le keycloak.yaml d'un client lié d'après Keycloak. Rien n'est écrit dans Keycloak ; le brouillon puis la pull request modifient cloud-infra. */
  resyncEcarts: (realm: string, client_id: string) => runTask<{ ecarts: ResyncEcarts }>("keycloak-resync", { realm, client_id }).then((r) => r.ecarts),
  resyncApercu: (realm: string, client_id: string, ecarts: string[]) => runTask<{ resync: ResyncPrepare }>("keycloak-resync", { realm, client_id, etape: "apercu", ecarts }).then((r) => r.resync),
  resyncBrouillon: (realm: string, client_id: string, ecarts: string[]) => runTask<{ resync: ResyncPrepare }>("keycloak-resync", { realm, client_id, etape: "brouillon", ecarts }).then((r) => r.resync),
  /** Indicateur de dérive : écarts entre le dépôt et Keycloak (lecture seule, rien n'est mémorisé ni notifié). */
  derive: () => request<{ ecarts: number; lignes: LignePlan[] }>("/api/keycloak/derive"),
  /** Tâche `keycloak-plan` : valide le dépôt, lit Keycloak et calcule le plan ; n'écrit rien. */
  planifier: () => runTask<{ plan: PlanKeycloak }>("keycloak-plan").then((r) => r.plan),
  /** Tâche `keycloak-application` : applique UN plan précis (mode écriture, plan non expiré, jamais appliqué, inchangé). */
  appliquer: (empreinte: string, confirmation_forte: boolean, lignes?: string[]) => runTask<{ appliques: string[] }>("keycloak-application", { empreinte, confirmation_forte, ...(lignes ? { lignes } : {}) }),
  /** État ok/divergent/absent des variables injectées (noms et états, jamais de valeur). */
  ficheClient: (realm: string, clientId: string) => request<FicheClient>(`/api/keycloak/clients/${encodeURIComponent(realm)}/${encodeURIComponent(clientId)}`),
  variables: () => request<{ variables: LigneVariable[] }>("/api/keycloak/variables").then((r) => r.variables),
  /** Tâche `keycloak-injection` : écrit les variables absentes ou divergentes (mode écriture) ; relancée = « Reprendre ». */
  injecter: (lignes?: string[]) => runTask<{ ecrites: string[] }>("keycloak-injection", lignes ? { lignes } : {}),
  /** Tâches `keycloak-adoption` / `keycloak-suppression` (administrateur, mode écriture, connexion récente). */
  adopter: (realm: string, client_id: string) => runTask<{ realm: string; client_id: string }>("keycloak-adoption", { realm, client_id }),
  /** Suppression en deux temps, tout revérifié par le serveur : préparation (impact, démarre le délai minimal) puis suppression (client_id et realm retapés, case cochée). */
  preparerSuppression: (realm: string, client_id: string) => runTask<{ impact: ImpactSuppression }>("keycloak-suppression-preparation", { realm, client_id }).then((r) => r.impact),
  supprimer: (realm: string, client_id: string, c: ConfirmationSuppression) => runTask<{ realm: string; client_id: string }>("keycloak-suppression", { realm, client_id, confirmation: c.client_id, confirmation_realm: c.realm, comprend: c.comprend }),
  /** Journal d'audit (administrateur Keycloak) et état de la chaîne de hachage. */
  audit: () => request<{ entrees: EntreeAuditKeycloak[]; chaine: { intacte: boolean; premiere_alteree?: number } }>("/api/keycloak/audit"),
  /** Suivi du brouillon : aperçu du diff, publication possible, dernière pull request ; `fichiers` = brouillons en attente. */
  brouillon: () => request<{ suivi: ConformiteTracking; fichiers: { fichier: string; liens: string[]; par: string; le: string }[] }>("/api/keycloak/brouillon"),
  retirerBrouillon: (fichier: string) => runTask<{ fichier: string }>("keycloak-lien-retrait", { fichier }),
  /** Pull request de TOUS les liens du brouillon (branche liens-keycloak/…). */
  proposerPr: () => runTask<ProposedPr>("keycloak-lien-pull-request"),
};
