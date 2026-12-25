import dagre from "@dagrejs/dagre";
import type { Edge, Node } from "@xyflow/react";
import type { Via } from "../types";
import { type Endpoint, type Level, type Model, type ResolvedFlow, VIA_COLOR } from "./model";

export const SIZE = {
  stack: { w: 220, h: 82 },
  container: { w: 180, h: 44 },
  external: { w: 176, h: 52 },
  host: { w: 176, h: 52 },
  traefik: { w: 176, h: 56 },
  server: { w: 270, h: 132 },
};
const ZONE_PAD = 26, ZONE_HEAD = 54, GROUP_PAD = 14, GROUP_HEAD = 46;

export interface LayoutOpts {
  level: Level; expanded: Set<string>; hiddenVia: Set<Via>;
  /** Fait passer par Traefik tous les flux publics, pas seulement ceux qui entrent depuis l'extérieur. */
  proxyAll?: boolean;
}
export type EdgeRole = "direct" | "proxy-in" | "proxy-out";
export interface EdgeData extends Record<string, unknown> { flows: ResolvedFlow[]; via: Via; uncertain: boolean; role: EdgeRole }
export interface Rect { x: number; y: number; w: number; h: number }
export interface Layout { nodes: Node[]; edges: Edge[]; rects: Map<string, Rect> }

interface Item { id: string; w: number; h: number }
interface Block { pos: Map<string, { x: number; y: number }>; w: number; h: number }

/** Les éléments reliés passent par dagre (gauche → droite) ; les isolés sont rangés en grille dessous. */
function layoutBlock(items: Item[], edges: [string, string][], o: { nodesep: number; ranksep: number; cols: number }): Block {
  const ids = new Set(items.map((i) => i.id));
  const links = edges.filter(([a, b]) => a !== b && ids.has(a) && ids.has(b));
  const linked = new Set(links.flat());
  const pos = new Map<string, { x: number; y: number }>();
  let w = 0, h = 0;
  const connected = items.filter((i) => linked.has(i.id));
  if (connected.length) {
    const g = new dagre.graphlib.Graph();
    g.setGraph({ rankdir: "LR", nodesep: o.nodesep, ranksep: o.ranksep, marginx: 0, marginy: 0 });
    g.setDefaultEdgeLabel(() => ({}));
    connected.forEach((i) => g.setNode(i.id, { width: i.w, height: i.h }));
    links.forEach(([a, b]) => g.setEdge(a, b));
    dagre.layout(g);
    for (const i of connected) {
      const n = g.node(i.id);
      pos.set(i.id, { x: n.x - i.w / 2, y: n.y - i.h / 2 });
      w = Math.max(w, n.x + i.w / 2); h = Math.max(h, n.y + i.h / 2);
    }
  }
  const rest = items.filter((i) => !linked.has(i.id));
  if (rest.length) {
    const rowH = Math.max(...rest.map((i) => i.h));
    const colW = Math.max(...rest.map((i) => i.w));
    const top = h ? h + o.ranksep / 2 : 0;
    rest.forEach((i, k) => {
      const x = (k % o.cols) * (colW + o.nodesep), y = top + Math.floor(k / o.cols) * (rowH + o.nodesep);
      pos.set(i.id, { x, y });
      w = Math.max(w, x + i.w); h = Math.max(h, y + i.h);
    });
  }
  return { pos, w, h };
}

/** Choisit les poignées selon la position relative (tracé orthogonal lisible). */
export function pickHandles(a: Rect, b: Rect): { s: string; t: string } {
  if (b.x >= a.x + a.w - 6) return { s: "s-r", t: "t-l" };
  if (b.x + b.w <= a.x + 6) return { s: "s-l", t: "t-r" };
  return b.y >= a.y ? { s: "s-b", t: "t-t" } : { s: "s-t", t: "t-b" };
}

