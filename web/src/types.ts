export type Severity = "info" | "warning" | "error";
export type RunStatus = "running" | "succeeded" | "failed" | "interrupted";
export interface Finding { code: string; severity: Severity; subject: string; message: string }
export interface Identity { subject: string; name: string; email: string | null; picture?: string | null; groups: string[] }
export interface Me { identity: Identity; role: "viewer" | "operator" | null; affichage?: { niveau: "administrateur" | "operateur" | "lecteur" | "personnalise" | "aucun"; niveau_max: string; libelle: string; nb_droits: number } | null; step_up_test?: boolean; menu?: Record<string, { agir: boolean }>; acces?: { modele: string; globaux?: string[]; perimetres?: Record<string, string[]> } }
export interface PipelineInput { name: string; kind: string; required: boolean; description: string }
export interface Pipeline { id: string; title: string; description: string; launchable: boolean; read_only: boolean; inputs?: PipelineInput[] }
/** Application déployable (ressource de ressources.yaml) et dernier changement de version lancé depuis l'interface. */
export interface Application {
  alias: string; uuid: string; serveur: string; coolify: string; variable: string; motif: string; rollback: boolean;
  depots: { nom: string; url: string }[]; url_sante?: string; coolify_url: string | null;
  valeur_courante: string | null; erreur?: string;
  /** Déploiement qui tient le verrou de la ressource : aucun autre ne démarre tant qu'il n'est pas terminé ou débloqué. */
  verrou?: { deploiement: string; tache?: string; depuis: string; acteur: string; statut: string };
  dernier: { id: string; statut: RunStatus; valeur: string | null; acteur: string; debut: string; fin: string | null; resume: string | null } | null;
}
/** Résultat de la tâche `applications-lecture` (sans l'historique : voir `dernier`, tiré de la recherche de tâches). */
export type ApplicationRead = Omit<Application, "dernier">;
export interface ApplicationsView { actif: boolean; peut_deployer: boolean; applications: Application[]; raison?: string | null }
export interface RunSummary {
  id: string; pipeline: string; trigger: { kind: string; actor: string }; status: RunStatus;
  started_at: string; finished_at: string | null; summary: string | null;
  /** Tâche parente quand celle-ci est une tâche enfant (lancée par une autre tâche). */
  parent_id?: string | null;
  /** Entrées enregistrées de la tâche (jamais de secret). */
  params?: Record<string, any>;
}
/** Une tâche de `GET /api/tasks`, avec son résultat quand `avec=resultat` est demandé. */
export interface TaskItem<R = unknown> extends RunSummary { resultat?: R }
export interface TaskSearch<R = unknown> { total: number; limit: number; offset: number; taches: TaskItem<R>[] }
/** Critères de `GET /api/tasks` (voir openapi.json). Les listes sont séparées par des virgules. */
export interface TaskQuery {
  pipeline?: string; exclure?: string; statut?: string; ressource?: string; origine?: string; acteur?: string; q?: string;
  /** Tâches enfants de cette tâche ; `enfants: "oui"` inclut les tâches enfants dans la liste (masquées par défaut). */
  parent?: string; enfants?: "oui";
  depuis?: string; avant?: string; tri?: "debut" | "fin" | "pipeline" | "statut"; ordre?: "asc" | "desc"; limit?: number; offset?: number; avec?: "resultat";
}
export interface TraceEvent { at: string; level: "debug" | "info" | "warn" | "error"; step: string; message: string }
export type StepStatus = "ok" | "warning" | "failed";
/** Élément traité par une étape ; `detail` porte la cause quand `status` vaut « failed » (jamais de secret). */
/** Lien vers une ressource, construit côté serveur depuis la configuration (jamais de secret). */
export interface ResourceLink { libelle: string; url: string; type: string }
export interface StepElement { kind: string; key: string; namespace?: string; action: string; status: StepStatus; detail?: string; liens?: ResourceLink[] }
export interface StepReport {
  name: string; status: StepStatus; duration_ms: number; detail: string;
  /** Champs ajoutés : absents des anciens runs. */
  started_at?: string; items?: number; elements?: StepElement[];
}
export interface Report { summary: string; steps: StepReport[]; findings: Finding[] }
/** Point de reprise : le service s'est arrêté (ou va s'arrêter) pour être remplacé ; la tâche est reprise à son redémarrage. */
export interface ResumePoint { kind: string; step: string; deployment_id: string; resource: string; expected_version: string; at: string; deadline: string }
export interface Run extends Omit<RunSummary, "summary"> { events: TraceEvent[]; report: Report | null; resume?: ResumePoint }
export type Via = "tailnet" | "public" | "local";
export interface Flow {
  de: string; vers: string; ports: (number | string)[]; via: Via; usage: string;
  a_confirmer: boolean; sans_proxy: boolean; ports_internes: string[];
}
export interface CoolifyLinkEntry { coolify: string; server: string; uuid: string; kind: string; name: string }
export interface CatalogNode { path: string; server: string; has_compose: boolean; own_services?: string[]; all_services: string[]; link?: CoolifyLinkEntry | null }
export interface DiagramView {
  diagram: { serveurs: Record<string, string>; proxy: string; bases: Record<string, "stockage" | "sans_stockage">; externes: Record<string, string>; flux: Flow[] };
  catalog: { nodes: Record<string, CatalogNode>; revision: string | null };
  findings: Finding[]; findings_run: string | null;
}

