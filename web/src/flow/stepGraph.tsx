import { Handle, type Edge, type Node, type NodeProps, Position } from "@xyflow/react";
import { CircleAlert, CircleCheck, Loader2, TriangleAlert } from "lucide-react";
import { layoutDag } from "./layout";
import type { LiveStatus, StepView } from "./liveSteps";
import type { RunSummary } from "../types";

export const STEP_TONE: Record<LiveStatus, { label: string; border: string; text: string; bg: string; stroke: string }> = {
  ok: { label: "réussi", border: "border-success/60", text: "text-success", bg: "bg-success/10", stroke: "var(--color-success)" },
  warning: { label: "avertissement", border: "border-warning", text: "text-warning", bg: "bg-warning/10", stroke: "var(--color-warning)" },
  failed: { label: "échec", border: "border-error", text: "text-error", bg: "bg-error/10", stroke: "var(--color-error)" },
  running: { label: "en cours", border: "border-info", text: "text-info", bg: "bg-info/10", stroke: "var(--color-info)" },
};
export function StatusIcon({ s, size = 16 }: { s: LiveStatus; size?: number }) {
  if (s === "running") return <Loader2 size={size} className="animate-spin text-info" aria-label="en cours" />;
  const I = s === "ok" ? CircleCheck : s === "warning" ? TriangleAlert : CircleAlert;
  return <I size={size} className={STEP_TONE[s].text} aria-label={STEP_TONE[s].label} />;
}

export interface StepNodeData extends Record<string, unknown> { step: StepView; index: number; picked: boolean }
const W = 232, H = 76, GROUP_HEAD = 34, GROUP_PAD = 14;

function StepNode({ data }: NodeProps) {
  const { step: s, picked } = data as StepNodeData;
  const t = STEP_TONE[s.status];
  const label = s.name.includes(" · ") ? s.name.split(" · ")[0] : s.name;
  return (
    <div data-testid="noeud-etape" data-status={s.status} className={`h-full w-full rounded-lg border-2 px-3 py-2 shadow-sm bg-base-100 ${t.border} ${s.status === "running" ? "ui-etape-vive" : ""} ${picked ? "ring-2 ring-primary" : ""}`}>
      <Handle type="target" position={Position.Top} style={{ opacity: 0 }} isConnectable={false} />
      <Handle type="source" position={Position.Bottom} style={{ opacity: 0 }} isConnectable={false} />
      <div className="flex items-center gap-2"><StatusIcon s={s.status} /><span className="font-medium text-sm truncate" title={s.name}>{label}</span></div>
      <div className="mt-1 text-xs text-base-content/60 flex gap-2">
        <span className="tabular-nums">{fmtMs(s.duration_ms)}</span>{s.items ? <span>{s.items} élément(s)</span> : null}
      </div>
      {s.status !== "ok" && s.status !== "running" && s.detail && <div className={`text-xs truncate ${t.text}`} title={s.detail}>{s.detail}</div>}
    </div>
  );
}

function GroupNode({ data }: NodeProps) {
  const d = data as { label: string; worst: LiveStatus };
  return (
    <div className={`h-full w-full rounded-xl border border-dashed bg-base-200/40 ${STEP_TONE[d.worst].border}`}>
      <Handle type="target" position={Position.Top} style={{ opacity: 0 }} isConnectable={false} />
      <Handle type="source" position={Position.Bottom} style={{ opacity: 0 }} isConnectable={false} />
      <div className="px-3 pt-1.5 text-xs font-semibold uppercase tracking-wide text-base-content/60">{d.label}</div>
    </div>
  );
}

const KID_H = 52, KID_MAX = 12;
const kidStatus = (s: RunSummary["status"]): LiveStatus => (s === "running" ? "running" : s === "succeeded" ? "ok" : "failed");
/** Identifiant de nœud d'une tâche enfant (`enfant:<id>`) : un clic ouvre la tâche. */
export const KID_PREFIX = "enfant:";

