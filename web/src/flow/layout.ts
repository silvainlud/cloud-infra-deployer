import dagre from "@dagrejs/dagre";

/** Module de flow partagé (pages Exécutions ; la page Diagramme peut l'adopter). Mise en page dagre gauche → droite d'éléments reliés. */
export interface FlowItem { id: string; w: number; h: number }
export interface FlowPos { x: number; y: number }

export function layoutDag(items: FlowItem[], edges: [string, string][], o: { nodesep?: number; ranksep?: number; rankdir?: "LR" | "TB" } = {}): { pos: Map<string, FlowPos>; w: number; h: number } {
  const g = new dagre.graphlib.Graph();
  g.setGraph({ rankdir: o.rankdir ?? "LR", nodesep: o.nodesep ?? 24, ranksep: o.ranksep ?? 56, marginx: 0, marginy: 0 });
  g.setDefaultEdgeLabel(() => ({}));
  const ids = new Set(items.map((i) => i.id));
  items.forEach((i) => g.setNode(i.id, { width: i.w, height: i.h }));
  edges.filter(([a, b]) => a !== b && ids.has(a) && ids.has(b)).forEach(([a, b]) => g.setEdge(a, b));
  dagre.layout(g);
  const pos = new Map<string, FlowPos>();
  let w = 0, h = 0;
  for (const i of items) {
    const n = g.node(i.id);
    pos.set(i.id, { x: n.x - i.w / 2, y: n.y - i.h / 2 });
    w = Math.max(w, n.x + i.w / 2); h = Math.max(h, n.y + i.h / 2);
  }
  return { pos, w, h };
}