export function buildLayout(model: Model, opts: LayoutOpts): Layout {
  const { level } = opts;
  const isExpanded = (stackId: string) => level === "containers" || opts.expanded.has(stackId);

  const vis = (ep: Endpoint, service?: string | null): string => {
    switch (ep.kind) {
      case "external": return ep.id;
      case "host": return level === "servers" ? `srv:${ep.server}` : ep.id;
      case "stack": {
        if (level === "servers") return `srv:${ep.server}`;
        const c = service && isExpanded(ep.id) ? `${ep.id}/${service}` : null;
        return c && model.containers.has(c) ? c : ep.id;
      }
      case "container": return level === "servers" ? `srv:${ep.server}` : isExpanded(ep.stack!) ? ep.id : ep.stack!;
    }
  };

  // --- Arêtes agrégées (les flux opposés de même nature se fondent en une seule arête à deux flèches) ---
  interface Agg { source: string; target: string; via: Via; flows: ResolvedFlow[]; ports: Set<string>; role: EdgeRole; fwd: boolean; back: boolean }
  const aggs = new Map<string, Agg>();
  const usedTraefik = new Set<string>();
  const add = (a: string, b: string, rf: ResolvedFlow, ports: string[], role: EdgeRole) => {
    if (a === b) return;
    const [lo, hi] = a < b ? [a, b] : [b, a];
    const key = `${lo}|${hi}|${rf.flow.via}|${role}`;
    let e = aggs.get(key);
    if (!e) { e = { source: a, target: b, via: rf.flow.via, flows: [], ports: new Set(), role, fwd: false, back: false }; aggs.set(key, e); }
    if (e.source === a) e.fwd = true; else e.back = true;
    if (!e.flows.includes(rf)) e.flows.push(rf);
    ports.forEach((p) => e!.ports.add(p));
  };
  for (const rf of model.flows) {
    if (opts.hiddenVia.has(rf.flow.via)) continue;
    const from = vis(rf.from), to = vis(rf.to, rf.toService);
    const ports = rf.flow.ports.map(String);
    if (level !== "servers" && rf.viaProxy && rf.to.server && (opts.proxyAll || rf.from.kind === "external" || rf.from.kind === "host")) {
      const p = `traefik:${rf.to.server}`;
      if (from === p) continue;
      usedTraefik.add(rf.to.server);
      add(from, p, rf, ports, "proxy-in");
      add(p, to, rf, rf.internalPorts, "proxy-out");
    } else add(from, to, rf, ports, "direct");
  }

  const nodes: Node[] = [];
  const rects = new Map<string, Rect>();
  const parentOf = new Map<string, string>();
  const edgePairs: [string, string][] = [...aggs.values()].map((e) => [e.source, e.target]);
  const usedIds = new Set(edgePairs.flat());

  if (level === "servers") {
    const items: Item[] = [
      ...model.servers.map((s) => ({ id: `srv:${s.id}`, ...SIZE.server })),
      ...[...usedIds].filter((i) => i.startsWith("ext:")).map((id) => ({ id, ...SIZE.external })),
    ];
    const blk = layoutBlock(items, edgePairs, { nodesep: 60, ranksep: 200, cols: 3 });
    for (const s of model.servers) {
      const p = blk.pos.get(`srv:${s.id}`)!;
      const stacks = [...model.stacks.values()].filter((x) => x.server === s.id);
      nodes.push({
        id: `srv:${s.id}`, type: "server", position: p, data: {
          kind: "server", label: s.id, sub: s.host, stacks: stacks.length,
          containers: stacks.reduce((n, x) => n + x.containers.length, 0), exposed: stacks.filter((x) => x.exposed).length,
        },
      });
      rects.set(`srv:${s.id}`, { ...p, ...SIZE.server });
    }
    for (const it of items.filter((i) => i.id.startsWith("ext:"))) {
      const p = blk.pos.get(it.id)!;
      nodes.push({ id: it.id, type: "external", position: p, data: { kind: "external", label: model.externals.get(it.id)?.label ?? it.id, key: model.externals.get(it.id)?.key } });
      rects.set(it.id, { ...p, w: it.w, h: it.h });
    }
  } else {
    // 1. Intérieur de chaque stack dépliée.
    const inner = new Map<string, Block>();
    const stackSize = new Map<string, { w: number; h: number }>();
    for (const s of model.stacks.values()) {
      if (!isExpanded(s.id)) { stackSize.set(s.id, SIZE.stack); continue; }
      const own = s.containers.map((c) => ({ id: c.id, ...SIZE.container }));
      const pairs = edgePairs.filter(([a, b]) => a.startsWith(`${s.id}/`) && b.startsWith(`${s.id}/`));
      const blk = layoutBlock(own, pairs, { nodesep: 14, ranksep: 56, cols: 2 });
      inner.set(s.id, blk);
      stackSize.set(s.id, { w: Math.max(blk.w + GROUP_PAD * 2, 260), h: Math.max(blk.h, 30) + GROUP_HEAD + GROUP_PAD });
    }
    const ownerOf = (id: string) => {
      const c = model.containers.get(id);
      return c ? c.stack : id;
    };
    // 2. Zone de chaque serveur : stacks, Traefik et hôte.
    const zoneIds = model.servers.map((s) => s.id);
    for (const s of model.stacks.values()) if (!zoneIds.includes(s.server)) zoneIds.push(s.server);
    let x0 = 0;
    for (const zid of zoneIds) {
      const stacks = [...model.stacks.values()].filter((s) => s.server === zid);
      const items: Item[] = stacks.map((s) => ({ id: s.id, ...stackSize.get(s.id)! }));
      if (!items.length) continue;
      const pairs = edgePairs.map(([a, b]) => [ownerOf(a), ownerOf(b)] as [string, string]);
      const blk = layoutBlock(items, pairs, { nodesep: 24, ranksep: 70, cols: 4 });
      // Marge supplémentaire côté Traefik (gauche) et hôte (droite) : ils débordent à moitié sur la bordure.
      const padL = ZONE_PAD + (usedTraefik.has(zid) ? SIZE.traefik.w / 2 + 16 : 0);
      const padR = ZONE_PAD + (usedIds.has(`host:${zid}`) ? SIZE.host.w / 2 + 16 : 0);
      const zw = blk.w + padL + padR, zh = blk.h + ZONE_PAD + ZONE_HEAD;
      const host = model.servers.find((s) => s.id === zid)?.host ?? "";
      nodes.push({
        id: `zone:${zid}`, type: "zone", position: { x: x0, y: 0 }, selectable: false, draggable: false, focusable: false,
        style: { width: zw, height: zh }, data: { kind: "zone", label: zid, sub: host, stacks: stacks.length, index: zoneIds.indexOf(zid) },
      });
      rects.set(`zone:${zid}`, { x: x0, y: 0, w: zw, h: zh });
      const place = (id: string): Rect => {
        const p = blk.pos.get(id)!, it = items.find((i) => i.id === id)!;
        const rel = { x: p.x + padL, y: p.y + ZONE_HEAD };
        parentOf.set(id, `zone:${zid}`);
        rects.set(id, { x: x0 + rel.x, y: rel.y, w: it.w, h: it.h });
        return { ...rel, w: it.w, h: it.h };
      };
      // Entrées du serveur : à cheval sur la bordure de la zone (Traefik côté entrée des flux, hôte côté sortie).
      const onBorder = (id: string, type: "traefik" | "host", size: { w: number; h: number }, rel: { x: number; y: number }, data: Record<string, unknown>) => {
        parentOf.set(id, `zone:${zid}`);
        rects.set(id, { x: x0 + rel.x, y: rel.y, ...size });
        nodes.push({ id, type, parentId: `zone:${zid}`, position: rel, data });
      };
      if (usedTraefik.has(zid)) onBorder(`traefik:${zid}`, "traefik", SIZE.traefik, { x: -SIZE.traefik.w / 2, y: zh / 2 - SIZE.traefik.h / 2 }, { kind: "traefik", label: "Traefik", sub: `Proxy de ${zid}`, server: zid });
      if (usedIds.has(`host:${zid}`)) onBorder(`host:${zid}`, "host", SIZE.host, { x: zw - SIZE.host.w / 2, y: zh / 2 - SIZE.host.h / 2 }, { kind: "host", label: `Hôte ${zid}`, sub: host, server: zid });
      for (const it of items) {
        const r = place(it.id);
        const base = { parentId: `zone:${zid}`, position: { x: r.x, y: r.y } };
        {
          const s = model.stacks.get(it.id)!;
          if (!isExpanded(s.id)) {
            nodes.push({ id: s.id, type: "stack", ...base, style: { width: r.w, height: r.h }, data: { kind: "stack", label: s.name, stack: s } });
          } else {
            nodes.push({ id: s.id, type: "stackGroup", ...base, style: { width: r.w, height: r.h }, data: { kind: "stack", label: s.name, stack: s, expanded: true } });
            const blk2 = inner.get(s.id)!;
            const abs = rects.get(s.id)!;
            for (const c of s.containers) {
              const cp = blk2.pos.get(c.id)!;
              nodes.push({
                id: c.id, type: "container", parentId: s.id, position: { x: cp.x + GROUP_PAD, y: cp.y + GROUP_HEAD },
                data: { kind: "container", label: c.name, container: c, stack: s },
              });
              rects.set(c.id, { x: abs.x + cp.x + GROUP_PAD, y: abs.y + cp.y + GROUP_HEAD, ...SIZE.container });
            }
          }
        }
      }
      x0 += zw + 170;
    }
    // 3. Externes : colonne à gauche, alignés sur la moyenne verticale de leurs voisins.
    const extIds = [...usedIds].filter((i) => i.startsWith("ext:"));
    const targetY = new Map<string, number>();
    for (const id of extIds) {
      const ys = edgePairs.flatMap(([a, b]) => (a === id ? [b] : b === id ? [a] : [])).map((n) => rects.get(n)).filter(Boolean).map((r) => r!.y + r!.h / 2);
      targetY.set(id, ys.length ? ys.reduce((p, c) => p + c, 0) / ys.length : 0);
    }
    extIds.sort((a, b) => targetY.get(a)! - targetY.get(b)!);
    let cursor = -Infinity;
    for (const id of extIds) {
      const top = Math.max(targetY.get(id)! - SIZE.external.h / 2, cursor);
      cursor = top + SIZE.external.h + 24;
      rects.set(id, { x: -(SIZE.external.w + 170), y: top, ...SIZE.external });
      nodes.push({ id, type: "external", position: { x: -(SIZE.external.w + 170), y: top }, data: { kind: "external", label: model.externals.get(id)?.label ?? id, key: model.externals.get(id)?.key } });
    }
    // Les parents doivent précéder leurs enfants.
    const order = (n: Node) => (n.type === "zone" ? 0 : n.type === "stackGroup" ? 1 : n.parentId && n.type === "container" ? 3 : 2);
    nodes.sort((a, b) => order(a) - order(b));
  }

  const edges: Edge[] = [...aggs.values()].map((e, i) => {
    const color = VIA_COLOR[e.via];
    const a = rects.get(e.source), b = rects.get(e.target);
    const h = a && b ? pickHandles(a, b) : { s: "s-r", t: "t-l" };
    const uncertain = e.flows.every((f) => f.flow.a_confirmer);
    const all = [...e.ports];
    const label = all.length > 3 ? `${all.slice(0, 3).join(", ")} +${all.length - 3}` : all.join(", ");
    const marker = { type: "arrowclosed" as const, color, width: 16, height: 16 };
    return {
      id: `e${i}:${e.source}>${e.target}:${e.via}`, source: e.source, target: e.target, sourceHandle: h.s, targetHandle: h.t,
      type: "smoothstep", animated: e.via === "tailnet",
      markerEnd: marker, markerStart: e.fwd && e.back ? marker : undefined,
      label: label || undefined,
      labelStyle: { fontSize: 10, fontWeight: 600, fill: "#fff" },
      labelBgStyle: { fill: color, fillOpacity: 1 }, labelBgPadding: [5, 2] as [number, number], labelBgBorderRadius: 9,
      style: { stroke: color, strokeWidth: e.via === "local" ? 1.4 : 2, strokeDasharray: uncertain ? "6 4" : undefined },
      data: { flows: e.flows, via: e.via, uncertain, role: e.role } satisfies EdgeData,
    };
  });
  for (const n of nodes) {
    const r = rects.get(n.id);
    // Dimensions connues d'avance : les nœuds s'affichent sans attendre la mesure du DOM.
    if (r) { n.width = r.w; n.height = r.h; n.style = { width: r.w, height: r.h, ...n.style }; }
  }
  return { nodes, edges, rects };
}
