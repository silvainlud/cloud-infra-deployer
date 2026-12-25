import { Database, ExternalLink, Globe, TriangleAlert, X } from "lucide-react";
import type { ReactNode } from "react";
import { fmtDate } from "../format";
import type { Severity } from "../types";
import { NodeIcon } from "./icons";
import { type Endpoint, type Model, type ResolvedFlow, VIA_COLOR, VIA_LABEL } from "./model";
import { StateDot } from "./nodes";
import { STATE_STYLE, type StackStatus } from "./status";

/** Identifiant de nœud visible le plus précis pour une extrémité de flux (pour la navigation). */
export const endpointTarget = (e: Endpoint) => e.container ?? e.stack ?? e.id;

function belongs(ep: Endpoint, id: string, model: Model): boolean {
  if (id.startsWith("srv:")) return ep.server === id.slice(4);
  if (id.startsWith("traefik:")) return false;
  if (model.stacks.has(id)) return ep.stack === id;
  return ep.id === id;
}

/** Flux qui touchent le nœud, séparés en entrants / sortants / internes (stack contre elle-même). */
export function flowsOf(model: Model, id: string) {
  const incoming: ResolvedFlow[] = [], outgoing: ResolvedFlow[] = [];
  let internal = 0;
  for (const rf of model.flows) {
    if (id.startsWith("traefik:")) {
      if (rf.viaProxy && rf.to.server === id.slice(8)) incoming.push(rf);
      continue;
    }
    const a = belongs(rf.from, id, model), b = belongs(rf.to, id, model);
    if (a && b) internal++;
    else if (b) incoming.push(rf);
    else if (a) outgoing.push(rf);
  }
  return { incoming, outgoing, internal };
}

export type Selection = { type: "node"; id: string } | { type: "edge"; id: string; flows: ResolvedFlow[]; title: string } | null;

function Section({ title, children, count }: { title: string; children: ReactNode; count?: number }) {
  return (
    <section className="space-y-2">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-base-content/50">{title}{count !== undefined && <span className="ml-1.5 badge badge-xs badge-ghost">{count}</span>}</h3>
      {children}
    </section>
  );
}

function FlowRow({ rf, dir, onPick }: { rf: ResolvedFlow; dir?: "in" | "out"; onPick: (id: string) => void }) {
  const f = rf.flow;
  const other = dir === "in" ? rf.from : dir === "out" ? rf.to : null;
  const otherName = dir === "in" ? f.de : dir === "out" ? f.vers : null;
  return (
    <div className="text-sm border-l-4 pl-2.5 py-0.5" style={{ borderColor: VIA_COLOR[f.via], borderLeftStyle: f.a_confirmer ? "dashed" : "solid" }}>
      {other ? (
        <button className="link link-hover font-mono text-xs text-left break-all" onClick={() => onPick(endpointTarget(other))}>{otherName}</button>
      ) : (
        <div className="font-mono text-xs break-all">
          <button className="link link-hover" onClick={() => onPick(endpointTarget(rf.from))}>{f.de}</button> → <button className="link link-hover" onClick={() => onPick(endpointTarget(rf.to))}>{f.vers}</button>
        </div>
      )}
      {f.usage && <div className="leading-snug">{f.usage}</div>}
      <div className="flex flex-wrap items-center gap-1 mt-0.5">
        <span className="badge badge-sm text-white border-0" style={{ background: VIA_COLOR[f.via] }}>{VIA_LABEL[f.via]}</span>
        {f.ports.length > 0 && <span className="badge badge-sm badge-outline font-mono">port {f.ports.join(", ")}</span>}
        {f.ports_internes.length > 0 && <span className="badge badge-sm badge-ghost font-mono" title="Port du conteneur joint par Traefik">→ {f.ports_internes.join(", ")}</span>}
        {f.a_confirmer && <span className="badge badge-sm badge-warning badge-soft">à confirmer</span>}
        {f.sans_proxy && <span className="badge badge-sm badge-ghost">sans proxy</span>}
      </div>
    </div>
  );
}

