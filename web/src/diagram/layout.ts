import dagre from "@dagrejs/dagre";
import type { Edge, Node } from "@xyflow/react";
import type { Via } from "../types";
import { dedupeRuns, labelAnchor, labelAnchorRuns, type Pt, type RouteRequest, routeEdges } from "./route";
import { portKeyOf, portSlots, portsOf } from "./ports";
import { type Endpoint, type Level, type Model, type ResolvedFlow, type StackM, VIA_COLOR } from "./model";

export const SIZE = {
  stack: { w: 220, h: 82 },
  container: { w: 180, h: 44 },
  external: { w: 176, h: 52 },
  host: { w: 176, h: 52 },
  traefik: { w: 176, h: 56 },
  server: { w: 270, h: 132 },
};
const ZONE_PAD = 26, ZONE_HEAD = 54, GROUP_HEAD = 46;
/** Couloirs de l'intérieur d'une stack dépliée : les liens vont des conteneurs aux ports du cadre (côtés pour HTTP/tailnet/local, bas pour les services). */
const GROUP_PADX = 64, GROUP_PADB = 66;

export interface LayoutOpts {
  level: Level; expanded: Set<string>; hiddenVia: Set<Via>;
  /** Fait passer par Traefik tous les flux publics, pas seulement ceux qui entrent depuis l'extérieur. */
  proxyAll?: boolean;
  /** Fusion des liens qui partagent source ou cible (tronc commun, branches). Défaut : oui. */
  bundle?: boolean;
  /** Masque les services transverses (VPN, SSO, logs, sauvegarde) : leurs flux passent alors par les ports génériques. */
  hideSvc?: boolean;
}
export type EdgeRole = "direct" | "proxy-in" | "proxy-out" | "inner";
export interface EdgeData extends Record<string, unknown> { flows: ResolvedFlow[]; via: Via; uncertain: boolean; role: EdgeRole; labelShift?: { dx: number; dy: number }; route?: Pt[]; runs?: Pt[][]; arrowEnd?: boolean; arrowStart?: boolean; labelPos?: Pt; trunk?: { text: string; pos: Pt; n: number } }
export interface Rect { x: number; y: number; w: number; h: number }
export interface Layout { nodes: Node[]; edges: Edge[]; rects: Map<string, Rect>; overlays: Map<string, Rect>; /** Cadre de chaque stack (carte, surcouche ou groupe déplié) : là où se posent ses ports. */ frames: Map<string, Rect> }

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
  /** Niveau « Conteneurs » : tout est déplié dans la mise en page. Sinon, une stack dépliée est une surcouche flottante qui ne déplace rien. */
  const inflow = level === "containers";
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
  type EndMap = (node: string, other: string, rf: ResolvedFlow, dir: "in" | "out") => string;
  /** Agrège les flux en arêtes ; `endMap` remplace une extrémité par le port de bord de sa stack. */
  const collect = (aggs: Map<string, Agg>, usedT: Set<string>, endMap?: EndMap) => {
    const add = (a0: string, b0: string, rf: ResolvedFlow, ports: string[], role: EdgeRole) => {
      if (a0 === b0) return;
      const a = endMap ? endMap(a0, b0, rf, "out") : a0, b = endMap ? endMap(b0, a0, rf, "in") : b0;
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
        usedT.add(rf.to.server);
        add(from, p, rf, ports, "proxy-in");
        add(p, to, rf, rf.internalPorts, "proxy-out");
      } else add(from, to, rf, ports, "direct");
    }
  };
  const aggs = new Map<string, Agg>();
  const usedTraefik = new Set<string>();
  collect(aggs, usedTraefik);

  let overlayRects = new Map<string, Rect>();
  const frames = new Map<string, Rect>();
  const portIds = new Set<string>();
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
    const overlaySize = new Map<string, { w: number; h: number }>();
    const toOverlay: { s: StackM; zid: string; zx: number }[] = [];
    for (const s of model.stacks.values()) {
      if (!isExpanded(s.id)) { stackSize.set(s.id, SIZE.stack); continue; }
      const own = s.containers.map((c) => ({ id: c.id, ...SIZE.container }));
      const pairs = edgePairs.filter(([a, b]) => a.startsWith(`${s.id}/`) && b.startsWith(`${s.id}/`));
      const blk = layoutBlock(own, pairs, { nodesep: 48, ranksep: 90, cols: 2 });
      inner.set(s.id, blk);
      const full = { w: Math.max(blk.w + GROUP_PADX * 2, 260), h: Math.max(blk.h, 30) + GROUP_HEAD + GROUP_PADB };
      overlaySize.set(s.id, full);
      stackSize.set(s.id, inflow ? full : SIZE.stack);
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
      const blk = layoutBlock(items, pairs, { nodesep: 64, ranksep: 110, cols: 4 });
      // Marge supplémentaire côté Traefik (gauche) et hôte (droite) : ils débordent à moitié sur la bordure.
      const padL = ZONE_PAD + (usedTraefik.has(zid) ? SIZE.traefik.w / 2 + 96 : 0);
      const padR = ZONE_PAD + (usedIds.has(`host:${zid}`) ? SIZE.host.w / 2 + 96 : 0);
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
          if (!isExpanded(s.id) || !inflow) {
            const open = isExpanded(s.id);
            nodes.push({ id: s.id, type: "stack", ...base, style: { width: r.w, height: r.h }, data: { kind: "stack", label: s.name, stack: s, open } });
            if (open) toOverlay.push({ s, zid, zx: x0 });
          } else {
            nodes.push({ id: s.id, type: "stackGroup", ...base, style: { width: r.w, height: r.h }, data: { kind: "stack", label: s.name, stack: s, expanded: true } });
            const blk2 = inner.get(s.id)!;
            const abs = rects.get(s.id)!;
            for (const c of s.containers) {
              const cp = blk2.pos.get(c.id)!;
              nodes.push({
                id: c.id, type: "container", parentId: s.id, position: { x: cp.x + GROUP_PADX, y: cp.y + GROUP_HEAD },
                data: { kind: "container", label: c.name, container: c, stack: s },
              });
              rects.set(c.id, { x: abs.x + cp.x + GROUP_PADX, y: abs.y + cp.y + GROUP_HEAD, ...SIZE.container });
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
      const ys = edgePairs.flatMap(([a, b]) => (a === id ? [b] : b === id ? [a] : [])).map((n) => rects.get(ownerOf(n))).filter(Boolean).map((r) => r!.y + r!.h / 2);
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
    // 4. Surcouches : dans l'espace libre le plus proche de la carte, sans rien déplacer ni recouvrir.
    const overlays = new Map<string, Rect>();
    const obstacles = [...rects.entries()].filter(([id]) => !id.startsWith("zone:") && !model.containers.has(id)).map(([, r]) => r);
    const hit = (a: Rect, b: Rect, m: number) => a.x < b.x + b.w + m && a.x + a.w + m > b.x && a.y < b.y + b.h + m && a.y + a.h + m > b.y;
    toOverlay.forEach(({ s, zid, zx }, k) => {
      const size = overlaySize.get(s.id)!, card = rects.get(s.id)!, blk2 = inner.get(s.id)!;
      let best: Rect | null = null, bestD = Infinity;
      for (let dx = -1600; dx <= 1600; dx += 30) for (let dy = -1200; dy <= 1200; dy += 30) {
        const cand = { x: card.x + dx, y: card.y + dy, ...size };
        const d = Math.hypot(cand.x + size.w / 2 - (card.x + card.w / 2), cand.y + size.h / 2 - (card.y + card.h / 2));
        if (d >= bestD || obstacles.some((o) => hit(cand, o, 44))) continue;
        best = cand; bestD = d;
      }
      // Aucune place libre : on ancre sur la carte, en recouvrant (les voisins recouverts sont estompés par la page).
      const abs = best ?? { x: card.x, y: card.y, ...size };
      obstacles.push(abs);
      overlays.set(s.id, abs);
      rects.set(`overlay:${s.id}`, abs);
      nodes.push({
        id: `overlay:${s.id}`, type: "stackGroup", parentId: `zone:${zid}`, position: { x: abs.x - zx, y: abs.y }, zIndex: 1000 + k * 10,
        data: { kind: "stack", label: s.name, stack: s, expanded: true, overlay: true, covering: !best },
      });
      for (const c of s.containers) {
        const cp = blk2.pos.get(c.id)!;
        nodes.push({
          id: c.id, type: "container", parentId: `overlay:${s.id}`, position: { x: cp.x + GROUP_PADX, y: cp.y + GROUP_HEAD }, zIndex: 1001 + k * 10,
          data: { kind: "container", label: c.name, container: c, stack: s },
        });
        rects.set(c.id, { x: abs.x + cp.x + GROUP_PADX, y: abs.y + cp.y + GROUP_HEAD, ...SIZE.container });
      }
    });
    overlayRects = overlays;
    // 5. Ports de bord : un par type de flux réellement utilisé, à cheval sur le cadre de la stack (carte, surcouche ou groupe déplié).
    for (const s of model.stacks.values()) {
      const open = isExpanded(s.id) && !inflow;
      const frame = open ? overlays.get(s.id) : rects.get(s.id);
      if (!frame) continue;
      frames.set(s.id, frame);
      const ps = portsOf(model, s.id, { hideSvc: opts.hideSvc }).filter((p) => p.kind !== "backup");
      for (const [key, r] of portSlots(frame, ps)) {
        const id = `port:${s.id}:${key}`;
        portIds.add(id);
        rects.set(id, r);
        nodes.push({ id, type: "port", position: { x: r.x, y: r.y }, zIndex: open ? 1500 : 60, data: { kind: "port", owner: s.id, portKey: key, port: ps.find((p) => p.key === key) } });
      }
    }
    // Les parents doivent précéder leurs enfants.
    const order = (n: Node) => (n.type === "zone" ? 0 : n.type === "stackGroup" ? 1 : n.type === "container" ? 3 : n.type === "port" ? 4 : 2);
    nodes.sort((a, b) => order(a) - order(b));
  }

  const portInfo = (id: string) => { const m = /^port:([^:]+):(.+)$/.exec(id); return m ? { stack: m[1], key: m[2] } : null; };
  const stackOfNode = (id: string) => model.containers.get(id)?.stack ?? portInfo(id)?.stack;
  const touchesOverlay = (id: string) => !inflow && level !== "servers" && rects.has(`overlay:${stackOfNode(id)}`);
  // Règle des connecteurs : un flux entre l'intérieur d'une stack et l'extérieur passe toujours par le port de bord de son type
  // (conteneur → port, puis port → cible). Les flux entre conteneurs d'une même stack restent internes.
  const ownerNode = (n: string) => model.containers.get(n)?.stack ?? (model.stacks.has(n) ? n : null);
  const innerAggs = new Map<string, Agg>();
  const endMap: EndMap = (n, other, rf, dir) => {
    if (level === "servers") return n;
    const st = ownerNode(n);
    if (!st || ownerNode(other) === st) return n;
    const pid = `port:${st}:${portKeyOf(rf, dir, !!opts.hideSvc)}`;
    if (!portIds.has(pid)) return n;
    if (model.containers.has(n)) {
      const k = `${n}|${pid}|${rf.flow.via}`;
      let e = innerAggs.get(k);
      if (!e) { e = { source: dir === "out" ? n : pid, target: dir === "out" ? pid : n, via: rf.flow.via, flows: [], ports: new Set(), role: "inner", fwd: true, back: false }; innerAggs.set(k, e); }
      if (!e.flows.includes(rf)) e.flows.push(rf);
    }
    return pid;
  };
  const finalAggs = new Map<string, Agg>();
  collect(finalAggs, new Set(), endMap);
  const portHandle = (key: string, end: "s" | "t", inner: boolean) => {
    const kind = key.startsWith("in:") || key === "svc:logs" ? "in" : "out", svc = key.startsWith("svc:");
    if (!inner) return end === "s" ? (svc ? "s-b" : "s-r") : (svc ? "t-b" : "t-l");
    return kind === "out" ? (svc ? "t-t" : "t-l") : (svc ? "s-t" : "s-r");
  };
  // Les liens certains d'abord : ils dessinent le tronc commun (plein), les liens « à confirmer » ne tracent que leurs branches.
  const aggList = [...finalAggs.values(), ...innerAggs.values()].sort((a, b) => Number(a.flows.every((f) => f.flow.a_confirmer)) - Number(b.flows.every((f) => f.flow.a_confirmer)));
  const edges: Edge[] = aggList.map((e, i) => {
    const color = VIA_COLOR[e.via];
    const a = rects.get(e.source), b = rects.get(e.target);
    const h = a && b ? pickHandles(a, b) : { s: "s-r", t: "t-l" };
    const ps = portInfo(e.source), pt = portInfo(e.target), isInner = e.role === "inner";
    if (ps) h.s = portHandle(ps.key, "s", isInner);
    if (pt) h.t = portHandle(pt.key, "t", isInner);
    // Extrémité conteneur d'un lien intérieur : côté tourné vers son port.
    if (isInner && ps) h.t = ps.key === "svc:logs" ? "t-b" : "t-l";
    if (isInner && pt) h.s = pt.key === "svc:sso" ? "s-b" : "s-r";
    const uncertain = e.flows.every((f) => f.flow.a_confirmer);
    const all = [...e.ports];
    const label = all.length > 3 ? `${all.slice(0, 3).join(", ")} +${all.length - 3}` : all.join(", ");
    const marker = { type: "arrowclosed" as const, color, width: 16, height: 16 };
    return {
      id: `e${i}:${e.source}>${e.target}:${e.via}`, source: e.source, target: e.target, sourceHandle: h.s, targetHandle: h.t,
      type: "flow", animated: e.via === "tailnet",
      markerEnd: marker, markerStart: e.fwd && e.back ? marker : undefined,
      label: label || undefined,
      labelStyle: { fontSize: 10, fontWeight: 600, fill: "#fff" },
      labelBgStyle: { fill: color, fillOpacity: 1 }, labelBgPadding: [5, 2] as [number, number], labelBgBorderRadius: 9,
      style: { stroke: color, strokeWidth: e.via === "local" ? 1.4 : 2, strokeDasharray: uncertain ? "6 4" : undefined },
      data: { flows: e.flows, via: e.via, uncertain, role: e.role } satisfies EdgeData,
      ...(touchesOverlay(e.source) || touchesOverlay(e.target) ? { zIndex: 1100, interactionWidth: 0 } : {}),
    };
  });
  // Liens orthogonaux qui contournent les cartes (les nœuds ne sont pas déplaçables : les tracés restent valables).
  const obstacles = [...rects.entries()]
    .filter(([id]) => !id.startsWith("zone:") && !(inflow && model.stacks.has(id) && isExpanded(id)))
    .map(([id, rect]) => ({ id, rect }));
  const requests = edges.flatMap((e) => {
    const a = rects.get(e.source), b = rects.get(e.target);
    if (!a || !b) return [];
    const ignore = new Set<string>();
    for (const id of [e.source, e.target]) { const c = model.containers.get(id); if (c) ignore.add(`overlay:${c.stack}`); }
    // Lien intérieur : il longe l'intérieur de la surcouche jusqu'au port de bord.
    if (e.data && (e.data as EdgeData).role === "inner") for (const id of [e.source, e.target]) { const p = portInfo(id); if (p) ignore.add(`overlay:${p.stack}`); }
    const via = (e.data as EdgeData).via, sh = e.sourceHandle ?? "s-r", th = e.targetHandle ?? "t-l";
    // Liens du même type qui partent d'une même poignée (ou y arrivent) : candidats à la fusion.
    const groups = opts.bundle === false ? [] : [`s:${e.source}|${sh}|${via}`, `t:${e.target}|${th}|${via}`];
    return [{ id: e.id, a, b, sh, th, ignore, groups } as RouteRequest];
  });
  // Plusieurs liens sur un même côté d'une carte : points d'attache répartis, dans l'ordre de leur autre extrémité (moins de croisements).
  const sides = new Map<string, { req: (typeof requests)[number]; end: "s" | "t"; key: number }[]>();
  for (const q of requests) {
    for (const end of ["s", "t"] as const) {
      const me = end === "s" ? q.a : q.b, other = end === "s" ? q.b : q.a, h = end === "s" ? q.sh : q.th;
      const id = end === "s" ? edges.find((e) => e.id === q.id)!.source : edges.find((e) => e.id === q.id)!.target;
      const vertical = h.endsWith("r") || h.endsWith("l");
      const key = vertical ? other.y + other.h / 2 : other.x + other.w / 2;
      const k = `${id}|${h.slice(-1)}`;
      (sides.get(k) ?? sides.set(k, []).get(k)!).push({ req: q, end, key });
      void me;
    }
  }
  for (const list of sides.values()) {
    list.sort((a, b) => a.key - b.key);
    // Fusion : tous les liens d'un même type partent du même point ; seuls les types différents s'écartent.
    const viaOf = (it: (typeof list)[number]) => (edges.find((e) => e.id === it.req.id)!.data as EdgeData).via;
    const slots = opts.bundle === false ? list.map((_, i) => i) : list.map((it) => [...new Set(list.map(viaOf))].indexOf(viaOf(it)));
    const nSlots = opts.bundle === false ? list.length : new Set(slots).size;
    list.forEach((it, i) => {
      const h = it.end === "s" ? it.req.sh : it.req.th, r = it.end === "s" ? it.req.a : it.req.b;
      const span = (h.endsWith("r") || h.endsWith("l") ? r.h : r.w) - 16;
      const step = Math.min(10, nSlots > 1 ? span / (nSlots - 1) : 0);
      const off = (slots[i] - (nSlots - 1) / 2) * step;
      if (it.end === "s") it.req.so = off; else it.req.to = off;
    });
  }
  const routes = routeEdges(requests, obstacles);
  for (const e of edges) if (routes.has(e.id)) (e.data as EdgeData).route = routes.get(e.id);
  const runs = dedupeRuns(edges.filter((e) => routes.has(e.id)).map((e) => ({ id: e.id, pts: routes.get(e.id)!, groups: requests.find((q) => q.id === e.id)?.groups ?? [] })));
  for (const e of edges) if (runs.has(e.id)) (e.data as EdgeData).runs = runs.get(e.id);
  // Pointes de flèche : une seule par point d'arrivée, et seulement si le dernier tronçon dessiné atteint vraiment la cible
  // (sinon la flèche serait au milieu d'un tracé fusionné). Idem au départ pour les liens bidirectionnels.
  const claimed: Pt[] = [];
  const fallbackTargets = new Set<string>();
  const isClaimed = (q: Pt) => claimed.some((c) => Math.abs(c.x - q.x) < 3 && Math.abs(c.y - q.y) < 3);
  const near = (a: Pt, b: Pt) => Math.abs(a.x - b.x) < 0.75 && Math.abs(a.y - b.y) < 0.75;
  for (const e of edges) {
    const d = e.data as EdgeData, route = d.route, rs = d.runs;
    if (!route || !rs?.length) {
      // Sans tracé calculé : une seule flèche par poignée d'arrivée.
      const k = `${e.target}|${e.targetHandle}`;
      d.arrowEnd = !fallbackTargets.has(k); fallbackTargets.add(k); d.arrowStart = true; continue;
    }
    const end = route[route.length - 1], start = route[0], lastRun = rs[rs.length - 1], firstRun = rs[0];
    d.arrowEnd = near(lastRun[lastRun.length - 1], end) && !isClaimed(end);
    if (d.arrowEnd) claimed.push(end);
    d.arrowStart = near(firstRun[0], start) && !isClaimed(start);
    if (d.arrowStart && e.markerStart) claimed.push(start);
  }
  // Tronc d'un faisceau : une pastille unique (« 443 » ou « n services ») sur la première partie commune.
  const bySource = new Map<string, Edge[]>();
  if (opts.bundle !== false) for (const e of edges) { const k = `${e.source}|${e.sourceHandle}|${(e.data as EdgeData).via}`; (bySource.get(k) ?? bySource.set(k, []).get(k)!).push(e); }
  for (const list of bySource.values()) {
    if (list.length < 2) continue;
    const labels = new Set(list.map((e) => String(e.label ?? "")));
    const text = labels.size === 1 && [...labels][0] ? [...labels][0] : `${list.length} services`;
    const primary = list[0], r0 = (primary.data as EdgeData).runs?.[0];
    if (!r0 || r0.length < 2) continue;
    // Plus long segment du premier run du premier lien (le tronc part de la source).
    let bi = 1, bl = 0;
    for (let i = 1; i < r0.length; i++) { const l = Math.abs(r0[i].x - r0[i - 1].x) + Math.abs(r0[i].y - r0[i - 1].y); if (l > bl) { bl = l; bi = i; } }
    (primary.data as EdgeData).trunk = { text, pos: { x: (r0[bi].x + r0[bi - 1].x) / 2, y: (r0[bi].y + r0[bi - 1].y) / 2 }, n: list.length };
    // Les branches ne répètent pas la pastille du tronc.
    for (const e of list) if (String(e.label ?? "") === text) e.label = undefined;
  }
  spreadLabels(edges, rects);
  for (const n of nodes) {
    const r = rects.get(n.id);
    // Dimensions connues d'avance : les nœuds s'affichent sans attendre la mesure du DOM.
    if (r) { n.width = r.w; n.height = r.h; n.style = { width: r.w, height: r.h, ...n.style }; }
  }
  return { nodes, edges, rects, overlays: overlayRects, frames };
}

const handlePoint = (r: Rect, h: string) => (h.endsWith("r") ? { x: r.x + r.w, y: r.y + r.h / 2 } : h.endsWith("l") ? { x: r.x, y: r.y + r.h / 2 } : h.endsWith("t") ? { x: r.x + r.w / 2, y: r.y } : { x: r.x + r.w / 2, y: r.y + r.h });

/** Écarte les pastilles de ports qui se recouvriraient, en les faisant glisser le long de leur lien. */
function spreadLabels(edges: Edge[], rects: Map<string, Rect>) {
  // Les poignées de bord sont des obstacles pour les pastilles.
  const placed: Rect[] = [...rects.entries()].filter(([id]) => id.startsWith("port:")).map(([, r]) => r);
  const place = (cx: number, cy: number, axis: "x" | "y", w: number, h: number) => {
    const free = (x: number, y: number) => !placed.some((p) => x - w / 2 < p.x + p.w + 3 && x + w / 2 + 3 > p.x && y - h / 2 < p.y + p.h + 3 && y + h / 2 + 3 > p.y);
    let pos = { x: cx, y: cy };
    for (const k of [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6, -6]) {
      const cand = axis === "y" ? { x: cx, y: cy + k * 22 } : { x: cx + k * (w + 6), y: cy };
      if (free(cand.x, cand.y)) { pos = cand; break; }
    }
    placed.push({ x: pos.x - w / 2, y: pos.y - h / 2, w, h });
    return pos;
  };
  for (const e of edges) {
    const t = (e.data as EdgeData).trunk;
    if (!t) continue;
    const r0 = (e.data as EdgeData).runs![0];
    const horizontal = r0.some((p, i) => i && Math.abs(p.y - r0[i - 1].y) < 0.5);
    t.pos = place(t.pos.x, t.pos.y, horizontal ? "x" : "y", t.text.length * 6.5 + 14, 18);
  }
  for (const e of edges) {
    if (!e.label) continue;
    const data = e.data as EdgeData;
    const a = rects.get(e.source), b = rects.get(e.target);
    if (!a || !b) continue;
    let cx: number, cy: number, axis: "x" | "y";
    if (data.route) {
      const an = data.runs ? labelAnchorRuns(data.runs) : labelAnchor(data.route);
      cx = an.x; cy = an.y; axis = an.axis;
    } else {
      const s = handlePoint(a, e.sourceHandle ?? "s-r"), t = handlePoint(b, e.targetHandle ?? "t-l");
      cx = (s.x + t.x) / 2; cy = (s.y + t.y) / 2;
      axis = (e.sourceHandle ?? "s-r").endsWith("r") || (e.sourceHandle ?? "").endsWith("l") ? "y" : "x";
    }
    const w = String(e.label).length * 6.5 + 14, h = 18;
    const free = (x: number, y: number) => !placed.some((p) => x - w / 2 < p.x + p.w + 3 && x + w / 2 + 3 > p.x && y - h / 2 < p.y + p.h + 3 && y + h / 2 + 3 > p.y);
    let pos = { x: cx, y: cy };
    for (const k of [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6, -6]) {
      const cand = axis === "y" ? { x: cx, y: cy + k * 22 } : { x: cx + k * (w + 6), y: cy };
      if (free(cand.x, cand.y)) { pos = cand; break; }
    }
    placed.push({ x: pos.x - w / 2, y: pos.y - h / 2, w, h });
    data.labelPos = pos;
    data.labelShift = { dx: pos.x - cx, dy: pos.y - cy };
  }
}
