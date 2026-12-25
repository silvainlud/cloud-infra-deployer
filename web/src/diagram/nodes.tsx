import { Handle, Position, type NodeProps } from "@xyflow/react";
import { ChevronsDownUp, Database, Globe, HardDrive, KeyRound, Network, ShieldCheck, Plug, ScrollText, TriangleAlert } from "lucide-react";
import type { ReactNode } from "react";
import type { ResourceState } from "../types";
import { NodeIcon } from "./icons";
import type { ContainerM, StackM } from "./model";
import type { Port, PortTone } from "./ports";
import { STATE_STYLE } from "./status";

/** Données ajoutées par la page (mise en avant, état Coolify) sans toucher à la mise en page. */
export interface Decor {
  dim?: boolean; picked?: boolean; match?: boolean; state?: ResourceState; domains?: string[];
  /** Poignées typées du bord de la carte, et leurs actions (survol : liens en avant ; clic : section du panneau). */
  ports?: Port[]; hideSvc?: boolean; onPort?: (id: string, p: Port | null, click?: boolean) => void;
}
type D = Decor & { open?: boolean; overlay?: boolean; onToggle?: (id: string) => void; id?: string; kind: string; label: string; key?: string; sub?: string; stack?: StackM; container?: ContainerM; stacks?: number; containers?: number; exposed?: number; index?: number; expanded?: boolean };

const SIDES: [string, Position][] = [["r", Position.Right], ["l", Position.Left], ["t", Position.Top], ["b", Position.Bottom]];
const hidden = { opacity: 0, width: 1, height: 1, minWidth: 1, minHeight: 1, border: 0 };

/** Quatre côtés, source et cible : l'arête choisit celui qui donne le tracé le plus court. */
function Handles() {
  return (
    <>
      {SIDES.map(([k, pos]) => (
        <span key={k}>
          <Handle id={`s-${k}`} type="source" position={pos} style={hidden} isConnectable={false} />
          <Handle id={`t-${k}`} type="target" position={pos} style={hidden} isConnectable={false} />
        </span>
      ))}
    </>
  );
}

export function StateDot({ state, className = "" }: { state: ResourceState | undefined; className?: string }) {
  const s = STATE_STYLE[state ?? "unknown"];
  return <span title={s.label} aria-label={s.label} className={`inline-block w-2.5 h-2.5 rounded-full shrink-0 ${s.dot} ${className}`} />;
}

const TONE: Record<PortTone, string> = {
  ok: "border-success text-success", warn: "border-warning text-warning", bad: "border-error text-error", info: "border-info text-info", muted: "border-base-content/40 text-base-content/60",
};
function PortIcon({ p, size }: { p: Port; size: number }) {
  const I = p.kind === "http" || p.kind === "internet" ? Globe : p.kind === "tailnet" ? Network : p.kind === "local" ? Plug : p.kind === "vpn" ? ShieldCheck : p.kind === "sso" ? KeyRound : p.kind === "logs" ? ScrollText : p.tool === "zerobyte" ? HardDrive : Database;
  return <I size={size} />;
}

/** Poignée en bordure de carte : entrées à gauche, sorties à droite, services transverses sur le bord bas. */
function Chip({ id, p, small, onPort }: { id: string; p: Port; small: boolean; onPort: D["onPort"] }) {
  const sz = small ? "w-[15px] h-[15px]" : "w-[18px] h-[18px]";
  return (
    <button type="button" data-port={p.key} data-port-owner={id} aria-label={`${p.title} (${p.count})`}
      className={`port-chip nodrag nopan relative grid place-items-center rounded-full border-2 bg-base-100 shadow-sm hover:scale-125 transition-transform ${sz} ${TONE[p.tone]}`}
      title={[p.title, ...p.lines.slice(0, 8), p.lines.length > 8 ? `… +${p.lines.length - 8}` : ""].filter(Boolean).join("\n")}
      onMouseEnter={() => onPort?.(id, p)} onMouseLeave={() => onPort?.(id, null)}
      onClick={(e) => { e.stopPropagation(); onPort?.(id, p, true); }} onDoubleClick={(e) => e.stopPropagation()}>
      <PortIcon p={p} size={small ? 8 : 10} />
      {p.count > 1 && <span className="absolute -top-1.5 -right-1.5 min-w-[11px] h-[11px] px-px rounded-full bg-base-content text-base-100 text-[8px] leading-[11px] text-center font-semibold">{p.count}</span>}
    </button>
  );
}

