import type { DiagramStatus, DiagramView, Me, Pipeline, Run, RunSummary } from "./types";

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
  diagram: () => request<DiagramView>("/api/diagram"),
  diagramStatus: () => request<DiagramStatus>("/api/diagram/status"),
  logout: () => request<{ ok: boolean }>("/auth/logout", { method: "POST" }),
};
