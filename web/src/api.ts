import type { ApplicationsView, ConformiteTracking, LiensView, DepotState, BackupsView, ConfirmationsView, ProposedPr, DiagramStatus, DiagramView, Me, Pipeline, Run, RunSummary, SyncOp } from "./types";

export class ApiError extends Error {
  constructor(public status: number, message: string) { super(message); }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { credentials: "same-origin", ...init, headers: { "X-Requested-With": "deployer", ...init?.headers } });
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    throw new ApiError(r.status, body.message ?? `HTTP ${r.status}`);
  }
  return r.json() as Promise<T>;
}

/** Résultat d'une tâche (`GET /api/tasks/{id}/result`) : 202 tant qu'elle tourne, 200 une fois finie. */
export interface TaskResult {
  id: string; pipeline: string; statut: "running" | "succeeded" | "failed"; termine: boolean; resume?: string | null;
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
      if (r.statut === "failed") throw new ApiError(500, r.resume ?? "La tâche a échoué.");
      return r.resultat as T;
    }
    await sleep(500);
  }
}

/** Point d'entrée unique des exécutions : renvoie l'identifiant de la tâche (202). */
const submitTask = (pipeline: string, params: Record<string, unknown>) =>
  request<{ id: string }>("/api/tasks", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline, params }) });

export const api = {
  me: () => request<Me>("/api/me"),
  pipelines: () => request<Pipeline[]>("/api/pipelines"),
  runs: () => request<RunSummary[]>("/api/tasks?limit=100"),
  run: (id: string) => request<Run>(`/api/tasks/${encodeURIComponent(id)}`),
  launch: (id: string) => submitTask(id, {}),
  applications: () => request<ApplicationsView>("/api/applications"),
  submitTask,
  diagram: () => request<DiagramView>("/api/diagram"),
  diagramStatus: () => request<DiagramStatus>("/api/diagram/status"),
  backups: () => request<BackupsView>("/api/sauvegardes"),
  /** Tâche `sauvegardes-sync` (simulation par défaut) : l'opération démarre avec l'identifiant de la tâche. */
  syncBackups: async (dry_run: boolean, delete_orphans = false): Promise<SyncOp> => {
    const { id } = await submitTask("sauvegardes-sync", { apply: !dry_run, delete_orphans });
    return { id, etat: "en_cours", dry_run, debut: new Date().toISOString(), run_id: id };
  },
  /** État de la synchronisation : la tâche tourne (202) ou, une fois finie, l'opération relue dans la vue des sauvegardes. */
  syncOp: async (id: string, dry_run: boolean): Promise<SyncOp> => {
    const r = await request<TaskResult>(`/api/tasks/${encodeURIComponent(id)}/result`);
    if (!r.termine) return { id, etat: "en_cours", dry_run, debut: "", run_id: id };
    const v = await request<BackupsView>("/api/sauvegardes");
    const o = v.sync.history?.find((h) => h.id === id) ?? (v.sync.last?.id === id ? v.sync.last : undefined);
    return o ?? { id, etat: r.statut === "succeeded" ? "reussi" : "echec", dry_run, debut: "", erreur: r.resume ?? undefined, run_id: id };
  },
  confirmations: () => request<ConfirmationsView>("/api/confirmations"),
  decide: (id: string, decision: "confirme" | "infirme" | "attente") => request<{ ok: boolean }>("/api/confirmations/decision", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id, decision }) }),
  proposePr: () => runTask<ProposedPr>("confirmations-pull-request"),
  depot: () => request<DepotState>("/api/depot"),
  conformite: () => request<ConformiteTracking>("/api/conformite"),
  conformiteCoolify: () => request<LiensView>("/api/conformite/coolify"),
  conformiteBrouillon: (stack: string, action: "ajouter" | "retirer") => request<{ ok: boolean }>("/api/conformite/coolify/brouillon", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ stack, action }) }),
  conformitePr: () => runTask<ProposedPr>("conformite-pull-request"),
  logout: () => request<{ ok: boolean }>("/auth/logout", { method: "POST" }),
};
