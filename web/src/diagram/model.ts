import type { DiagramView, Finding, Flow, Severity, Via } from "../types";

export type Level = "servers" | "stacks" | "containers";
export type DbKind = "stockage" | "sans_stockage";

export interface ContainerM { id: string; stack: string; name: string; db: DbKind | null }
export interface StackM {
  id: string; server: string; name: string; containers: ContainerM[];
  /** Au moins un flux public entre dans la stack (via Traefik ou en direct). */
  exposed: boolean; hasDb: boolean; severity: Severity | null;
}
export interface ServerM { id: string; host: string }
export interface ExternalM { id: string; key: string; label: string }

export type EndpointKind = "external" | "host" | "stack" | "container";
export interface Endpoint { kind: EndpointKind; id: string; server: string | null; stack: string | null; container: string | null }

export interface ResolvedFlow {
  flow: Flow; index: number; from: Endpoint; to: Endpoint;
  /** Service visé par `ports_internes` (« headscale 8080 »), s'il est précisé. */
  toService: string | null;
  internalPorts: string[];
  viaProxy: boolean;
}

export interface Model {
  view: DiagramView;
  servers: ServerM[];
  externals: Map<string, ExternalM>;
  stacks: Map<string, StackM>;
  containers: Map<string, ContainerM>;
  flows: ResolvedFlow[];
}

const RANK: Record<Severity, number> = { info: 0, warning: 1, error: 2 };

export function parseInternal(entry: string): { service: string | null; port: string } {
  const m = entry.trim().match(/^(\S+)\s+(\S+)$/);
  return m ? { service: m[1], port: m[2] } : { service: null, port: entry.trim() };
}

export function buildModel(view: DiagramView): Model {
  const { diagram, catalog } = view;
  const externals = new Map<string, ExternalM>();
  for (const [key, label] of Object.entries(diagram.externes)) externals.set(`ext:${key}`, { id: `ext:${key}`, key, label });
  const servers: ServerM[] = Object.entries(diagram.serveurs).map(([id, host]) => ({ id, host }));

  const stacks = new Map<string, StackM>();
  const containers = new Map<string, ContainerM>();
  const ensureStack = (server: string, name: string): StackM => {
    const id = `${server}/${name}`;
    let s = stacks.get(id);
    if (!s) { s = { id, server, name, containers: [], exposed: false, hasDb: false, severity: null }; stacks.set(id, s); }
    return s;
  };
  const ensureContainer = (stack: StackM, name: string): ContainerM => {
    const id = `${stack.id}/${name}`;
    let c = containers.get(id);
    if (!c) {
      c = { id, stack: stack.id, name, db: diagram.bases[id] ?? null };
      containers.set(id, c);
      stack.containers.push(c);
    }
    return c;
  };

  // Stacks et conteneurs connus du catalogue (dossier src/<serveur>/<stack>/…).
  for (const node of Object.values(catalog.nodes)) {
    const [server, name, ...rest] = node.path.split("/");
    if (!server || !name) continue;
    void rest;
    const s = ensureStack(server, name);
    for (const svc of node.all_services ?? []) ensureContainer(s, svc);
  }
  for (const key of Object.keys(diagram.bases)) {
    const [server, name, ...rest] = key.split("/");
    if (server && name && rest.length) ensureContainer(ensureStack(server, name), rest.join("/"));
  }

  const resolve = (ep: string): Endpoint => {
    if (diagram.externes[ep] !== undefined) return { kind: "external", id: `ext:${ep}`, server: null, stack: null, container: null };
    const parts = ep.split("/");
    if (parts.length === 1) {
      if (diagram.serveurs[ep] !== undefined) return { kind: "host", id: `host:${ep}`, server: ep, stack: null, container: null };
      externals.set(`ext:${ep}`, { id: `ext:${ep}`, key: ep, label: ep });
      return { kind: "external", id: `ext:${ep}`, server: null, stack: null, container: null };
    }
    const s = ensureStack(parts[0], parts[1]);
    if (parts.length === 2) return { kind: "stack", id: s.id, server: s.server, stack: s.id, container: null };
    const c = ensureContainer(s, parts.slice(2).join("/"));
    return { kind: "container", id: c.id, server: s.server, stack: s.id, container: c.id };
  };

  const flows: ResolvedFlow[] = diagram.flux.map((flow, index) => {
    const from = resolve(flow.de), to = resolve(flow.vers);
    const internals = (flow.ports_internes ?? []).map(parseInternal);
    const toService = to.kind === "stack" ? internals.find((i) => i.service)?.service ?? null : null;
    return {
      flow, index, from, to, toService, internalPorts: internals.map((i) => i.port),
      viaProxy: flow.via === "public" && !flow.sans_proxy && (to.kind === "stack" || to.kind === "container"),
    };
  });

  for (const f of flows) {
    if (f.flow.via === "public" && f.to.stack) stacks.get(f.to.stack)!.exposed = true;
  }
  for (const s of stacks.values()) {
    s.containers.sort((a, b) => a.name.localeCompare(b.name));
    s.hasDb = s.containers.some((c) => c.db);
  }
  for (const fd of view.findings as Finding[]) {
    const first = fd.subject.split(" → ")[0];
    const parts = first.split("/");
    const s = parts.length >= 2 ? stacks.get(`${parts[0]}/${parts[1]}`) : undefined;
    if (s && (!s.severity || RANK[fd.severity] > RANK[s.severity])) s.severity = fd.severity;
  }
  return { view, servers, externals, stacks, containers, flows };
}

/** Type de lien affiché : le transport de reseau.yaml (`via`) ou « sso » (authentification Keycloak, qui l'emporte sur le transport). */
export type Kind = Via | "sso";
export const VIA_COLOR: Record<Kind, string> = { public: "#d97706", tailnet: "#16a34a", local: "#74829a", sso: "#8b5cf6" };
export const VIA_LABEL: Record<Kind, string> = { public: "Public (Traefik)", tailnet: "Tailnet (Headscale)", local: "Réseau Docker local", sso: "SSO (Keycloak)" };
const KEYCLOAK = /(^|\/)keycloak$/;
/**
 * Règle SSO, déduite de reseau.yaml sans en changer le format : un flux dont la cible est la stack ou un conteneur de Keycloak
 * (la stack ou son conteneur `keycloak`, pas sa base ni son pgdog) et dont la source n'est pas dans la stack Keycloak elle-même. Les flux internes au cluster Keycloak
 * (base, cache, réplication entre nœuds, tailscale) restent du transport ordinaire.
 */
export function kindOf(rf: { flow: Flow; to: { stack?: string | null; container?: string | null }; from: { stack?: string | null } }): Kind {
  const toKc = KEYCLOAK.test(rf.to.stack ?? "") && (!rf.to.container || KEYCLOAK.test(rf.to.container)), fromKc = KEYCLOAK.test(rf.from.stack ?? "");
  return toKc && !fromKc ? "sso" : rf.flow.via;
}

export function nodeTitle(model: Model, id: string): string {
  if (id.startsWith("ext:")) return model.externals.get(id)?.label ?? id.slice(4);
  if (id.startsWith("host:")) return `Hôte ${id.slice(5)}`;
  if (id.startsWith("traefik:")) return `Traefik · ${id.slice(8)}`;
  if (id.startsWith("srv:")) return id.slice(4);
  return id;
}
