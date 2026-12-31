import type { ApplicationRead, BackupsRead, TaskQuery, TaskSearch, ConformiteTracking, LiensView, LienRessources, LienProposition, LiensLocal, LiensEtape, DepotState, BackupsView, ConfirmationsView, ProposedPr, DiagramStatus, DiagramView, DockerImageInventory, DockerImageDetail, WizardEntry, WizardSelection, WizardPreview, Me, MesDroits, Pipeline, Run, RunSummary, SyncOp, TaskItem } from "./types";

export class ApiError extends Error {
  constructor(public status: number, message: string, public code?: string) { super(message); }
}

/** Message lisible quand la réponse d'erreur n'a pas de corps JSON (ex. 502 d'un proxy) : jamais « HTTP 502 » brut. */
function messageParDefaut(status: number): string {
  if (status === 502 || status === 503 || status === 504) return "Le service est momentanément indisponible (Deployer ou un service en amont ne répond pas). Réessayez dans un instant.";
  if (status === 401) return "Session expirée : reconnectez-vous.";
  if (status === 403) return "Droit insuffisant pour cette action.";
  if (status === 404) return "Ressource introuvable.";
  return `Erreur du serveur (code ${status}).`;
}

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let r: Response;
  try { r = await fetch(path, { credentials: "same-origin", ...init, headers: { "X-Requested-With": "deployer", ...init?.headers } }); }
  catch (e) { if (e instanceof DOMException && e.name === "AbortError") throw e; throw new ApiError(0, "Deployer est injoignable : vérifiez la connexion (VPN) puis réessayez."); }
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    throw new ApiError(r.status, r.status === 401 ? messageParDefaut(401) : body.message ?? messageParDefaut(r.status), body.code);
  }
  return r.json() as Promise<T>;
}

/** Résultat d'une tâche (`GET /api/tasks/{id}/result`) : 202 tant qu'elle tourne, 200 une fois finie. */
export interface TaskResult {
  id: string; pipeline: string; statut: "running" | "succeeded" | "failed" | "interrupted"; termine: boolean; resume?: string | null;
  /** Résultat de la pipeline ; un refus constaté à l'exécution est `{ erreur: { code, statut, message } }`. */
  resultat: any;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Lance une tâche puis attend sa fin. Un refus constaté à l'exécution devient une `ApiError` avec son code HTTP historique. */
async function runTask<T>(pipeline: string, params: Record<string, unknown> = {}): Promise<T> {
  const { id } = await submitTask(pipeline, params);
  for (;;) {
    const r = await request<TaskResult>(`/api/tasks/${encodeURIComponent(id)}/result`);
    if (r.termine) {
      const e = r.resultat?.erreur;
      if (e && typeof e === "object") throw new ApiError(e.statut ?? 500, e.message ?? "La tâche a échoué.");
      if (r.statut === "failed" || r.statut === "interrupted") throw new ApiError(500, r.resume ?? "La tâche a échoué.");
      return r.resultat as T;
    }
    await sleep(500);
  }
}

/** Point d'entrée unique des exécutions : renvoie l'identifiant de la tâche (202). */
const submitTask = (pipeline: string, params: Record<string, unknown>, step_up?: string) =>
  request<{ id: string }>("/api/tasks", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline, params, ...(step_up ? { step_up } : {}) }) });

export interface StepUpAction { pipeline: string; params: Record<string, unknown>; snapshot: unknown }
export interface StepUpPreparation extends StepUpAction { id: string; url: string }

/** Types de tâche qui ne font que lire l'état courant : écartés des historiques, ils ne sont pas des actions. */
export const READ_TASKS = ["applications-lecture", "sauvegardes-lecture", "keycloak-lecture", "cluster-lecture"];

/** Recherche de tâches : `GET /api/tasks` avec ses filtres (type, statut, ressource, origine, dates, tri, pagination). */
export async function searchTasks<R = unknown>(q: TaskQuery = {}): Promise<TaskSearch<R>> {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== "") p.set(k, String(v));
  const qs = p.toString();
  const r = await request<TaskSearch<R>>(`/api/tasks${qs ? `?${qs}` : ""}`);
  // Toute autre forme est une erreur explicite, jamais une liste vide : l'écran affiche « indisponible ».
  if (!Array.isArray(r?.taches)) throw new ApiError(502, "Réponse inattendue de /api/tasks (liste des tâches absente).");
  return r;
}

