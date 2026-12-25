export type Severity = "info" | "warning" | "error";
export type RunStatus = "running" | "succeeded" | "failed";
export interface Finding { code: string; severity: Severity; subject: string; message: string }
export interface Identity { subject: string; name: string; email: string | null; groups: string[] }
export interface Me { identity: Identity; role: "viewer" | "operator" | null }
export interface Pipeline { id: string; title: string; description: string; launchable: boolean; read_only: boolean }
export interface RunSummary {
  id: string; pipeline: string; trigger: { kind: string; actor: string }; status: RunStatus;
  started_at: string; finished_at: string | null; summary: string | null;
}
export interface TraceEvent { at: string; level: "debug" | "info" | "warn" | "error"; step: string; message: string }
export interface StepReport { name: string; status: "ok" | "warning" | "failed"; duration_ms: number; detail: string }
export interface Report { summary: string; steps: StepReport[]; findings: Finding[] }
export interface Run extends Omit<RunSummary, "summary"> { events: TraceEvent[]; report: Report | null }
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

/** État agrégé d'une ressource Coolify (`GET /api/diagram/status`). */
export type ResourceState = "running" | "stopped" | "degraded" | "unknown";
export type ResourceHealth = "healthy" | "unhealthy" | "unknown";
export interface ResourceStatus {
  path: string; team: string; uuid: string; kind: "application" | "service" | "database"; name: string;
  state: ResourceState; health: ResourceHealth; raw_status: string | null; updated_at: string | null; last_online_at: string | null; url: string | null;
  /** Domaines d'exposition (`fqdn` Coolify) ; vides si Coolify n'en renvoie pas. */
  domains: string[];
  /** Domaines fusionnés : Coolify en priorité, sinon `endpoint.md`. */
  exposures: { url: string; port: string | null; service: string | null; source: "coolify" | "endpoint.md" }[];
  /** Middlewares Traefik documentés dans `endpoint.md`. */
  middlewares: string[];
}
export interface DiagramStatus {
  generated_at: string;
  /** Équipes Coolify illisibles (équipe → raison) : leurs stacks restent « état inconnu ». */
  unreachable: Record<string, string>;
  resources: ResourceStatus[];
}