function KidNode({ data }: NodeProps) {
  const c = (data as { child: RunSummary }).child;
  const st = kidStatus(c.status);
  const t = STEP_TONE[st];
  return (
    <div data-testid="noeud-enfant" data-status={st} className={`h-full w-full cursor-pointer rounded-lg border-2 px-3 py-1.5 shadow-sm bg-base-100 ${t.border} ${st === "running" ? "ui-etape-vive" : ""}`}>
      <Handle type="target" position={Position.Top} style={{ opacity: 0 }} isConnectable={false} />
      <div className="flex items-center gap-2"><StatusIcon s={st} size={14} /><span className="font-medium text-xs truncate" title={c.id}>{c.pipeline}</span></div>
      <div className="text-[11px] text-base-content/60 truncate" title={c.summary ?? c.id}>{typeof c.params?.depot === "string" ? c.params.depot : c.summary ?? c.id}</div>
    </div>
  );
}
function MoreNode({ data }: NodeProps) {
  return <div className="h-full w-full rounded-lg border border-dashed border-base-300 grid place-items-center text-xs text-base-content/60"><Handle type="target" position={Position.Top} style={{ opacity: 0 }} isConnectable={false} />{(data as { label: string }).label}</div>;
}
export const stepNodeTypes = { step: StepNode, group: GroupNode, enfant: KidNode, plus: MoreNode };