/** Rail de ports d'une carte ; `compact` : cartes basses (conteneurs, en-tête de surcouche), un port visible puis « +n ». */
function PortRail({ id, d, compact = false, top }: { id: string; d: D; compact?: boolean; top?: number }) {
  const ports = d.ports ?? [];
  if (!ports.length) return null;
  const cap = compact ? 1 : 3;
  const side = (group: "in" | "out") => {
    const list = ports.filter((p) => p.group === group);
    const shown = list.slice(0, cap), rest = list.slice(cap);
    return { shown, rest };
  };
  const svc = d.hideSvc ? [] : ports.filter((p) => p.group === "svc");
  const rail = (group: "in" | "out", cls: string) => {
    const { shown, rest } = side(group);
    if (!shown.length) return null;
    return (
      <div className={`port-rail absolute z-[5] flex flex-col gap-[3px] ${cls}`} style={top !== undefined ? { top, transform: "translateY(-50%)" } : { top: "50%", transform: "translateY(-50%)" }}>
        {shown.map((p) => <Chip key={p.key} id={id} p={p} small={compact} onPort={d.onPort} />)}
        {rest.length > 0 && <span className="grid place-items-center text-[8px] font-semibold rounded-full border border-base-content/30 bg-base-100 h-[13px]" title={rest.map((p) => p.title).join("\n")}>+{rest.length}</span>}
      </div>
    );
  };
  return (
    <>
      {rail("in", "left-0 -translate-x-1/2")}
      {rail("out", "right-0 translate-x-1/2")}
      {svc.length > 0 && (
        <div className="port-rail port-svc absolute z-[5] left-3 bottom-0 translate-y-1/2 flex gap-[3px]">
          {svc.slice(0, 4).map((p) => <Chip key={p.key} id={id} p={p} small={compact} onPort={d.onPort} />)}
          {svc.length > 4 && <span className="text-[8px] font-semibold self-center">+{svc.length - 4}</span>}
        </div>
      )}
    </>
  );
}

const ring = (d: D) => `${d.dim ? "opacity-20" : ""} ${d.picked ? "ring-4 ring-primary/40" : ""} ${d.match ? "ring-4 ring-secondary/50" : ""} transition-opacity duration-150`;

function severityBorder(s: StackM | undefined) {
  return s?.severity === "error" ? "border-error" : s?.severity === "warning" ? "border-warning" : "border-base-300";
}

export function StackNode({ data }: NodeProps) {
  const d = data as unknown as D;
  const s = d.stack!;
  return (
    <div className={`w-full h-full rounded-xl border-2 bg-base-100 shadow-sm px-3 py-2 flex flex-col justify-between cursor-pointer hover:shadow-md ${d.open ? "border-primary" : severityBorder(s)} ${ring(d)}`}>
      <Handles />
      <PortRail id={s.id} d={d} />
      <div className="flex items-center gap-2.5 min-w-0">
        <span className="shrink-0 grid place-items-center w-9 h-9 rounded-lg bg-white ring-1 ring-base-300"><NodeIcon name={s.name} kind="stack" size={22} /></span>
        <div className="min-w-0 flex-1">
          <div className="font-semibold text-sm truncate leading-tight" title={d.domains?.length ? `${s.id}\n${d.domains.join("\n")}` : s.id}>{s.name}</div>
          <div className="lod-meta text-[11px] text-base-content/60">{s.containers.length} conteneur{s.containers.length > 1 ? "s" : ""}</div>
        </div>
        <StateDot state={d.state} />
      </div>
      <div className="relative h-[18px]">
        <div className="lod-badges absolute inset-0 flex items-center gap-1.5 text-[11px]">
          {s.hasDb && <span className="badge badge-xs badge-soft badge-info gap-1" title="Contient une base de données"><Database size={10} />base</span>}
          {s.exposed && <span className="badge badge-xs badge-soft badge-warning gap-1" title="Exposée publiquement"><Globe size={10} />public</span>}
          {s.severity && <span className={`badge badge-xs badge-soft gap-1 ${s.severity === "error" ? "badge-error" : "badge-warning"}`} title="Constat de cohérence"><TriangleAlert size={10} />constat</span>}
        </div>
        {/* Aperçu léger des conteneurs : se fond à la place des pastilles quand on s'approche. */}
        <div className="lod-preview absolute inset-0 flex items-center gap-1" title={s.containers.map((c) => c.name).join(", ")}>
          {s.containers.slice(0, 6).map((c) => (
            <span key={c.id} className={`grid place-items-center w-[18px] h-[18px] rounded bg-white ring-1 ${c.db ? "ring-info" : "ring-base-300"}`}><NodeIcon name={c.name} size={12} /></span>
          ))}
          {s.containers.length > 6 && <span className="text-[10px] text-base-content/60">+{s.containers.length - 6}</span>}
          <span className="ml-auto text-[10px] text-base-content/50">double-clic : déplier</span>
        </div>
      </div>
    </div>
  );
}

export function StackGroupNode({ data }: NodeProps) {
  const d = data as unknown as D;
  const s = d.stack!;
  return (
    <div className={`w-full h-full rounded-xl border-2 ${d.overlay ? "bg-base-100 shadow-2xl border-primary stack-overlay" : `bg-base-100/80 ${severityBorder(s)}`} ${ring(d)}`}>
      <Handles />
      <PortRail id={s.id} d={d} compact top={23} />
      <div className="flex items-center gap-2 px-3 h-[46px] border-b border-base-300 cursor-pointer" title="Double-clic pour replier">
        <NodeIcon name={s.name} kind="stack" size={18} />
        <span className="font-semibold text-sm truncate flex-1">{s.name}</span>
        {s.exposed && <Globe size={13} className="text-warning" />}
        <StateDot state={d.state} />
        <button className="btn btn-ghost btn-xs btn-square nodrag" title="Replier la stack" aria-label="Replier la stack"
          onClick={(e) => { e.stopPropagation(); d.onToggle?.(s.id); }} onDoubleClick={(e) => e.stopPropagation()}><ChevronsDownUp size={14} /></button>
      </div>
    </div>
  );
}

