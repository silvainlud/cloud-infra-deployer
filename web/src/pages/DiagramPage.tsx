import { useTheme } from "../theme";
import { Background, Controls, type Edge, MiniMap, type Node, ReactFlow, ReactFlowProvider, useReactFlow, useViewport } from "@xyflow/react";
import { Database, Globe, HardDrive, KeyRound, Network, Plug, RefreshCw, ScrollText, Search, ShieldCheck, TriangleAlert } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import DetailPanel, { type Selection } from "../diagram/DetailPanel";
import { buildLayout, type EdgeData } from "../diagram/layout";
import { buildModel, type Level, type Model, VIA_COLOR, VIA_LABEL } from "../diagram/model";
import { domainsOf } from "../diagram/status";
import { portSlots, portsOf, type Port } from "../diagram/ports";
import { edgeTypes } from "../diagram/FlowEdge";
import { nodeTypes, StateDot } from "../diagram/nodes";
import { indexStatus, STATE_STYLE } from "../diagram/status";
import { NodeIcon } from "../diagram/icons";
import { useAsync } from "../hooks";
import type { DiagramView, Via } from "../types";

const LEVELS: { id: Level; label: string; hint: string }[] = [
  { id: "servers", label: "Serveurs", hint: "Flux agrégés entre serveurs" },
  { id: "stacks", label: "Stacks", hint: "Une carte par stack ; double-clic pour déplier" },
  { id: "containers", label: "Conteneurs", hint: "Tous les conteneurs et leurs flux" },
];
const REFRESH_MS = 30_000;

interface Hit { id: string; title: string; sub: string; kind: "stack" | "container" | "external" }

function searchHits(model: Model, q: string): Hit[] {
  const n = q.trim().toLowerCase();
  if (!n) return [];
  const hits: Hit[] = [];
  for (const s of model.stacks.values()) if (s.id.toLowerCase().includes(n)) hits.push({ id: s.id, title: s.name, sub: `stack · ${s.server}`, kind: "stack" });
  for (const c of model.containers.values()) if (c.id.toLowerCase().includes(n)) hits.push({ id: c.id, title: c.name, sub: `conteneur · ${c.stack}`, kind: "container" });
  for (const e of model.externals.values()) if (e.label.toLowerCase().includes(n) || e.key.includes(n)) hits.push({ id: e.id, title: e.label, sub: "extérieur", kind: "external" });
  // Les noms qui commencent par la saisie passent devant.
  hits.sort((a, b) => Number(b.title.toLowerCase().startsWith(n)) - Number(a.title.toLowerCase().startsWith(n)));
  return hits.slice(0, 8);
}

/** Nœuds et arêtes à garder en évidence quand on sélectionne un nœud ou un lien. */
function activeSet(nodes: Node[], edges: Edge[], sel: Selection) {
  if (!sel) return null;
  if (sel.type === "port") {
    const pid = `port:${sel.stack}:${sel.key}`;
    const es = edges.filter((e) => e.source === pid || e.target === pid);
    const ids = new Set<string>([pid, sel.stack, `overlay:${sel.stack}`]);
    for (const e of es) { ids.add(e.source); ids.add(e.target); const pa = nodes.find((n) => n.id === e.source || n.id === e.target)?.parentId; if (pa) ids.add(pa); }
    return { nodes: ids, edges: new Set(es.map((e) => e.id)) };
  }
  const parent = new Map(nodes.map((n) => [n.id, n.parentId ?? (n.type === "port" ? (n.data as unknown as { owner: string }).owner : undefined)]));
  const incident = (e: Edge, id: string) => [e.source, e.target].some((x) => x === id || parent.get(x) === id || parent.get(x) === `overlay:${id}`);
  let base = sel.type === "node" ? edges.filter((e) => incident(e, sel.id)) : edges.filter((e) => e.id === sel.id);
  // Un flux qui passe par Traefik reste lisible de bout en bout : on garde aussi l'autre tronçon.
  const flows = new Set(base.flatMap((e) => (e.data as EdgeData).flows));
  base = edges.filter((e) => base.includes(e) || (e.data as EdgeData).flows.some((f) => flows.has(f)));
  const ids = new Set<string>(sel.type === "node" ? [sel.id] : []);
  for (const e of base) for (const x of [e.source, e.target]) { ids.add(x); const p = parent.get(x); if (p) ids.add(p); }
  if (sel.type === "node") { ids.add(`overlay:${sel.id}`); for (const n of nodes) if (n.type === "port" && (n.data as unknown as { owner: string }).owner === sel.id) ids.add(n.id); }
  const sp = sel.type === "node" ? parent.get(sel.id) : undefined;
  if (sp) ids.add(sp);
  return { nodes: ids, edges: new Set(base.map((e) => e.id)) };
}

