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

export const api = {
  me: () => request<Me>("/api/me"),
  pipelines: () => request<Pipeline[]>("/api/pipelines"),
  runs: () => request<RunSummary[]>("/api/runs?limit=100"),
  run: (id: string) => request<Run>(`/api/runs/${encodeURIComponent(id)}`),
  launch: (id: string) => request<{ id: string }>(`/api/pipelines/${encodeURIComponent(id)}/runs`, { method: "POST" }),
  applications: () => request<ApplicationsView>("/api/applications"),
  /** Point d'entrée unique des exécutions : renvoie l'identifiant de la tâche (202). */
  submitTask: (pipeline: string, params: Record<string, unknown>) => request<{ id: string }>("/api/tasks", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pipeline, params }) }),
  diagram: () => request<DiagramView>("/api/diagram"),
  diagramStatus: () => request<DiagramStatus>("/api/diagram/status"),
  backups: () => request<BackupsView>("/api/sauvegardes"),
  syncBackups: (dry_run: boolean, supprimer_orphelins = false) => request<SyncOp>("/api/sauvegardes/sync", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ dry_run, supprimer_orphelins }) }),
  syncOp: (id: string) => request<SyncOp>(`/api/sauvegardes/sync/${encodeURIComponent(id)}`),
  confirmations: () => request<ConfirmationsView>("/api/confirmations"),
  decide: (id: string, decision: "confirme" | "infirme" | "attente") => request<{ ok: boolean }>("/api/confirmations/decision", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id, decision }) }),
  proposePr: () => request<ProposedPr>("/api/confirmations/pull-request", { method: "POST" }),
  depot: () => request<DepotState>("/api/depot"),
  syncDepot: () => request<{ ok: boolean }>("/api/depot/synchroniser", { method: "POST" }),
  conformite: () => request<ConformiteTracking>("/api/conformite"),
  conformiteCoolify: () => request<LiensView>("/api/conformite/coolify"),
  conformiteBrouillon: (stack: string, action: "ajouter" | "retirer") => request<{ ok: boolean }>("/api/conformite/coolify/brouillon", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ stack, action }) }),
  conformitePr: () => request<ProposedPr>("/api/conformite/pull-request", { method: "POST" }),
  logout: () => request<{ ok: boolean }>("/auth/logout", { method: "POST" }),
};