export function ContainerNode({ data }: NodeProps) {
  const d = data as unknown as D;
  const c = d.container!;
  const border = c.db === "stockage" ? "border-info" : c.db ? "border-dashed border-info/60" : "border-base-300";
  return (
    <div className={`w-full h-full rounded-lg border-2 bg-base-100 px-2.5 flex items-center gap-2 text-xs cursor-pointer hover:shadow ${border} ${ring(d)}`}>
      <Handles />
      <PortRail id={c.id} d={d} compact />
      <NodeIcon name={c.name} size={16} className="shrink-0" />
      <span className="truncate flex-1 font-medium" title={c.id}>{c.name}</span>
      {c.db && <span className="shrink-0 text-info" title={c.db === "stockage" ? "Base avec stockage (à sauvegarder)" : "Cache / proxy sans stockage"}><Database size={13} className={c.db === "stockage" ? "" : "opacity-50"} /></span>}
    </div>
  );
}

function Pill({ d, tone, children }: { d: D; tone: string; children: ReactNode }) {
  return <div className={`w-full h-full flex items-center gap-2 px-3 text-sm cursor-pointer ${tone} ${ring(d)}`}><Handles />{children}</div>;
}

export function ExternalNode({ data }: NodeProps) {
  const d = data as unknown as D;
  return (
    <Pill d={d} tone="rounded-full border-2 border-secondary/60 bg-base-100">
      <NodeIcon name={d.key ?? d.label} kind="external" size={18} className="text-secondary shrink-0" />
      <span className="font-medium truncate">{d.label}</span>
    </Pill>
  );
}

export function HostNode({ data }: NodeProps) {
  const d = data as unknown as D;
  return (
    <Pill d={d} tone="rounded-lg border-2 border-base-300 bg-base-100">
      <NodeIcon name={d.label} kind="host" size={18} className="shrink-0" />
      <div className="min-w-0"><div className="font-medium truncate leading-tight">{d.label}</div><div className="text-[11px] text-base-content/60 truncate">{d.sub}</div></div>
    </Pill>
  );
}

export function TraefikNode({ data }: NodeProps) {
  const d = data as unknown as D;
  return (
    <Pill d={d} tone="rounded-lg border-2 border-warning bg-warning/10">
      <NodeIcon name="traefik" kind="traefik" size={22} className="text-warning shrink-0" />
      <div className="min-w-0"><div className="font-semibold leading-tight">Traefik</div><div className="text-[11px] text-base-content/60 truncate">{d.sub}</div></div>
    </Pill>
  );
}

const ZONE_TINT = ["bg-success/5 border-success/50", "bg-info/5 border-info/50", "bg-accent/5 border-accent/50"];

export function ZoneNode({ data }: NodeProps) {
  const d = data as unknown as D;
  return (
    <div className={`w-full h-full rounded-2xl border-2 border-dashed ${ZONE_TINT[(d.index ?? 0) % ZONE_TINT.length]}`}>
      <div className="px-5 pt-3 flex items-baseline gap-3">
        <span className="text-lg font-bold">{d.label}</span>
        <span className="text-sm text-base-content/60">{d.sub}</span>
        <span className="text-xs text-base-content/50 ml-auto">{d.stacks} stacks</span>
      </div>
    </div>
  );
}

export function ServerNode({ data }: NodeProps) {
  const d = data as unknown as D;
  return (
    <div className={`w-full h-full rounded-2xl border-2 border-success/60 bg-base-100 shadow-sm p-4 flex flex-col justify-between cursor-pointer hover:shadow-md ${ring(d)}`}>
      <Handles />
      <div className="flex items-center gap-3">
        <span className="grid place-items-center w-10 h-10 rounded-lg bg-success/10"><NodeIcon name={d.label} kind="server" size={24} className="text-success" /></span>
        <div className="min-w-0"><div className="font-bold text-lg leading-tight">{d.label}</div><div className="text-xs text-base-content/60 truncate">{d.sub}</div></div>
      </div>
      <div className="text-xs text-base-content/70 flex gap-3">
        <span>{d.stacks} stacks</span><span>{d.containers} conteneurs</span><span className="text-warning">{d.exposed} publiques</span>
      </div>
    </div>
  );
}

export const nodeTypes = {
  stack: StackNode, stackGroup: StackGroupNode, container: ContainerNode, external: ExternalNode,
  host: HostNode, traefik: TraefikNode, zone: ZoneNode, server: ServerNode,
};
