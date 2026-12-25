import dagre from "@dagrejs/dagre";
import type { Edge, Node } from "@xyflow/react";
import type { DiagramView, Finding, Flow } from "../types";

const COLORS = { public: "#f59e0b", tailnet: "#16a34a", local: "#64748b" } as const;
const NODE_W = 190;
const NODE_H = 54;

type Kind = "external" | "stack" | "server";
interface Leaf { id: string; label: string; server: string | null; kind: Kind }

/** Plus long dossier du catalogue qui préfixe l'extrémité ; sinon le serveur ou l'extérieur. */
function leafFor(endpoint: string, view: DiagramView): Leaf {
  const { diagram, catalog } = view;
  if (endpoint in diagram.externes) return { id: endpoint, label: diagram.externes[endpoint], server: null, kind: "external" };
  const parts = endpoint.split("/");
  for (let i = parts.length; i >= 1; i--) {
    const p = parts.slice(0, i).join("/");
    if (catalog.nodes[p]) return { id: p, label: parts.slice(1, i).join("/"), server: parts[0], kind: "stack" };
  }
  if (endpoint in diagram.serveurs) return { id: endpoint, label: diagram.serveurs[endpoint], server: endpoint, kind: "server" };
  return { id: endpoint, label: endpoint, server: parts.length > 1 ? parts[0] : null, kind: "stack" };
}

export function severityByLeaf(view: DiagramView): Map<string, Finding["severity"]> {
  const rank = { info: 0, warning: 1, error: 2 } as const;
  const out = new Map<string, Finding["severity"]>();
  for (const f of view.findings) {
    const l = leafFor(f.subject.split(" → ")[0], view).id;
    const cur = out.get(l);
    if (!cur || rank[f.severity] > rank[cur]) out.set(l, f.severity);
  }
  return out;
}

export function buildGraph(view: DiagramView, hidden: Set<string>) {
  const leaves = new Map<string, Leaf>();
  const edgesAgg = new Map<string, { from: string; to: string; flows: Flow[] }>();
  for (const f of view.diagram.flux) {
    if (hidden.has(f.via)) continue;
    const a = leafFor(f.de, view), b = leafFor(f.vers, view);
    leaves.set(a.id, a); leaves.set(b.id, b);
    if (a.id === b.id) continue;
    const key = `${a.id}>${b.id}`;
    const e = edgesAgg.get(key) ?? { from: a.id, to: b.id, flows: [] };
    e.flows.push(f);
    edgesAgg.set(key, e);
  }
  const g = new dagre.graphlib.Graph({ compound: true });
  g.setGraph({ rankdir: "LR", nodesep: 24, ranksep: 110 });
  g.setDefaultEdgeLabel(() => ({}));
  const servers = new Set<string>();
  leaves.forEach((l) => { if (l.server) servers.add(l.server); });
  // Graphe composé : chaque serveur est un cluster, donc leurs boîtes ne se chevauchent jamais.
  servers.forEach((s) => g.setNode(`group:${s}`, {}));
  leaves.forEach((l) => {
    g.setNode(l.id, { width: NODE_W, height: NODE_H });
    if (l.server) g.setParent(l.id, `group:${l.server}`);
  });
  edgesAgg.forEach((e) => g.setEdge(e.from, e.to));
  dagre.layout(g);

  const sev = severityByLeaf(view);
  const nodes: Node[] = [];
  servers.forEach((server) => {
    const c = g.node(`group:${server}`);
    nodes.push({
      id: `group:${server}`, type: "group", position: { x: c.x - c.width / 2, y: c.y - c.height / 2 }, selectable: false, draggable: false,
      data: { label: server },
      style: { width: c.width, height: c.height, background: "rgba(22,163,74,0.06)", border: "2px dashed #16a34a", borderRadius: 14, zIndex: -1 },
    });
    nodes.push({
      id: `title:${server}`, position: { x: c.x - c.width / 2 + 12, y: c.y - c.height / 2 + 6 }, selectable: false, draggable: false,
      data: { label: `${server} · ${view.diagram.serveurs[server] ?? ""}` },
      style: { border: "none", background: "transparent", color: "#166534", fontWeight: 700, fontSize: 13, width: 300, textAlign: "left", padding: 0 },
    });
  });
  leaves.forEach((l) => {
    const p = g.node(l.id);
    const s = sev.get(l.id);
    const ring = s === "error" ? "#dc2626" : s === "warning" ? "#f59e0b" : l.kind === "external" ? "#6366f1" : "#94a3b8";
    nodes.push({
      id: l.id, position: { x: p.x - NODE_W / 2, y: p.y - NODE_H / 2 }, data: { label: l.label }, draggable: true,
      style: { width: NODE_W, height: NODE_H, border: `2px solid ${ring}`, borderRadius: l.kind === "external" ? 27 : 8, background: "white", fontSize: 12, display: "flex", alignItems: "center", justifyContent: "center", textAlign: "center", color: "#0f172a" },
    });
  });
  const edges: Edge[] = [...edgesAgg.values()].map((e, i) => {
    const via = e.flows[0].via;
    const uncertain = e.flows.every((f) => f.a_confirmer);
    const ports = [...new Set(e.flows.flatMap((f) => f.ports.map(String)))].join(", ");
    return {
      id: `e${i}`, source: e.from, target: e.to, type: "default", label: ports, animated: via === "tailnet",
      markerEnd: { type: "arrowclosed" as const, color: COLORS[via] },
      style: { stroke: COLORS[via], strokeWidth: 1.6, strokeDasharray: uncertain ? "6 4" : undefined },
      labelStyle: { fontSize: 10 }, data: { flows: e.flows },
    };
  });
  return { nodes, edges };
}