const worstOf = (l: LiveStatus[]): LiveStatus => (l.includes("failed") ? "failed" : l.includes("running") ? "running" : l.includes("warning") ? "warning" : "ok");
/** Durée courte : « 850 ms » sous la seconde, « 12.4 s » ensuite, « 2 min 05 s » au-delà. */
export const fmtMs = (ms: number): string => (ms < 1000 ? `${Math.round(ms)} ms` : ms < 60000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.floor(ms / 60000)} min ${String(Math.floor((ms % 60000) / 1000)).padStart(2, "0")} s`);
/** Étape d'un sous-flux : « Outil · namespace ». Les autres se suivent. */
export const groupOf = (name: string): string | null => (name.includes(" · ") ? name.split(" · ").slice(1).join(" · ") : null);

/**
 * Graphe des étapes : les étapes se suivent ; celles d'un même namespace (« Healthchecks · ns », « Databasus · ns ») forment un sous-flux
 * et les namespaces sont des branches parallèles entre l'étape qui précède et celle qui suit.
 */
export function buildStepGraph(steps: StepView[], picked: number | null, children: RunSummary[] = []): { nodes: Node[]; edges: Edge[]; height: number } {
  type Col = { kind: "step"; i: number } | { kind: "par"; groups: { ns: string; idx: number[] }[] };
  const cols: Col[] = [];
  steps.forEach((s, i) => {
    const g = groupOf(s.name);
    if (g === null) { cols.push({ kind: "step", i }); return; }
    let last = cols[cols.length - 1];
    if (!last || last.kind !== "par") { last = { kind: "par", groups: [] }; cols.push(last); }
    let grp = last.groups.find((x) => x.ns === g);
    if (!grp) { grp = { ns: g, idx: [] }; last.groups.push(grp); }
    grp.idx.push(i);
  });

  // Mise en page : un « item » dagre par colonne simple ou par groupe, reliés dans l'ordre d'exécution.
  const items: { id: string; w: number; h: number }[] = [];
  const links: [string, string][] = [];
  let prev: string[] = [];
  cols.forEach((c, ci) => {
    if (c.kind === "step") {
      const id = `s${c.i}`; items.push({ id, w: W, h: H });
      prev.forEach((p) => links.push([p, id])); prev = [id];
    } else {
      const ids = c.groups.map((g) => {
        const id = `g${ci}-${g.ns}`; items.push({ id, w: W + GROUP_PAD * 2, h: GROUP_HEAD + g.idx.length * (H + 12) + GROUP_PAD });
        prev.forEach((p) => links.push([p, id])); return id;
      });
      prev = ids;
    }
  });
  // Tâches enfants : un sous-flux après la dernière colonne (les premières seulement, le reste est résumé).
  const shown = children.slice(0, KID_MAX);
  const extra = children.length - shown.length;
  const kidSlots = shown.length + (extra > 0 ? 1 : 0);
  if (kidSlots > 0) {
    items.push({ id: "kids", w: W + GROUP_PAD * 2, h: GROUP_HEAD + kidSlots * (KID_H + 8) + GROUP_PAD });
    prev.forEach((p) => links.push([p, "kids"]));
  }
  const lay = layoutDag(items, links, { nodesep: 28, ranksep: 34, rankdir: "TB" });

  const nodes: Node[] = [];
  const edges: Edge[] = [];
  const edge = (a: string, b: string, st: LiveStatus): Edge => ({ id: `${a}->${b}`, source: a, target: b, type: "smoothstep", style: { stroke: STEP_TONE[st].stroke, strokeWidth: 2 }, animated: false });
  cols.forEach((c, ci) => {
    if (c.kind === "step") {
      const p = lay.pos.get(`s${c.i}`)!;
      nodes.push({ id: `s${c.i}`, type: "step", position: p, width: W, height: H, data: { step: steps[c.i], index: c.i, picked: picked === c.i } satisfies StepNodeData });
    } else {
      for (const g of c.groups) {
        const gid = `g${ci}-${g.ns}`; const p = lay.pos.get(gid)!;
        const gh = GROUP_HEAD + g.idx.length * (H + 12) + GROUP_PAD;
        nodes.push({ id: gid, type: "group", position: p, width: W + GROUP_PAD * 2, height: gh, data: { label: g.ns, worst: worstOf(g.idx.map((i) => steps[i].status)) }, selectable: false, draggable: false });
        g.idx.forEach((i, k) => {
          nodes.push({ id: `s${i}`, type: "step", parentId: gid, extent: "parent", position: { x: GROUP_PAD, y: GROUP_HEAD + k * (H + 12) }, width: W, height: H, data: { step: steps[i], index: i, picked: picked === i } satisfies StepNodeData });
        });
        for (let k = 1; k < g.idx.length; k++) edges.push(edge(`s${g.idx[k - 1]}`, `s${g.idx[k]}`, steps[g.idx[k - 1]].status));
      }
    }
  });
  // Arêtes entre colonnes : de la dernière étape (ou du groupe) à la première de la colonne suivante.
  const firstOf = (c: Col): string[] => (c.kind === "step" ? [`s${c.i}`] : c.groups.map((g) => `g${cols.indexOf(c)}-${g.ns}`));
  const lastOf = (c: Col): { id: string; st: LiveStatus }[] => (c.kind === "step" ? [{ id: `s${c.i}`, st: steps[c.i].status }] : c.groups.map((g) => ({ id: `g${cols.indexOf(c)}-${g.ns}`, st: worstOf(g.idx.map((i) => steps[i].status)) })));
  for (let ci = 1; ci < cols.length; ci++) {
    for (const a of lastOf(cols[ci - 1])) for (const b of firstOf(cols[ci])) edges.push(edge(a.id, b, a.st));
  }
  if (kidSlots > 0) {
    const p = lay.pos.get("kids")!;
    const gh = GROUP_HEAD + kidSlots * (KID_H + 8) + GROUP_PAD;
    const worst = worstOf(children.map((c) => kidStatus(c.status)));
    nodes.push({ id: "kids", type: "group", position: p, width: W + GROUP_PAD * 2, height: gh, data: { label: `Tâches enfants (${children.length})`, worst }, selectable: false, draggable: false });
    shown.forEach((c, k) => nodes.push({ id: `${KID_PREFIX}${c.id}`, type: "enfant", parentId: "kids", extent: "parent", position: { x: GROUP_PAD, y: GROUP_HEAD + k * (KID_H + 8) }, width: W, height: KID_H, data: { child: c } }));
    if (extra > 0) nodes.push({ id: "enfants-plus", type: "plus", parentId: "kids", extent: "parent", position: { x: GROUP_PAD, y: GROUP_HEAD + shown.length * (KID_H + 8) }, width: W, height: KID_H, data: { label: `+ ${extra} autre${extra > 1 ? "s" : ""} (voir la liste)` }, selectable: false });
    const tail = cols.length ? lastOf(cols[cols.length - 1]) : [];
    for (const a of tail) edges.push(edge(a.id, "kids", a.st));
  }
  // Le lien qui mène à l'étape en cours s'anime : on voit où en est la tâche.
  const live = new Set(nodes.filter((n) => (n.type === "step" ? (n.data as StepNodeData).step.status === "running" : (n.data as { worst: LiveStatus }).worst === "running")).map((n) => n.id));
  for (const e of edges) if (live.has(e.target)) e.animated = true;
  return { nodes, edges, height: Math.min(760, Math.max(300, lay.h + 60)) };
}