function DiagramCanvas({ view, onRefresh }: { view: DiagramView; onRefresh: () => void }) {
  const model = useMemo(() => buildModel(view), [view]);
  const theme = useTheme();
  const [level, setLevel] = useState<Level>("stacks");
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [hiddenVia, setHiddenVia] = useState<Set<Via>>(new Set());
  const [proxyAll, setProxyAll] = useState(false);
  const [selection, setSelection] = useState<Selection>(null);
  const [query, setQuery] = useState("");
  const [pending, setPending] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const rf = useReactFlow();
  const { zoom } = useViewport();
  // Niveau de détail selon le zoom, avec hystérésis pour ne pas clignoter autour des seuils.
  const [lod, setLod] = useState<"far" | "mid" | "near">("mid");
  useEffect(() => {
    setLod((cur) => {
      if (cur === "near") return zoom < 0.85 ? "mid" : cur;
      if (cur === "far") return zoom > 0.46 ? "mid" : cur;
      return zoom >= 1.0 ? "near" : zoom < 0.36 ? "far" : cur;
    });
  }, [zoom]);
  const [animating, setAnimating] = useState(false);

  const status = useAsync(api.diagramStatus, [], () => REFRESH_MS);
  // Sauvegardes : source facultative ; si l'API est absente ou en erreur, les ports de sauvegarde n'apparaissent simplement pas.
  const backupsRes = useAsync(api.backups, [], () => 60_000);
  const backups = backupsRes.error ? undefined : backupsRes.data;
  const [hideSvc, setHideSvc] = useState(false);
  const [hoverPort, setHoverPort] = useState<Port | null>(null);
  const statusIndex = useMemo(() => indexStatus(status.error ? undefined : status.data), [status.data, status.error]);
  const coolifyAvailable = !status.error && !!status.data && Object.keys(status.data.unreachable).length === 0;

  const toggleStack = useCallback((id: string, focus = true) => {
    const opening = !expanded.has(id);
    setExpanded((e) => { const n = new Set(e); if (!n.delete(id)) n.add(id); return n; });
    // Une stack dépliée le reste au dézoom ; on zoome dessus en douceur pour montrer son détail.
    if (opening && focus) setPending(id);
  }, [expanded]);

  const bundle = useMemo(() => new URLSearchParams(window.location.search).get("fusion") !== "0", []);
  const layout = useMemo(() => buildLayout(model, { level, expanded, hiddenVia, proxyAll, bundle, hideSvc }), [model, level, expanded, hiddenVia, proxyAll, bundle, hideSvc]);
  const [hoverEdge, setHoverEdge] = useState<string | null>(null);
  const hits = useMemo(() => searchHits(model, query), [model, query]);
  const active = useMemo(() => activeSet(layout.nodes, layout.edges, selection), [layout, selection]);

  const matched = useMemo(() => {
    const out = new Set<string>();
    if (!query.trim()) return out;
    const ids = new Set(layout.nodes.map((n) => n.id));
    for (const h of searchHits(model, query)) {
      const c = model.containers.get(h.id);
      out.add(ids.has(h.id) ? h.id : c ? c.stack : h.id);
    }
    return out;
  }, [layout, model, query]);

  // Ports complets (infobulles, état des sauvegardes) : la mise en page ne connaît que les ports qui portent des liens.
  const fullPorts = useMemo(() => {
    const m = new Map<string, Port[]>();
    if (level === "servers") return m;
    for (const s of model.stacks.values()) m.set(s.id, portsOf(model, s.id, { backups, status: statusIndex.get(s.id), hideSvc }));
    return m;
  }, [model, level, backups, statusIndex, hideSvc]);
  const onPort = useCallback((id: string, p: Port | null, click?: boolean) => {
    if (click && p) { setSelection({ type: "port", stack: id, key: p.key }); setOverview(false); return; }
    setHoverPort(p);
  }, []);

  const nodes = useMemo(() => {
    const base = layout.nodes.map((n) => {
      const stackId = n.type === "stack" || n.type === "stackGroup" ? (n.data as unknown as { stack: { id: string } }).stack.id : undefined;
      const owner = n.type === "port" ? (n.data as unknown as { owner: string }).owner : undefined;
      return {
        ...n,
        data: {
          ...n.data,
          dim: !!active && n.type !== "zone" && !active.nodes.has(n.id),
          picked: (selection?.type === "port" && n.id === `port:${selection.stack}:${selection.key}`) || selection?.type === "node" && (selection.id === n.id || (n.type === "stackGroup" && selection.id === stackId)),
          match: matched.has(n.id),
          onToggle: toggleStack, onPort,
          ...(owner ? { port: fullPorts.get(owner)?.find((p) => p.key === (n.data as unknown as { portKey: string }).portKey) } : {}),
          state: n.type === "stack" || n.type === "stackGroup" ? statusIndex.get(stackId!)?.state : undefined,
          domains: n.type === "stack" ? domainsOf(statusIndex.get(stackId!)).map((x) => x.host + (x.port ? `:${x.port}` : "")) : undefined,
        },
      };
    });
    // Ports de sauvegarde : décor sans lien, ajouté après la mise en page (l'API des sauvegardes arrive plus tard).
    for (const [sid, list] of fullPorts) {
      const frame = layout.frames.get(sid);
      if (!frame || !list.some((p) => p.kind === "backup")) continue;
      const slots = portSlots(frame, list), open = layout.overlays.get(sid) === frame;
      for (const p of list.filter((x) => x.kind === "backup")) {
        const r = slots.get(p.key)!;
        base.push({ id: `port:${sid}:${p.key}`, type: "port", position: { x: r.x, y: r.y }, zIndex: open ? 1500 : 60, width: r.w, height: r.h, style: { width: r.w, height: r.h },
          data: { kind: "port", owner: sid, portKey: p.key, port: p, onPort, dim: !!active && !active.nodes.has(sid) && !active.nodes.has(`overlay:${sid}`) } } as unknown as (typeof base)[number]);
      }
    }
    return base;
  }, [layout, active, selection, matched, statusIndex, toggleStack, fullPorts, onPort]);

  const edges = useMemo(() => layout.edges.map((e) => {
    const hover = hoverEdge === e.id;
    const portFlows = hoverPort?.flows.length ? new Set(hoverPort.flows.map((f) => f.index)) : null;
    const byPort = portFlows ? (e.data as EdgeData).flows.some((f) => portFlows.has(f.index)) : false;
    const on = portFlows ? byPort : active ? active.edges.has(e.id) : !hoverEdge || hover;
    const strong = portFlows ? byPort : (!!active && on) || hover;
    return {
      ...e, className: strong ? "active" : undefined, zIndex: Math.max(e.zIndex ?? 0, strong ? 10 : 0),
      style: { ...e.style, opacity: on ? 1 : active ? 0.08 : 0.22, strokeWidth: strong ? Number(e.style?.strokeWidth ?? 2) + 0.8 : e.style?.strokeWidth },
      labelStyle: { ...e.labelStyle, opacity: on ? 1 : 0 }, labelBgStyle: { ...e.labelBgStyle, opacity: on ? 1 : 0 },
      // Route complète (tronc + branche) pour un lien mis en avant : il redessine le tronc que d'autres liens dessinent d'ordinaire.
      data: { ...e.data, full: strong, dim: !on },
    };
  }), [layout, active, hoverEdge, hoverPort]);

  const toggleVia = useCallback((v: Via) => setHiddenVia((h) => { const n = new Set(h); if (!n.delete(v)) n.add(v); return n; }), []);
  // Les changements de mise en page sont animés (glissement des nœuds, refonte des liens).
  const firstRender = useRef(true);
  useEffect(() => {
    if (firstRender.current) { firstRender.current = false; return; }
    setAnimating(true);
    const t = setTimeout(() => setAnimating(false), 620);
    return () => clearTimeout(t);
  }, [expanded, hiddenVia, proxyAll, level]);

  const focusParam = useRef<string | null>(new URLSearchParams(window.location.search).get("focus"));
  const focusNode = useCallback((id: string) => {
    const c = model.containers.get(id);
    if (level === "servers") setLevel("stacks");
    if (c && level !== "containers") setExpanded((e) => new Set(e).add(c.stack));
    setSelection({ type: "node", id });
    setPending(id);
    setQuery("");
  }, [model, level]);
  // Lien depuis une autre page (/diagramme?focus=<stack>) : sélectionne et cadre la stack une fois le modèle prêt.
  useEffect(() => {
    const f = focusParam.current;
    if (f && model.stacks.has(f)) { focusParam.current = null; focusNode(f); }
  }, [model, focusNode]);

  // Changement de niveau : on recadre sur l'ensemble une fois la nouvelle mise en page posée.
  useEffect(() => {
    const t = setTimeout(() => rf.fitView({ padding: 0.08, duration: 300 }), 150);
    return () => clearTimeout(t);
  }, [level, rf]);

  // Cadre la cible dans la partie visible (le panneau de détail recouvre la droite) une fois la nouvelle mise en page posée.
  const wrapRef = useRef<HTMLDivElement>(null);
  const prevViewport = useRef<{ x: number; y: number; zoom: number } | null>(null);
  const hasPanel = useRef(false);
  hasPanel.current = !!selection;
  useEffect(() => {
    if (!pending) return;
    const r = layout.overlays.get(pending) ?? layout.rects.get(pending);
    const box = wrapRef.current;
    if (!r || !box) return;
    const t = setTimeout(() => {
      if (model.containers.has(pending)) {
        // Conteneur : pas de zoom brutal, léger recentrage seulement s'il est hors du champ visible.
        const vp = rf.getViewport(), pw = Math.min(408, box.clientWidth * 0.9), aw = box.clientWidth - pw, ah = box.clientHeight;
        const m = 40 / vp.zoom;
        const x0 = -vp.x / vp.zoom, y0 = -vp.y / vp.zoom, x1 = x0 + aw / vp.zoom, y1 = y0 + ah / vp.zoom;
        const inside = r.x > x0 + m && r.x + r.w < x1 - m && r.y > y0 + m && r.y + r.h < y1 - m;
        if (!inside) {
          if (!prevViewport.current) prevViewport.current = vp;
          const z = Math.max(vp.zoom, 0.6);
          rf.setViewport({ x: aw / 2 - (r.x + r.w / 2) * z, y: ah / 2 - (r.y + r.h / 2) * z, zoom: z }, { duration: 600 });
        }
        setPending(null);
        return;
      }
      const panel = hasPanel.current ? Math.min(408, box.clientWidth * 0.9) : 0;
      const availW = box.clientWidth - panel, availH = box.clientHeight;
      const pad = model.stacks.has(pending) ? 1.5 : 3;
      const zoom = Math.min(1.15, availW / (r.w * pad), availH / (r.h * pad));
      if (!prevViewport.current) prevViewport.current = rf.getViewport();
      rf.setViewport({ x: availW / 2 - (r.x + r.w / 2) * zoom, y: availH / 2 - (r.y + r.h / 2) * zoom, zoom }, { duration: 750 });
      setPending(null);
    }, 60);
    return () => clearTimeout(t);
  }, [pending, layout, rf, model]);

  /** Désélection : la vue revient en douceur au cadrage d'avant le zoom sur la sélection. */
  const [overview, setOverview] = useState(false);
  const selectionRef = useRef<Selection>(null);
  selectionRef.current = selection;
  const clearSelection = useCallback(() => {
    setSelection(null);
    setPending(null);
    setExpanded((e) => (e.size ? new Set() : e));
    const prev = prevViewport.current;
    prevViewport.current = null;
    if (prev) rf.setViewport(prev, { duration: 700 });
  }, [rf]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = (e.target as HTMLElement)?.tagName === "INPUT";
      if (e.key === "/" && !typing) { e.preventDefault(); searchRef.current?.focus(); }
      if (e.key === "Escape") {
        // Conteneur → sa stack → vue d'ensemble → rien.
        const sel = selectionRef.current;
        const c = sel?.type === "node" ? model.containers.get(sel.id) : undefined;
        if (sel?.type === "port") setSelection({ type: "node", id: sel.stack });
        else if (c) setSelection({ type: "node", id: c.stack });
        else if (sel) { clearSelection(); setOverview(true); }
        else setOverview(false);
        setQuery(""); (document.activeElement as HTMLElement | null)?.blur();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [clearSelection, model]);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
        <h1 className="text-2xl font-semibold">Diagramme réseau</h1>
        <div className="join" role="group" aria-label="Niveau de détail">
          {LEVELS.map((l) => (
            <button key={l.id} title={l.hint} className={`btn btn-sm join-item ${level === l.id ? "btn-primary" : ""}`} onClick={() => { prevViewport.current = null; setLevel(l.id); setSelection(null); }}>{l.label}</button>
          ))}
        </div>
        <div className="relative">
          <label className="input input-sm input-bordered flex items-center gap-2 w-64">
            <Search size={14} className="opacity-60" />
            <input ref={searchRef} placeholder="Rechercher ( / )" value={query} onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => { if (e.key === "Enter" && hits[0]) focusNode(hits[0].id); }} />
          </label>
          {hits.length > 0 && (
            <ul className="absolute z-30 mt-1 w-80 menu menu-sm bg-base-100 border border-base-300 rounded-box shadow-lg p-1">
              {hits.map((h) => (
                <li key={h.id}><button onClick={() => focusNode(h.id)}><NodeIcon name={h.title} kind={h.kind === "stack" ? "stack" : h.kind} size={16} /><span className="font-medium">{h.title}</span><span className="text-xs text-base-content/50 ml-auto">{h.sub}</span></button></li>
              ))}
            </ul>
          )}
        </div>
        <label className="label cursor-pointer gap-2 text-sm" title="Montre le passage par Traefik de tous les flux publics, y compris ceux entre stacks">
          <input type="checkbox" className="toggle toggle-sm" checked={proxyAll} onChange={() => setProxyAll((v) => !v)} />Tout via Traefik
        </label>
        {expanded.size > 0 && level === "stacks" && (
          <button className="btn btn-sm btn-ghost" onClick={() => setExpanded(new Set())}>Tout replier ({expanded.size})</button>
        )}
        <StatusLine status={status} unavailable={!coolifyAvailable} onRefresh={() => { status.reload(); onRefresh(); }} />
      </div>
      <div className="relative">
        <div ref={wrapRef} className={`h-[calc(100vh-11rem)] min-h-[480px] bg-base-100 border border-base-300 rounded-box overflow-hidden ${zoom < 0.7 ? "diagram-lowzoom" : ""} lod-${lod} ${animating ? "diagram-animating" : ""}`} data-testid="diagram">
          <ReactFlow
            className={theme.effective === "dark" ? "dark" : "light"}
            nodes={nodes} edges={edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes} fitView fitViewOptions={{ padding: 0.08 }} minZoom={0.05} maxZoom={2}
            nodesConnectable={false} nodesDraggable={false} elementsSelectable={false} zoomOnDoubleClick={false}
            onNodeClick={(ev, n) => {
              if (n.type === "zone") return;
              setSelection({ type: "node", id: n.type === "stackGroup" ? (n.data as unknown as { stack: { id: string } }).stack.id : n.id });
              // Double-clic (détail du clic = 2) : déplie / replie la stack, ou descend d'un niveau depuis un serveur.
              if (ev.detail !== 2) return;
              if (level === "servers" && n.type === "server") setLevel("stacks");
              else if (level === "stacks" && (n.type === "stack" || n.type === "stackGroup")) toggleStack((n.data as unknown as { stack: { id: string } }).stack.id);
              else if (level === "stacks" && n.type === "container") toggleStack(n.parentId!.replace(/^overlay:/, ""), false);
            }}
            onEdgeClick={(_, e) => { const ep = (id: string) => (id.startsWith("port:") ? id.split(":")[1] : id); setSelection({ type: "edge", id: e.id, flows: (e.data as unknown as EdgeData).flows, title: `${ep(e.source)} ↔ ${ep(e.target)}`, source: ep(e.source), target: ep(e.target) }); }}
            onPaneClick={clearSelection}
            onEdgeMouseEnter={(_, e) => setHoverEdge(e.id)} onEdgeMouseLeave={() => setHoverEdge(null)}
          >
            <Background /><Controls showInteractive={false} /><MiniMap pannable zoomable nodeStrokeWidth={3} nodeColor={(n) => (n.type === "zone" ? "transparent" : n.type === "external" ? "#a78bfa" : n.type === "traefik" ? "#f59e0b" : "#64748b")} maskColor={theme.effective === "dark" ? "rgba(2,6,23,0.55)" : "rgba(100,116,139,0.15)"} style={{ background: "var(--color-base-100)" }} />
            <Legend hiddenVia={hiddenVia} onToggle={toggleVia} hideSvc={hideSvc} onHideSvc={() => setHideSvc((v) => !v)} hasBackups={!!backups} />
          </ReactFlow>
        </div>
        {selection || overview ? (
          <aside className="absolute top-3 right-3 bottom-3 w-[24rem] max-w-[90%] z-20 bg-base-100 border border-base-300 rounded-box shadow-xl overflow-y-auto" aria-label="Détail">
            <DetailPanel model={model} selection={selection} status={statusIndex} backups={backups} coolifyAvailable={coolifyAvailable} onPick={focusNode} onClose={() => { setOverview(false); clearSelection(); }} />
          </aside>
        ) : (
          <div className="absolute bottom-3 left-1/2 -translate-x-1/2 z-10 flex items-center gap-2 text-xs text-base-content/70 bg-base-100/90 border border-base-300 rounded-full pl-4 pr-1.5 py-1 shadow">
            <span className="pointer-events-none">Cliquez un élément pour voir ses flux · double-clic sur une stack pour la déplier · <kbd className="kbd kbd-xs">/</kbd> pour chercher</span>
            <button className="btn btn-xs btn-primary btn-soft rounded-full" onClick={() => setOverview(true)}>Vue d'ensemble</button>
          </div>
        )}
      </div>
    </div>
  );
}