export type DockerImageUpdatePolicy = "major" | "minor" | "patch" | "none";
export type DockerImageUpdateStatus = "pending" | "update_available" | "up_to_date" | "policy_blocked" | "policy_disabled" | "registry_excluded" | "not_comparable" | "registry_unavailable" | "latest_by_convention" | "age_blocked" | "variable_unresolved";
export type TreatmentState = "pending" | "running" | "available" | "stale" | "error";
export interface Treatment<T> { state: TreatmentState; result: T | null; computed_at: string | null; error: { message: string; at: string } | null }
export type Eligibility = { state: "eligible" } | { state: "policy_blocked" } | { state: "too_recent"; eligible_at: string } | { state: "age_unknown" };
export interface VersionOption { tag: string; published_at: string | null; eligibility: Eligibility }
export interface VersionSelection {
  status: "update_available" | "up_to_date" | "policy_blocked" | "age_blocked" | "not_comparable";
  best_overall: VersionOption | null; suggested: VersionOption | null; more_precise: VersionOption | null;
  policy_unverifiable: boolean; variant_found: boolean;
}
export interface VersionsResult { selection: VersionSelection; tags_count: number; dates_unavailable: string | null }
export type VulnSeverity = "unknown" | "low" | "medium" | "high" | "critical";
export interface Vulnerability { id: string; package: string; installed_version: string; fixed_version: string | null; severity: VulnSeverity; title: string | null; url: string | null }
export interface ScanReport {
  method: "sbom" | "image"; scanned_at: string; vulnerabilities: Vulnerability[]; counts: Partial<Record<VulnSeverity, number>>;
  db_version: string | null; db_updated_at: string | null; warnings: string[]; fallback_reason: string | null;
  target: { repository: string; digest: string; platform: string };
}
export interface ResolvedImage { digest: string; platform: string }
export interface ScanSlot {
  reference: string; enabled: boolean; unavailable_reason: string | null; image: ResolvedImage | null;
  identification: Treatment<ResolvedImage>; report: Treatment<ScanReport>;
}
export interface ImageWarning { code: string; message: string }
export interface ImageResolution { variable: string; tag: string | null; source: { kind: "deployer"; application: string } | { kind: "coolify"; resource: string } | null; detail: string | null }
export interface DockerImage {
  id: string; stack: string; service: string; file: string; reference: string; repository: string;
  declared_tag: string | null; kind: "numeric" | "latest" | "opaque" | "digest" | "variable";
  resolution: ImageResolution | null; effective_tag: string | null;
  update_policy: DockerImageUpdatePolicy; min_age_seconds: number; min_age_source: "built_in" | "default" | "image";
  scan_enabled: boolean; status: DockerImageUpdateStatus; warnings: ImageWarning[];
  versions: Treatment<VersionsResult>; scan_current: ScanSlot; scan_suggested: ScanSlot | null;
}
export interface DockerImageInventory {
  generated_at: string; interval_seconds: number; busy: boolean;
  cache: { kind: string; available: boolean; error: string | null }; images: DockerImage[];
}
export interface ImageHistoryEntry { commit: string; date: string; author: string; subject: string; change: "added" | "changed" | "removed"; before: string | null; after: string | null }
export interface DockerImageDetail {
  entry: DockerImage; history: { entries: ImageHistoryEntry[]; limits: string[] }; history_notice: string;
  resource: { server: string | null; stack: string; file: string; coolify: { coolify: string; server: string; uuid: string; kind: string; name: string } | null };
}
export interface WizardCandidate { tag: string; label: string; published_at: string | null; eligibility: Eligibility }
export interface WizardEntry { id: string; reference: string; file: string; editable: boolean; reason: string | null; candidates: WizardCandidate[]; prefill: string | null }
export interface WizardSelection { id: string; tag: string; confirm: boolean }
export interface WizardPreview {
  selections: { id: string; file: string; change: { line: number; before: string; after: string } | null; warnings: string[]; needs_confirmation: string | null; blocking: string[] }[];
  files: { path: string; diff: string }[]; publishable: boolean; publisher_unavailable: string | null;
}