function CoolifyBlock({ status, available }: { status: StackStatus | undefined; available: boolean }) {
  if (!status) {
    return (
      <div className="rounded-lg bg-base-200 p-3 text-sm flex items-center gap-2">
        <StateDot state="unknown" />
        <span className="text-base-content/70">{available ? "Aucune ressource Coolify liée à cette stack." : "État inconnu : Coolify est injoignable."}</span>
      </div>
    );
  }
  return (
    <div className="space-y-2">
      {status.resources.map((r) => {
        const st = STATE_STYLE[r.state];
        return (
          <div key={r.uuid} className="rounded-lg bg-base-200 p-3 text-sm space-y-1">
            <div className="flex items-center gap-2">
              <StateDot state={r.state} />
              <span className={`font-semibold ${st.text}`}>{st.label}</span>
              <span className="text-base-content/60 truncate">· {r.name}</span>
              {r.url && <a className="ml-auto btn btn-xs btn-ghost" href={r.url} target="_blank" rel="noreferrer noopener" title="Ouvrir dans Coolify"><ExternalLink size={13} />Coolify</a>}
            </div>
            <dl className="grid grid-cols-[auto_1fr] gap-x-3 text-xs text-base-content/70">
              <dt>Santé</dt><dd>{r.health === "healthy" ? "saine" : r.health === "unhealthy" ? "défaillante" : "inconnue"}{r.raw_status ? ` (${r.raw_status})` : ""}</dd>
              <dt>Type</dt><dd>{r.kind}</dd>
              {r.last_online_at && (<><dt>En ligne</dt><dd>{fmtDate(r.last_online_at)}</dd></>)}
              {r.updated_at && (<><dt>Modifiée</dt><dd>{fmtDate(r.updated_at)}</dd></>)}
            </dl>
          </div>
        );
      })}
    </div>
  );
}

interface Props {
  model: Model;
  selection: Selection;
  status: Map<string, StackStatus>;
  coolifyAvailable: boolean;
  onPick: (id: string) => void;
  onClose: () => void;
}