function StatusLine({ status, unavailable, onRefresh }: { status: ReturnType<typeof useAsync<import("../types").DiagramStatus>>; unavailable: boolean; onRefresh: () => void }) {
  const at = status.data?.generated_at;
  return (
    <div className="flex items-center gap-2 text-xs text-base-content/60 ml-auto">
      {unavailable ? <span className="badge badge-warning badge-soft">Coolify injoignable : état inconnu</span> : at && <span>Coolify · {new Date(at).toLocaleTimeString("fr-FR")}</span>}
      <button className="btn btn-ghost btn-xs btn-square" onClick={onRefresh} aria-label="Actualiser"><RefreshCw size={14} /></button>
    </div>
  );
}

import { Panel } from "@xyflow/react";
function Legend({ hiddenVia, onToggle, hideSvc, onHideSvc, hasBackups }: { hiddenVia: Set<Via>; onToggle: (v: Via) => void; hideSvc: boolean; onHideSvc: () => void; hasBackups: boolean }) {
  // Repliée par défaut : elle ne recouvre pas le diagramme tant qu'on ne la demande pas.
  const [open, setOpen] = useState(false);
  if (!open) {
    return (
      <Panel position="bottom-left" className="!ml-16 !mb-3">
        <button className="btn btn-sm bg-base-100 shadow" onClick={() => setOpen(true)}>Légende &amp; filtres</button>
      </Panel>
    );
  }
  return (
    <Panel position="bottom-left" className="!ml-16 !mb-3">
      <div className="bg-base-100/95 border border-base-300 rounded-lg shadow p-2.5 text-xs space-y-1">
        <button className="btn btn-ghost btn-xs float-right" onClick={() => setOpen(false)} aria-label="Fermer la légende">✕</button>
        {(Object.keys(VIA_COLOR) as Via[]).map((v) => (
          <label key={v} className="flex items-center gap-2 cursor-pointer">
            <input type="checkbox" className="checkbox checkbox-xs" checked={!hiddenVia.has(v)} onChange={() => onToggle(v)} />
            <span className="inline-block w-6 h-0.5" style={{ background: VIA_COLOR[v] }} />{VIA_LABEL[v]}
          </label>
        ))}
        <div className="border-t border-base-300 pt-1.5 mt-1.5 space-y-1 text-base-content/80">
          <div className="flex items-center gap-2"><svg width="24" height="4"><line x1="0" y1="2" x2="24" y2="2" stroke="#64748b" strokeWidth="2" strokeDasharray="5 3" /></svg>à confirmer</div>
          <div className="text-base-content/65">sens : les points glissent de la source vers la cible (plus lents si à confirmer)</div>
          <div className="flex items-center gap-2"><span className="badge badge-xs text-white border-0 bg-warning">443</span>port du flux (au survol / zoom)</div>
          <div className="font-semibold pt-0.5">Ports sur le bord des cartes</div>
          <div className="text-base-content/65">gauche : entrées · droite : sorties · bas : services</div>
          <div className="flex items-center gap-2 flex-wrap">
            <span className="flex items-center gap-1"><Globe size={12} className="text-warning" />HTTP</span>
            <span className="flex items-center gap-1"><Network size={12} className="text-success" />tailnet</span>
            <span className="flex items-center gap-1"><Plug size={12} />local</span>
          </div>
          <label className="flex items-center gap-2 cursor-pointer" title="Afficher ou masquer VPN, SSO, logs et sauvegarde sur le bord bas des cartes">
            <input type="checkbox" className="checkbox checkbox-xs" checked={!hideSvc} onChange={onHideSvc} />Services transverses
          </label>
          <div className="pl-5 space-y-0.5 text-base-content/75">
            <div className="flex items-center gap-1.5"><ShieldCheck size={12} className="text-success" />VPN (Headscale / Tailscale)</div>
            <div className="flex items-center gap-1.5"><KeyRound size={12} className="text-info" />SSO Keycloak</div>
            <div className="flex items-center gap-1.5"><ScrollText size={12} />Logs (Dozzle)</div>
            <div className="flex items-center gap-1.5"><Database size={12} /><HardDrive size={12} />Sauvegarde Databasus / Zerobyte{!hasBackups && " (source indisponible)"}</div>
            <div className="flex items-center gap-2 pl-1"><span className="w-2.5 h-2.5 rounded-full border-2 border-success" />à l'heure<span className="w-2.5 h-2.5 rounded-full border-2 border-warning" />en retard<span className="w-2.5 h-2.5 rounded-full border-2 border-error" />en échec<span className="w-2.5 h-2.5 rounded-full border-2 border-base-content/40" />inconnu</div>
          </div>
          <div className="flex items-center gap-2"><Database size={13} className="text-info" />base avec stockage · <Database size={13} className="text-info opacity-50" />sans stockage</div>
          <div className="flex items-center gap-2"><Globe size={13} className="text-warning" />exposée publiquement</div>
          <div className="flex items-center gap-2"><TriangleAlert size={13} className="text-warning" />constat de cohérence</div>
          <div className="flex items-center gap-3">
            {(["running", "degraded", "stopped", "unknown"] as const).map((st) => <span key={st} className="flex items-center gap-1"><StateDot state={st} />{STATE_STYLE[st].label}</span>)}
          </div>
        </div>
      </div>
    </Panel>
  );
}

export default function DiagramPage() {
  const view = useAsync(api.diagram, []);
  if (view.error && !view.data) return <div role="alert" className="alert alert-error">{view.error.message}</div>;
  if (!view.data) return <span className="loading loading-spinner" />;
  return <ReactFlowProvider><DiagramCanvas view={view.data} onRefresh={view.reload} /></ReactFlowProvider>;
}
