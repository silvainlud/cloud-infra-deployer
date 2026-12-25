import type { DiagramStatus, ResourceState, ResourceStatus } from "../types";

export const STATE_STYLE: Record<ResourceState, { label: string; dot: string; text: string }> = {
  running: { label: "En marche", dot: "bg-success", text: "text-success" },
  degraded: { label: "Dégradé", dot: "bg-warning", text: "text-warning" },
  stopped: { label: "Arrêté", dot: "bg-error", text: "text-error" },
  unknown: { label: "État inconnu", dot: "bg-base-content/30", text: "text-base-content/60" },
};

const SEVERITY: Record<ResourceState, number> = { unknown: 0, running: 1, degraded: 2, stopped: 3 };

export interface StackStatus { state: ResourceState; resources: ResourceStatus[] }

/** `server/stack` d'un dossier du dépôt (`server/stack/sous-dossier` compris). */
export const stackOf = (path: string) => path.split("/").slice(0, 2).join("/");

/** Pire état parmi les ressources Coolify d'une stack ; « inconnu » si aucune ou si Coolify est injoignable. */
export function indexStatus(status: DiagramStatus | undefined): Map<string, StackStatus> {
  const out = new Map<string, StackStatus>();
  for (const r of status?.resources ?? []) {
    const id = stackOf(r.path);
    const cur = out.get(id) ?? { state: "unknown" as ResourceState, resources: [] };
    cur.resources.push(r);
    // « inconnu » ne masque jamais un état connu, mais un arrêt prime sur le reste.
    if (cur.resources.length === 1 || r.state !== "unknown") {
      const known = cur.resources.filter((x) => x.state !== "unknown").map((x) => x.state);
      cur.state = known.length ? known.reduce((a, b) => (SEVERITY[b] > SEVERITY[a] ? b : a)) : "unknown";
    }
    out.set(id, cur);
  }
  return out;
}

export interface Domain { url: string; host: string; path: string; port: string | null; service: string | null; source: "coolify" | "endpoint.md" }

/** Domaines d'exposition d'une stack, dédoublonnés (Coolify, sinon `endpoint.md`). */
export function domainsOf(st: StackStatus | undefined): Domain[] {
  const seen = new Set<string>(), out: Domain[] = [];
  for (const r of st?.resources ?? []) for (const e of r.exposures ?? []) {
    const url = /^https?:\/\//.test(e.url) ? e.url : `https://${e.url}`;
    const key = url + (e.port ?? "");
    if (seen.has(key)) continue;
    seen.add(key);
    try { const u = new URL(url); out.push({ url, host: u.hostname, path: u.pathname === "/" ? "" : u.pathname, port: e.port, service: e.service ?? null, source: e.source }); } catch { out.push({ url, host: e.url, path: "", port: e.port, service: e.service ?? null, source: e.source }); }
  }
  return out;
}

export const middlewaresOf = (st: StackStatus | undefined) => [...new Set((st?.resources ?? []).flatMap((r) => r.middlewares ?? []))];