export default function DetailPanel({ model, selection, status, coolifyAvailable, onPick, onClose }: Props) {
  if (!selection) {
    return (
      <div className="p-4 space-y-3 text-sm text-base-content/70">
        <h2 className="font-semibold text-base-content">Détail</h2>
        <p>Cliquez sur une stack, un conteneur ou un lien pour voir ses flux, ses ports et son état Coolify.</p>
        <ul className="list-disc pl-5 space-y-1">
          <li>Le reste du diagramme s'estompe pour ne garder que les voisins.</li>
          <li>Double-clic sur une stack : voir ses conteneurs.</li>
          <li><kbd className="kbd kbd-xs">/</kbd> pour chercher, <kbd className="kbd kbd-xs">Échap</kbd> pour désélectionner.</li>
        </ul>
      </div>
    );
  }
  if (selection.type === "edge") {
    return (
      <div className="p-4 space-y-3">
        <Header title={selection.title} sub={`${selection.flows.length} flux`} icon={<NodeIcon name="" kind="host" size={22} />} onClose={onClose} />
        {selection.flows.map((rf) => <FlowRow key={rf.index} rf={rf} onPick={onPick} />)}
      </div>
    );
  }
  const id = selection.id;
  const stack = model.stacks.get(id);
  const container = model.containers.get(id);
  const { incoming, outgoing, internal } = flowsOf(model, id);
  const findings = model.view.findings.filter((f) => {
    const first = f.subject.split(" → ")[0];
    return stack ? first === id || first.startsWith(`${id}/`) : container ? first === id : first === id;
  });
  const stackStatus = stack ? status.get(stack.id) : container ? status.get(container.stack) : undefined;
  const sevClass = (s: Severity) => (s === "error" ? "alert-error" : s === "warning" ? "alert-warning" : "alert-info");

  let title = id, sub = "", kind: Parameters<typeof NodeIcon>[0]["kind"] = "container", iconName = id.split("/").pop() ?? id;
  if (stack) { title = stack.name; sub = `Stack · ${stack.server}`; kind = "stack"; iconName = stack.name; }
  else if (container) { title = container.name; sub = `Conteneur · ${container.stack}`; iconName = container.name; }
  else if (id.startsWith("ext:")) { title = model.externals.get(id)?.label ?? id.slice(4); sub = "Extérieur"; kind = "external"; iconName = id.slice(4); }
  else if (id.startsWith("traefik:")) { title = "Traefik"; sub = `Reverse proxy · ${id.slice(8)}`; kind = "traefik"; iconName = "traefik"; }
  else if (id.startsWith("host:")) { title = `Hôte ${id.slice(5)}`; sub = model.servers.find((s) => s.id === id.slice(5))?.host ?? ""; kind = "host"; }
  else if (id.startsWith("srv:")) { title = id.slice(4); sub = `Serveur · ${model.servers.find((s) => s.id === id.slice(4))?.host ?? ""}`; kind = "server"; iconName = title; }

  return (
    <div className="p-4 space-y-5">
      <Header title={title} sub={sub} icon={<NodeIcon name={iconName} kind={kind} size={24} />} onClose={onClose}
        state={stackStatus?.state}>
        {stack?.exposed && <span className="badge badge-sm badge-warning badge-soft gap-1"><Globe size={11} />publique</span>}
        {stack?.hasDb && <span className="badge badge-sm badge-info badge-soft gap-1"><Database size={11} />base</span>}
        {container?.db && <span className="badge badge-sm badge-info badge-soft gap-1"><Database size={11} />{container.db === "stockage" ? "avec stockage" : "sans stockage"}</span>}
      </Header>
      {(stack || container) && (
        <Section title="Coolify"><CoolifyBlock status={stackStatus} available={coolifyAvailable} /></Section>
      )}
      {stack && (
        <Section title="Conteneurs" count={stack.containers.length}>
          <ul className="space-y-1">
            {stack.containers.map((c) => (
              <li key={c.id}>
                <button className="flex items-center gap-2 w-full text-left text-sm px-2 py-1 rounded hover:bg-base-200" onClick={() => onPick(c.id)}>
                  <NodeIcon name={c.name} size={15} className="shrink-0" /><span className="truncate flex-1">{c.name}</span>
                  {c.db && <span className="badge badge-xs badge-info badge-soft">{c.db === "stockage" ? "stockage" : "sans stockage"}</span>}
                </button>
              </li>
            ))}
            {!stack.containers.length && <li className="text-sm text-base-content/60">Aucun conteneur connu.</li>}
          </ul>
        </Section>
      )}
      {findings.length > 0 && (
        <Section title="Constats de cohérence" count={findings.length}>
          {findings.map((f, i) => (
            <div key={i} className={`alert alert-soft ${sevClass(f.severity)} py-2 text-xs`}><TriangleAlert size={14} /><span><b>{f.code}</b> · {f.message}</span></div>
          ))}
        </Section>
      )}
      <Section title="Flux entrants" count={incoming.length}>
        {incoming.length ? <div className="space-y-2.5">{incoming.map((rf) => <FlowRow key={rf.index} rf={rf} dir="in" onPick={onPick} />)}</div> : <p className="text-sm text-base-content/60">Aucun.</p>}
      </Section>
      <Section title="Flux sortants" count={outgoing.length}>
        {outgoing.length ? <div className="space-y-2.5">{outgoing.map((rf) => <FlowRow key={rf.index} rf={rf} dir="out" onPick={onPick} />)}</div> : <p className="text-sm text-base-content/60">Aucun.</p>}
      </Section>
      {internal > 0 && <p className="text-xs text-base-content/50">{internal} flux interne{internal > 1 ? "s" : ""} entre conteneurs de cette stack (visibles au niveau Conteneurs).</p>}
    </div>
  );
}

function Header({ title, sub, icon, onClose, state, children }: { title: string; sub: string; icon: ReactNode; onClose: () => void; state?: Parameters<typeof StateDot>[0]["state"]; children?: ReactNode }) {
  return (
    <div className="space-y-2">
      <div className="flex items-start gap-3">
        <span className="grid place-items-center w-11 h-11 rounded-xl bg-white ring-1 ring-base-300 shrink-0">{icon}</span>
        <div className="min-w-0 flex-1">
          <h2 className="font-bold text-lg leading-tight break-words flex items-center gap-2">{title}{state && <StateDot state={state} />}</h2>
          <div className="text-xs text-base-content/60 break-all">{sub}</div>
        </div>
        <button className="btn btn-ghost btn-xs btn-square" onClick={onClose} aria-label="Fermer"><X size={16} /></button>
      </div>
      {children && <div className="flex flex-wrap gap-1.5">{children}</div>}
    </div>
  );
}