/** Pipeline absente (volet non configuré) ou interdite : l'écran affiche « inactif » au lieu d'une erreur. */
/** Volet non monté : seule une pipeline inconnue (404) le dit. Un 403 est un refus de droits, à afficher tel quel (jamais « non configuré »). */
const inactive = (e: unknown) => e instanceof ApiError && e.status === 404;

/** Une tâche `sauvegardes-sync` vue comme une opération : son résultat si elle est finie, sinon son statut. */
function syncOpOf(t: TaskItem<SyncOp>): SyncOp {
  const dry = t.params?.apply !== true;
  if (t.resultat?.id) return { ...t.resultat, run_id: t.id };
  return { id: t.id, etat: t.status === "running" ? "en_cours" : t.status === "succeeded" ? "reussi" : "echec", dry_run: dry, debut: t.started_at, fin: t.finished_at ?? undefined, erreur: t.status === "failed" || t.status === "interrupted" ? t.summary ?? undefined : undefined, run_id: t.id, commit: t.trigger.actor ? `web:${t.trigger.actor}` : undefined };
}

export const api = {
  me: () => request<Me>("/api/me"),
  mesDroits: () => request<MesDroits>("/api/me/droits"),
  objetsNonResolus: () => request<{ total: number; objets: { type: string; reference: string; motif: string; uuid?: string; serveur?: string; ressource?: string }[] }>("/api/acces/non-resolus"),
  stepUpTestStart: () => request<{ url: string }>("/api/step-up-test", { method: "POST" }),
  stepUpTestResult: (id: string) => request<{ valide: boolean }>("/api/step-up-test/result", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id }) }),
  stepUpStart: (pipeline: string, params: Record<string, unknown>) => request<StepUpPreparation>("/api/step-up", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline, params }) }),
  stepUpAction: (id: string) => request<StepUpAction>(`/api/step-up/${encodeURIComponent(id)}`),
  taskResult: (id: string) => request<TaskResult>(`/api/tasks/${encodeURIComponent(id)}/result`),
  pipelines: async (): Promise<Pipeline[]> => {
    const r = await request<Pipeline[]>("/api/pipelines");
    if (!Array.isArray(r)) throw new ApiError(502, "Réponse inattendue de /api/pipelines (tableau attendu).");
    return r;
  },
  /** Dernières tâches : `GET /api/tasks` renvoie `{ total, limit, offset, taches }` ; toute autre forme est une erreur, pas un tableau vide. */
  runs: async (): Promise<RunSummary[]> => {
    const r = await request<{ taches?: RunSummary[] }>(`/api/tasks?limit=100&exclure=${READ_TASKS.join(",")}`);
    if (!Array.isArray(r?.taches)) throw new ApiError(502, "Réponse inattendue de /api/tasks (liste des tâches absente).");
    return r.taches;
  },
  search: searchTasks,
  run: (id: string) => request<Run>(`/api/tasks/${encodeURIComponent(id)}`),
  launch: (id: string) => submitTask(id, {}),
  /** État courant des applications : tâche `applications-lecture` (ouverte au rôle lecteur). `actif: false` + `raison` sans ressources.yaml. */
  applicationsRead: () => runTask<{ actif: boolean; raison?: string | null; applications: ApplicationRead[] }>("applications-lecture"),
  /** Changements de version : la recherche de tâches `deploiement`, les plus récents d'abord. */
  deployments: () => searchTasks({ pipeline: "deploiement", limit: 200 }).then((r) => r.taches),
  submitTask,
  diagram: () => request<DiagramView>("/api/diagram"),
  diagramStatus: () => request<DiagramStatus>("/api/diagram/status"),
  dockerImages: () => request<DockerImageInventory>("/api/docker-images"),
  dockerImageDetail: (id: string) => request<DockerImageDetail>(`/api/docker-images/entree?id=${encodeURIComponent(id)}`),
  /** Relance ciblée (une entrée) ou globale : pipeline parent `images-docker-analyse`. */
  refreshDockerImages: (entree?: string) => submitTask("images-docker-analyse", entree ? { entree } : {}),
  dockerImagesWizard: () => request<{ entries: WizardEntry[] }>("/api/docker-images/assistant"),
  dockerImagesPreview: (selections: WizardSelection[]) => request<WizardPreview>("/api/docker-images/assistant/apercu", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ selections }) }),
  dockerImagesPublish: (selections: WizardSelection[]) => request<{ url: string; number: number; branch: string }>("/api/docker-images/assistant/publier", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ selections }) }),
  /** État courant des sauvegardes : tâche `sauvegardes-lecture` (ouverte au rôle lecteur). Volet inactif : `null`. */
  backupsRead: async (): Promise<BackupsRead | null> => {
    try { return await runTask<BackupsRead>("sauvegardes-lecture"); } catch (e) { if (inactive(e)) return null; throw e; }
  },
  /** Synchronisations : la recherche de tâches `sauvegardes-sync` (résultat joint), les plus récentes d'abord. */
  backupSyncs: async (): Promise<BackupsView["sync"]> => {
    const t = (await searchTasks<SyncOp>({ pipeline: "sauvegardes-sync", limit: 10, avec: "resultat" })).taches;
    const ops = t.map((x) => syncOpOf(x));
    const running = t.find((x) => x.status === "running");
    return { running: !!running, current_id: running?.id ?? null, last: ops[0] ?? null, history: ops };
  },
  /** Tâche `sauvegardes-sync` (simulation par défaut) : l'opération démarre avec l'identifiant de la tâche. */
  syncBackups: async (dry_run: boolean, delete_orphans = false): Promise<SyncOp> => {
    const { id } = await submitTask("sauvegardes-sync", { apply: !dry_run, delete_orphans });
    return { id, etat: "en_cours", dry_run, debut: new Date().toISOString(), run_id: id };
  },
  /** État d'une synchronisation : la tâche (statut) et, une fois finie, son résultat (l'opération avec son rapport). */
  syncOp: async (id: string, dry_run: boolean): Promise<SyncOp> => {
    const r = await request<TaskResult>(`/api/tasks/${encodeURIComponent(id)}/result`);
    if (!r.termine) return { id, etat: "en_cours", dry_run, debut: "", run_id: id };
    const o = r.resultat as SyncOp | null;
    if (o?.id) return { ...o, run_id: id };
    return { id, etat: r.statut === "succeeded" ? "reussi" : "echec", dry_run, debut: "", erreur: r.resume ?? undefined, run_id: id };
  },
  confirmations: () => request<ConfirmationsView>("/api/confirmations"),
  decide: (id: string, decision: "confirme" | "infirme" | "attente") => request<{ ok: boolean }>("/api/confirmations/decision", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id, decision }) }),
  proposePr: () => runTask<ProposedPr>("confirmations-pull-request"),
  depot: () => request<DepotState>("/api/depot"),
  confirmationsSuivi: () => request<ConformiteTracking>("/api/confirmations/suivi"),
  liensSuivi: () => request<ConformiteTracking>("/api/conformite/coolify/suivi"),
  conformiteCoolify: () => request<LiensView>("/api/conformite/coolify"),
  conformiteLocal: () => request<LiensLocal>("/api/conformite/coolify/local"),
  conformiteEtape: (equipe?: string) => request<LiensEtape>(`/api/conformite/coolify/etape${equipe ? `?${new URLSearchParams({ equipe })}` : ""}`),
  conformiteRessources: (equipe?: string) => request<LienRessources>(`/api/conformite/coolify/ressources${equipe ? `?${new URLSearchParams({ equipe })}` : ""}`),
  conformiteApercu: (stack: string, equipe: string, uuid: string) => request<LienProposition>(`/api/conformite/coolify/apercu?${new URLSearchParams({ stack, equipe, uuid })}`),
  conformiteBrouillon: (stack: string, action: "ajouter" | "retirer", ressource?: { equipe: string; uuid: string }) => request<{ ok: boolean }>("/api/conformite/coolify/brouillon", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ stack, action, ressource }) }),
  liensPr: () => runTask<ProposedPr>("liens-coolify-pull-request"),
  logout: () => request<{ ok: boolean }>("/auth/logout", { method: "POST" }),
};