/** État agrégé d'une ressource Coolify (`GET /api/diagram/status`). */
export type ResourceState = "running" | "stopped" | "degraded" | "unknown";
export type ResourceHealth = "healthy" | "unhealthy" | "unknown";
export interface ResourceStatus {
  path: string; team: string; uuid: string; kind: "application" | "service" | "database"; name: string;
  state: ResourceState; health: ResourceHealth; raw_status: string | null; updated_at: string | null; last_online_at: string | null; url: string | null;
  /** URL des domaines configurés dans Coolify (sans port) ; vide si aucun domaine ou si la lecture est non vérifiable. */
  domains: string[];
  /** Routes (domaines Coolify) et leur accès par route, d'après le compose déclaré dans le dépôt. */
  exposures: Exposure[];
  /** `complete` : la liste est exhaustive (vide = aucun domaine configuré) ; `non_verifiable` : jamais « aucun domaine ». */
  domaines_lecture: { etat: "complete" } | { etat: "non_verifiable"; cause: string };
}
export interface AccesRoute {
  /** `inconnu` : association ou lecture impossible, la route n'est jamais classée publique. */
  etat: "connu" | "inconnu"; cause: string | null; routeur: string | null; middlewares: string[];
  reseau: "public" | "restreint_vpn" | null; auth: "aucune" | "oidc_forward_auth" | null; middlewares_inconnus: string[];
}
export interface Exposure {
  url: string;
  /** Port interne indiqué dans Coolify (jamais un port public déduit). */
  port: string | null;
  /** Service Compose, seulement si Coolify l'identifie avec certitude. */
  service: string | null; source: "coolify"; acces: AccesRoute;
  /** Compose déclaré consulté pour l'accès (configuration déclarée, pas l'état déployé). */
  fichier: string | null;
}
export interface DiagramStatus {
  generated_at: string;
  /** Équipes Coolify illisibles (équipe → raison) : leurs stacks restent « état inconnu ». */
  unreachable: Record<string, string>;
  resources: ResourceStatus[];
  /** Lecture des domaines : instant, équipes dont les domaines n'ont pas pu être lus, révision du dépôt dont viennent les compose. */
  domaines: { lu_a: string; indisponibles: Record<string, string>; revision: string | null };
}

// --- Sauvegardes (Databasus, Zerobyte, Healthchecks) : contrat de la tâche de lecture sauvegardes-lecture et de la tâche sauvegardes-sync (POST /api/tasks) ---
export type HcState = "up" | "late" | "down" | "new" | "paused" | "unknown";
export type ToolRunState = "ok" | "echec" | "en_cours" | "unknown";
export type ToolReach = "ok" | "injoignable" | "non_configure";
export interface BackupJob {
  /** Unique sur tous les jobs : « database/<clé> » ou « files/<clé> » (une même clé existe dans les deux sections de jobs.yaml). */
  id: string; nom: string; namespace: string;
  tool: "databasus" | "zerobyte"; kind: "base" | "fichiers"; db_type?: string;
  /** « <serveur>/<stack>#<service> » (base) ou liste de sources (fichiers). */
  sources: string[]; stack: string | null;
  cron: string; tz: string; retention: string; active: boolean;
  last_run: { at: string | null; state: ToolRunState; detail?: string };
  healthcheck: { slug: string; state: HcState; last_ping: string | null; period_s: number | null; grace_s: number; url?: string };
  tool_url?: string;
}
export interface SyncElement { type: string; cle: string; namespace?: string; action: string; detail?: string; project_id?: string }
export interface SyncOp {
  id: string; etat: "en_cours" | "reussi" | "echec"; dry_run: boolean; debut: string; fin?: string; erreur?: string;
  rapport?: { elements: SyncElement[]; echecs?: number; avertissements?: string[] }; run_id?: string; commit?: string;
}
export interface BackupsView {
  generated_at: string;
  namespaces: { id: string; nom: string }[];
  tools: { databasus: ToolReach; zerobyte: ToolReach; healthchecks: ToolReach };
  /** Outil → motif (sans secret) pour chaque outil injoignable. */
  indisponible?: Record<string, string>;
  jobs: BackupJob[];
  /** Éléments présents dans les outils mais absents de jobs.yaml. */
  orphelins?: { type: string; cle: string; namespace: string }[];
  avertissements?: string[];
  /** jobs.yaml illisible ou invalide : la liste est vide et ce motif l'explique. */
  jobs_error?: string;
  /** Synchronisations : jamais dans le résultat de la lecture, assemblées depuis la recherche de tâches (`pipeline=sauvegardes-sync`). */
  sync: { running: boolean; current_id?: string | null; last?: SyncOp | null; history?: SyncOp[] };
}
export type BackupsRead = Omit<BackupsView, "sync">;

export type ConfirmationState = "en_attente" | "confirme" | "infirme";
export interface ConfirmationElement {
  id: string; kind: "flux"; file: string; line: number; title: string; excerpt: string; detail: string | null;
  etat: ConfirmationState; decide_par: string | null; decide_le: string | null; proposee: string | null;
}
export interface ConfirmationsView {
  elements: ConfirmationElement[];
  brouillon: { total: number; confirmes: number; infirmes: number; en_attente: number; a_proposer: number; obsoletes: number };
  apercu: { fichier: string; decisions: number; diff: string }[];
  apercu_erreur: string | null;
  publication: { disponible: boolean; raison: string | null; depot: string; base: string };
}
export interface ProposedPr { url: string; numero: number; branche: string }

export interface DepotRevision { sha: string; court: string; sujet: string | null; date: string | null; date_source: "commit" | "fichier"; cible: string | null }
export interface DepotState {
  revision: DepotRevision | null; age_secondes: number | null; age_source: "synchronisation" | "commit" | "fichier" | null; derniere_synchro: string | null;
  seuil_secondes: number; perime: boolean;
  synchro: { disponible: boolean; raison: string | null; cible: string | null };
}

export interface ConformiteSource { id: string; libelle: string; nombre: number; erreur: string | null }
export interface ConformiteTracking {
  sources: ConformiteSource[]; total: number; apercu: { fichier: string; source: string; diff: string }[];
  publication: { disponible: boolean; raison: string | null; depot: string; base: string };
  derniere_pr: string | null; blocage: string | null;
}
export type LienEtat = "lie" | "manquant" | "incoherent" | "illisible" | "non_verifiable";
export interface LienAnomalie { code: string; message: string; gravite: "erreur" | "avertissement" }
export interface LienCandidat { equipe: string; uuid: string; nom: string; type: string; score: number; raison: string }
export interface LienStack {
  stack: string; serveur: string; etat: LienEtat; fichier: string | null; cle: string; equipe: string | null;
  ressource: { uuid: string; type: string; nom: string } | null; anomalies: LienAnomalie[]; candidats: LienCandidat[];
  proposition: { fichier: string; avant: string | null; apres: string; explication: string } | null;
  brouillon: "en_attente" | "propose" | "obsolete" | null; pr: string | null;
  /** Chargement progressif : équipe dont la lecture Coolify complète encore la carte (`*` : toutes). */
  attente?: string;
}
export interface LiensLocal { stacks: LienStack[]; equipes: string[]; manquantes: boolean; toutes_equipes: string[] }
export interface LiensEtape { stacks: LienStack[]; equipes_illisibles: Record<string, string> }
export interface LienRessource { equipe: string; uuid: string; nom: string; type: string; serveur: string | null; projet: string | null; environnement: string | null; liee_a: string | null }
export interface LienRessources { ressources: LienRessource[]; equipes_illisibles: Record<string, string> }
export interface LienProposition { fichier: string; avant: string | null; apres: string; explication: string }
export interface LiensView {
  stacks: LienStack[]; equipes_illisibles: Record<string, string>;
  resume: { total: number; lies: number; manquants: number; incoherents: number; illisibles: number; non_verifiables: number; brouillons: number };
}

/** Diagnostic des droits de la personne connectée (`GET /api/me/droits`) : jamais de jeton ni d'information sur un autre utilisateur. */
export interface MesDroitsSection { id: string; visible: boolean; agir: boolean; droit_lecture: string; droit_action: string | null; droit_manquant: string | null; droit_action_manquant: string | null; etendue: "tous" | string[] | null }
export interface MesDroits {
  modele: "historique" | "perimetres"; role_historique: string | null; niveau?: { niveau: string; niveau_max: string; libelle: string } | null; identite: { nom: string };
  droits: { globaux?: string[]; perimetres?: Record<string, string[]> };
  aucun_droit: boolean; valide_jusqu_a: string | null; expire_dans_s: number | null; renouvelable: boolean; problemes: string[]; connexion_depuis_s: number | null;
  sections: MesDroitsSection[];
  stacks: null | { tous: boolean; stacks: { stack: string; serveurs: string[] }[]; perimetres_sans_stack: string[]; non_resolus: number };
}
