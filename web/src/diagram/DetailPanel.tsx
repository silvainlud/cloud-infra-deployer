import { ArrowLeft, ArrowRight, ArrowLeftRight, ChevronRight, Crosshair, Database, ExternalLink, Globe, TriangleAlert, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { fmtDate } from "../format";
import type { BackupsRead, ResourceStatus, Severity } from "../types";
import { NodeIcon } from "./icons";
import { type Endpoint, kindOf, type Model, type ResolvedFlow, VIA_COLOR, VIA_LABEL } from "./model";
import { PortIcon, StateDot, TONE } from "./nodes";
import { HC_LABEL, jobsOf, portsOf, type Port } from "./ports";
import { accesDe, domainsOf, lecturesNonVerifiables, STATE_STYLE, type StackStatus } from "./status";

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
    const c = model.containers.get(id);
    // Flux public routé par Traefik vers « service port » : il vise la stack, mais ce conteneur-là.
    const routed = !!c && rf.to.kind === "stack" && rf.to.stack === c.stack && rf.toService === c.name && rf.from.stack !== c.stack;
    const a = belongs(rf.from, id, model), b = belongs(rf.to, id, model) || routed;
    if (a && b) internal++;
    else if (b) incoming.push(rf);
    else if (a) outgoing.push(rf);
  }
  return { incoming, outgoing, internal };
}

export type Selection = { type: "node"; id: string; section?: string } | { type: "port"; stack: string; key: string } | { type: "edge"; id: string; flows: ResolvedFlow[]; title: string; source?: string; target?: string } | null;


/** Rôle d'un conteneur d'après son stockage déclaré et son nom (indicatif). */
function containerRole(name: string, db: "stockage" | "sans_stockage" | null): string {
  if (db === "stockage") return "Base de données · avec stockage";
  if (db === "sans_stockage" || /redis|valkey|memcached|dragonfly/i.test(name)) return db ? "Cache / base · sans stockage" : "Cache";
  if (/traefik|caddy|nginx|haproxy|envoy|pgdog|tailscale|proxy/i.test(name)) return "Proxy / réseau";
  if (/agent/i.test(name)) return "Agent";
  return "Application";
}

const leaf = (n: string) => n.split("/").pop() ?? n;
const HEALTH = { healthy: "saine", unhealthy: "défaillante", unknown: "inconnue" } as const;

/** Section repliable : titre, compteur, contenu. */
function Section({ title, count, children, open = true }: { title: string; count?: number; children: ReactNode; open?: boolean }) {
  return (
    <details open={open} data-section={title.split(" · ")[0]} className="group rounded-xl border border-base-300/70 bg-base-100">
      <summary className="flex items-center gap-2 px-3 py-2 cursor-pointer select-none list-none [&::-webkit-details-marker]:hidden">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-base-content/55">{title}</span>
        {count !== undefined && <span className="badge badge-sm badge-ghost">{count}</span>}
        <span className="ml-auto text-base-content/40 transition-transform group-open:rotate-90">›</span>
      </summary>
      <div className="px-3 pb-3 space-y-2">{children}</div>
    </details>
  );
}

function ViaBadge({ via }: { via: keyof typeof VIA_COLOR }) {
  return <span className="badge badge-sm text-white border-0 shrink-0" style={{ background: VIA_COLOR[via] }}>{VIA_LABEL[via]}</span>;
}

/** Un flux : usage en texte, pastilles de ports et de type. */
function FlowLine({ rf }: { rf: ResolvedFlow }) {
  const f = rf.flow;
  return (
    <div className="border-l-[3px] pl-2.5 py-1 space-y-1" style={{ borderColor: VIA_COLOR[kindOf(rf)], borderLeftStyle: f.a_confirmer ? "dashed" : "solid" }}>
      {f.usage && <div className="text-[13px] leading-snug text-base-content/85">{f.usage}</div>}
      <div className="flex flex-wrap items-center gap-1">
        <ViaBadge via={kindOf(rf)} />
        {kindOf(rf) === "sso" && <span className="badge badge-sm badge-ghost" title="Transport du flux">transport : {VIA_LABEL[f.via]}</span>}
        {f.ports.map((p) => <span key={p} className="badge badge-sm badge-outline font-mono">{p}</span>)}
        {f.ports_internes.length > 0 && <span className="badge badge-sm badge-ghost font-mono" title="Port du conteneur joint par Traefik">→ {f.ports_internes.join(", ")}</span>}
        {f.a_confirmer && <span className="badge badge-sm badge-warning badge-soft">à confirmer</span>}
        {f.sans_proxy && <span className="badge badge-sm badge-ghost">sans proxy</span>}
      </div>
    </div>
  );
}

/** Flux regroupés par voisin : une carte par voisin, cliquable pour le centrer. */
function FlowGroups({ flows, dir, onPick }: { flows: ResolvedFlow[]; dir: "in" | "out"; onPick: (id: string) => void }) {
  if (!flows.length) return <p className="text-sm text-base-content/55 py-1">Aucun flux.</p>;
  const groups = new Map<string, { ep: Endpoint; name: string; list: ResolvedFlow[] }>();
  for (const rf of flows) {
    const ep = dir === "in" ? rf.from : rf.to;
    const key = endpointTarget(ep);
    const g = groups.get(key) ?? { ep, name: dir === "in" ? rf.flow.de : rf.flow.vers, list: [] };
    g.list.push(rf);
    groups.set(key, g);
  }
  const Arrow = dir === "in" ? ArrowLeft : ArrowRight;
  return (
    <>
      {[...groups.entries()].map(([key, g]) => (
        <div key={key} className="rounded-lg bg-base-200/50 p-2 space-y-1.5">
          <button className="flex items-center gap-2 w-full text-left rounded hover:bg-base-300/50 px-1 py-0.5" onClick={() => onPick(key)} title={`Centrer sur ${g.name}`}>
            <span className="grid place-items-center w-7 h-7 rounded-lg bg-white ring-1 ring-base-300 shrink-0"><NodeIcon name={leaf(key.replace(/^ext:/, ""))} kind={key.startsWith("ext:") ? "external" : key.startsWith("host:") ? "host" : key.startsWith("traefik:") ? "traefik" : "container"} size={16} /></span>
            <Arrow size={14} className="text-base-content/50 shrink-0" />
            <span className="font-medium text-sm truncate flex-1" title={g.name}>{g.name}</span>
            {g.list.length > 1 && <span className="badge badge-sm badge-ghost">{g.list.length}</span>}
          </button>
          {g.list.map((rf) => <FlowLine key={rf.index} rf={rf} />)}
        </div>
      ))}
    </>
  );
}

/** Ports d'un conteneur : ceux qu'il reçoit (avec le port interne visé) et ceux qu'il utilise chez ses voisins. */
function ContainerPorts({ incoming, outgoing }: { incoming: ResolvedFlow[]; outgoing: ResolvedFlow[] }) {
  const listen = new Map<string, Set<string>>(), call = new Map<string, Set<string>>();
  const add = (m: Map<string, Set<string>>, p: string, via: string) => (m.get(p) ?? m.set(p, new Set()).get(p)!).add(via);
  for (const rf of incoming) for (const p of rf.internalPorts.length ? rf.internalPorts.map((x) => x.replace(/^\S+\s+/, "")) : rf.flow.ports.map(String)) add(listen, p, rf.flow.via);
  for (const rf of outgoing) for (const p of rf.flow.ports.map(String)) add(call, p, rf.flow.via);
  if (!listen.size && !call.size) return null;
  const chips = (m: Map<string, Set<string>>) => [...m.entries()].map(([p, v]) => <span key={p} className="badge badge-sm badge-outline font-mono" title={[...v].join(", ")}>{p}</span>);
  return (
    <Section title="Ports" count={listen.size + call.size}>
      {listen.size > 0 && <div className="flex flex-wrap items-center gap-1 text-xs"><span className="text-base-content/55 w-16">Écoute</span>{chips(listen)}</div>}
      {call.size > 0 && <div className="flex flex-wrap items-center gap-1 text-xs"><span className="text-base-content/55 w-16">Appelle</span>{chips(call)}</div>}
    </Section>
  );
}

function CoolifyCard({ status, available, only, onSelect }: { status: StackStatus | undefined; available: boolean; only?: ResourceStatus[]; onSelect?: (r: ResourceStatus) => void }) {
  if (!status) {
    return (
      <div className="rounded-xl bg-base-200 px-3 py-2.5 text-sm flex items-center gap-2">
        <StateDot state="unknown" />
        <span className="text-base-content/70">{available ? "Aucune ressource Coolify liée à cette stack." : "État inconnu : Coolify est injoignable."}</span>
      </div>
    );
  }
  return (
    <div className="space-y-2">
      {(only ?? status.resources).map((r) => {
        const st = STATE_STYLE[r.state];
        return (
          <div key={r.uuid} className="rounded-xl border border-base-300/70 p-3 space-y-2">
            <div className="flex items-center gap-2">
              <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-sm font-semibold bg-base-200 ${st.text}`}><StateDot state={r.state} />{st.label}</span>
              <span className="text-xs text-base-content/60 truncate flex-1" title={r.name}>{r.name}</span>
              {r.url && <a className="btn btn-xs btn-primary btn-soft gap-1" href={r.url} target="_blank" rel="noreferrer noopener" title="Ouvrir dans Coolify"><ExternalLink size={12} />Coolify</a>}
              {onSelect && <button className="btn btn-xs btn-ghost btn-square" title="Détailler cette ressource" onClick={() => onSelect(r)}><ChevronRight size={14} /></button>}
            </div>
            <dl className="grid grid-cols-[5.5rem_1fr] gap-y-0.5 text-xs">
              <dt className="text-base-content/50">Santé</dt><dd>{HEALTH[r.health]}{r.raw_status ? <span className="text-base-content/50"> · {r.raw_status}</span> : null}</dd>
              <dt className="text-base-content/50">Type</dt><dd>{r.kind} <span className="font-mono text-base-content/45" title={r.uuid}>· {r.uuid.slice(0, 8)}</span></dd>
              {r.last_online_at && (<><dt className="text-base-content/50">Mise en ligne</dt><dd>{fmtDate(r.last_online_at)}</dd></>)}
              {r.updated_at && (<><dt className="text-base-content/50">Modifiée</dt><dd>{fmtDate(r.updated_at)}</dd></>)}
            </dl>
          </div>
        );
      })}
    </div>
  );
}

/** Vue d'un connecteur de bord : sens, flux qui y passent (conteneur → cible), détail propre au type. */
function ConnectorView({ model, sel, status, backups, coolifyAvailable, onPick, onClose }: { model: Model; sel: { stack: string; key: string }; status: Map<string, StackStatus>; backups?: BackupsRead; coolifyAvailable: boolean; onPick: (id: string) => void; onClose: () => void }) {
  const stack = model.stacks.get(sel.stack);
  const stackStatus = status.get(sel.stack);
  const port = stack ? portsOf(model, sel.stack, { backups, status: stackStatus }).find((p) => p.key === sel.key) : undefined;
  if (!stack || !port) {
    return (
      <Frame>
        <Header title="Connecteur" sub="Introuvable" icon={<ArrowLeftRight size={22} className="text-base-content/60" />} onClose={onClose} />
        <div className="p-4"><p className="text-sm text-base-content/60">Ce connecteur n'existe plus (flux filtrés ou stack repliée).</p><button className="btn btn-sm mt-2" onClick={() => onPick(sel.stack)}>Retour à la stack</button></div>
      </Frame>
    );
  }
  const dir = port.group === "in" || port.key === "svc:logs" ? "in" : "out";
  const dirLabel = port.group === "svc" ? "Service transverse" : dir === "in" ? "Entrée" : "Sortie";
  const kindTitle = { http: "HTTP exposé (Traefik)", internet: "Internet", tailnet: "Tailnet (Headscale)", local: "Réseau Docker local", vpn: "VPN", sso: "SSO Keycloak", logs: "Logs (Dozzle)", backup: port.tool === "zerobyte" ? "Sauvegarde Zerobyte" : "Sauvegarde Databasus" }[port.kind];
  const flows = port.flows;
  const tailNodes = port.kind === "vpn" ? [...new Set(flows.map((rf) => (rf.to.stack === stack.id ? rf.from : rf.to)).map((e) => e.stack ?? e.id))] : [];
  const jobs = port.kind === "backup" ? jobsOf(backups, stack.id, true).filter((j) => j.tool === port.tool) : [];
  return (
    <Frame>
      <Header title={kindTitle} sub={`${dirLabel} · ${stack.name}`} icon={<span className={`grid place-items-center w-9 h-9 rounded-full border-2 bg-base-100 ${TONE[port.tone]}`}><PortIcon p={port} size={18} /></span>} onClose={onClose} onCenter={() => onPick(stack.id)}
        crumbs={[{ label: stack.server, onClick: () => onPick(`srv:${stack.server}`) }, { label: stack.name, onClick: () => onPick(stack.id) }, { label: kindTitle }]}>
        <span className="badge badge-md badge-ghost">{dirLabel}</span>
        {port.count > 0 && port.kind !== "backup" && <span className="badge badge-md badge-ghost">{port.count} flux</span>}
      </Header>
      <div className="p-4 space-y-3">
        {port.kind === "http" && dir === "in" && (
          <Exposure stackStatus={stackStatus} exposed available={coolifyAvailable} internal={[...new Set(flows.flatMap((r) => r.flow.ports_internes))]} />
        )}
        {port.kind === "vpn" && (
          <Section title="VPN">
            <p className="text-sm">{port.title.replace("VPN · ", "")}</p>
            {port.lines.filter((l) => l.startsWith("conteneur") || l.startsWith("tag")).map((l, i) => <p key={i} className="text-xs text-base-content/65">{l}</p>)}
            {tailNodes.length > 0 && <div className="space-y-0.5">{tailNodes.map((n) => <button key={n} className="link link-hover text-sm block" onClick={() => onPick(n)}>{n}</button>)}</div>}
            {!tailNodes.length && <p className="text-xs text-base-content/55">Aucun autre nœud joint par ce lien tailnet.</p>}
          </Section>
        )}
        {port.kind === "backup" && (
          <Section title="Sauvegarde" count={jobs.length}>
            {jobs.map((j) => (
              <div key={j.id} className="rounded-lg bg-base-200/60 px-2.5 py-1.5 text-sm space-y-0.5">
                <div className="flex items-center gap-2"><span className="font-medium truncate flex-1" title={j.id}>{j.nom}</span><span className="badge badge-sm badge-soft">{HC_LABEL[j.healthcheck.state]}</span></div>
                <div className="text-xs text-base-content/60">{j.cron} ({j.tz}) · rétention {j.retention}</div>
                <div className="text-xs text-base-content/60 break-all">sources : {j.sources.join(", ")}</div>
                <div className="text-xs text-base-content/60">dernier ping : {j.healthcheck.last_ping ? fmtDate(j.healthcheck.last_ping) : "aucun"}</div>
                <div className="text-xs flex gap-3">{j.tool_url && <a className="link" href={j.tool_url} target="_blank" rel="noreferrer noopener">{j.tool === "databasus" ? "Databasus" : "Zerobyte"}</a>}{j.healthcheck.url && <a className="link" href={j.healthcheck.url} target="_blank" rel="noreferrer noopener">Healthchecks</a>}</div>
              </div>
            ))}
            {!jobs.length && <p className="text-xs text-base-content/55">Aucun job pour cet outil (API des sauvegardes indisponible ?).</p>}
          </Section>
        )}
        {port.kind === "sso" && <Section title="SSO"><p className="text-sm">Les conteneurs de cette stack s'authentifient auprès de Keycloak.</p><p className="text-xs text-base-content/55">Client et realm : non décrits dans reseau.yaml.</p></Section>}
        {port.kind === "logs" && <Section title="Logs"><p className="text-sm">Les journaux de cette stack sont lus par Dozzle.</p></Section>}
        {port.kind !== "backup" && (
          <Section title={dir === "in" ? "Flux entrants" : "Flux sortants"} count={flows.length}>
            <FlowGroups flows={flows} dir={dir} onPick={onPick} />
            {flows.length > 0 && dir === "out" && <p className="text-[11px] text-base-content/50">Chaque flux part d'un conteneur de la stack, rejoint ce connecteur, puis la cible.</p>}
          </Section>
        )}
      </div>
    </Frame>
  );
}

/** Jobs de sauvegarde (Databasus / Zerobyte) de la stack ou du conteneur, avec l'état Healthchecks (dernier ping, pas dernière sauvegarde). */
function BackupSection({ id, backups, isStack }: { model: Model; id: string; backups: BackupsRead | undefined; isStack: boolean }) {
  const jobs = jobsOf(backups, id, isStack);
  if (!jobs.length) return null;
  const tone = { up: "badge-success", late: "badge-warning", down: "badge-error", new: "badge-ghost", paused: "badge-ghost", unknown: "badge-ghost" } as const;
  return (
    <Section title="Sauvegarde" count={jobs.length}>
      {jobs.map((j) => (
        <div key={j.id} className="rounded-lg bg-base-200/60 px-2.5 py-1.5 text-sm space-y-0.5">
          <div className="flex items-center gap-2"><span className="font-medium truncate flex-1" title={j.id}>{j.nom}</span><span className={`badge badge-sm badge-soft ${tone[j.healthcheck.state]}`}>{HC_LABEL[j.healthcheck.state]}</span></div>
          <div className="text-xs text-base-content/60">{j.tool === "databasus" ? "Databasus" : "Zerobyte"} · <span className="font-mono">{j.cron}</span> · rétention {j.retention}</div>
          <div className="text-xs text-base-content/60">dernier ping : {j.healthcheck.last_ping ? fmtDate(j.healthcheck.last_ping) : "aucun"}{j.healthcheck.url && <> · <a className="link" href={j.healthcheck.url} target="_blank" rel="noreferrer noopener">Healthchecks</a></>}</div>
        </div>
      ))}
    </Section>
  );
}

/** Services transverses reliés à la carte : VPN, SSO, logs. */
function TransverseSection({ ports, onPick }: { ports: Port[]; onPick: (id: string) => void }) {
  void onPick;
  if (!ports.length) return null;
  return (
    <Section title="Services transverses" count={ports.length}>
      {ports.map((p) => (
        <div key={p.key} className="rounded-lg bg-base-200/60 px-2.5 py-1.5 text-sm">
          <div className="font-medium">{p.title}</div>
          <ul className="text-xs text-base-content/65 space-y-0.5">{p.lines.map((l, i) => <li key={i} className="break-all">{l}</li>)}</ul>
        </div>
      ))}
    </Section>
  );
}

/** Domaines d'exposition : lien cliquable, badge public/privé, port interne Traefik des flux entrants. */
function Exposure({ stackStatus, exposed, internal, available, service }: { stackStatus: StackStatus | undefined; exposed: boolean; internal: string[]; available: boolean; service?: string | string[] }) {
  // Vue d'un conteneur : seuls les domaines routés vers ce service (ou sans service connu, s'il est le service visé).
  const domains = domainsOf(stackStatus).filter((d) => !service || (Array.isArray(service) ? service.includes(d.service ?? "") : d.service === service));
  return (
    <Section title="Exposition" count={domains.length}>
      {domains.map((d) => (
        <a key={d.url} href={d.url} target="_blank" rel="noreferrer noopener" className="flex items-center gap-2 rounded-lg bg-base-200/60 hover:bg-base-200 px-2.5 py-1.5 text-sm" title={d.url}>
          <Globe size={14} className="shrink-0 text-base-content/55" />
          <span className="truncate flex-1 font-medium">{d.host}<span className="font-normal text-base-content/55">{d.path}</span></span>
          {d.port && <span className="badge badge-sm badge-ghost font-mono" title="Port interne (Traefik)">:{d.port}</span>}
          {(() => { const a = accesDe(d); return <span className={`badge badge-sm ${a === "public" ? "badge-warning" : a === "inconnu" ? "badge-error" : "badge-ghost"} badge-soft`} title={a === "inconnu" ? `Accès non vérifiable : ${d.acces.cause ?? "association impossible"}` : d.acces.routeur ? `Routeur ${d.acces.routeur}` : undefined} data-acces={a}>{a === "public" ? "public" : a === "prive" ? "VPN" : "accès inconnu"}</span>; })()}
          <ExternalLink size={12} className="shrink-0 text-base-content/45" />
        </a>
      ))}
      {domains.length > 0 && (
        <p className="text-[11px] text-base-content/50 px-1">
          Domaines : Coolify · accès : labels du compose déclaré dans le dépôt (état déployé non vérifié)
          {[...new Set(domains.flatMap((d) => d.acces.middlewares))].length > 0 && <> · middlewares : {[...new Set(domains.flatMap((d) => d.acces.middlewares))].map((m) => <code key={m} className="mx-0.5 px-1 rounded bg-base-200">{m}</code>)}</>}
        </p>
      )}
      {lecturesNonVerifiables(stackStatus).map((c) => <p key={c} className="text-xs text-warning px-1" data-testid="domaines-non-verifiables">Domaines non vérifiables : {c}</p>)}
      {!domains.length && (
        <p className="text-xs text-base-content/60">
          {lecturesNonVerifiables(stackStatus).length > 0 ? "Domaines non vérifiables" : available ? (exposed ? "Stack exposée selon le diagramme, mais aucun domaine configuré dans Coolify" : "Aucun domaine configuré dans Coolify") : "Domaines non vérifiables (Coolify injoignable)"}.
          {internal.length > 0 && <> Port interne visé : <span className="font-mono">{internal.join(", ")}</span>.</>}
        </p>
      )}
    </Section>
  );
}

/** Ressource Coolify qui contient un conteneur : celle dont le dossier déclare ce service (la plus profonde), sinon aucune. */
function resourceOfContainer(model: Model, status: StackStatus | undefined, name: string): ResourceStatus | undefined {
  const nodes = model.view.catalog.nodes;
  return [...(status?.resources ?? [])]
    .filter((r) => nodes[r.path]?.own_services?.includes(name))
    .sort((a, b) => b.path.length - a.path.length)[0];
}

function StateChip({ state }: { state: StackStatus["state"] }) {
  const st = STATE_STYLE[state];
  return <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-sm font-semibold bg-base-200 ${st.text}`}><StateDot state={state} />{st.label}</span>;
}

/** Les deux extrémités d'un lien (nœuds du diagramme), côte à côte, pour repérer vite laquelle est arrêtée. */
function LinkEnds({ model, source, target, status, onPick }: { model: Model; source: string; target: string; status: Map<string, StackStatus>; onPick: (id: string) => void }) {
  const end = (id: string) => {
    const c = model.containers.get(id);
    const stackId = c?.stack ?? (model.stacks.has(id) ? id : null);
    const st = stackId ? status.get(stackId) : undefined;
    const label = c ? `${leaf(c.stack)} / ${c.name}` : stackId ? stackId : id.startsWith("ext:") ? (model.externals.get(id)?.label ?? id.slice(4)) : id.startsWith("traefik:") ? `Traefik · ${id.slice(8)}` : id.startsWith("host:") ? `Hôte ${id.slice(5)}` : id;
    return (
      <button key={id} className="rounded-xl border border-base-300/70 p-2.5 text-left min-w-0 hover:bg-base-200/60 space-y-1.5" onClick={() => onPick(id)} title={label}>
        <div className="text-xs font-medium truncate">{label}</div>
        {stackId ? <StateChip state={st?.state ?? "unknown"} /> : <span className="text-xs text-base-content/55">{id.startsWith("ext:") ? "Extérieur : pas d'état Coolify" : "Proxy / hôte : voir le serveur"}</span>}
      </button>
    );
  };
  return <div className="grid grid-cols-[1fr_auto_1fr] items-stretch gap-1.5">{end(source)}<ArrowRight size={14} className="self-center text-base-content/45" />{end(target)}</div>;
}

/** Serveur, Traefik ou hôte : pas d'API de proxy ici, on résume l'état des stacks du serveur. */
function ServerSummary({ model, server, status, onPick }: { model: Model; server: string; status: Map<string, StackStatus>; onPick: (id: string) => void }) {
  const stacks = [...model.stacks.values()].filter((s) => s.server === server);
  const by = { running: 0, degraded: 0, stopped: 0, unknown: 0 };
  for (const s of stacks) by[status.get(s.id)?.state ?? "unknown"]++;
  const bad = stacks.filter((s) => (status.get(s.id)?.state ?? "unknown") !== "running");
  return (
    <div className="space-y-2">
      <div className="grid grid-cols-4 gap-1.5">
        {(Object.keys(by) as (keyof typeof by)[]).map((k) => (
          <div key={k} className="rounded-lg bg-base-200/60 py-1.5 text-center" title={STATE_STYLE[k].label}>
            <div className={`text-lg font-bold leading-none ${STATE_STYLE[k].text}`}>{by[k]}</div>
            <div className="text-[10px] text-base-content/55 mt-1 truncate px-0.5">{STATE_STYLE[k].label}</div>
          </div>
        ))}
      </div>
      <p className="text-[11px] text-base-content/50">État du proxy non lu : résumé des {stacks.length} stacks de {server}.</p>
      {bad.slice(0, 8).map((s) => (
        <button key={s.id} className="flex items-center gap-2 w-full text-left text-sm px-1.5 py-1 rounded-lg hover:bg-base-200" onClick={() => onPick(s.id)}>
          <StateDot state={status.get(s.id)?.state ?? "unknown"} /><span className="truncate flex-1" title={s.id}>{s.name}</span>
        </button>
      ))}
    </div>
  );
}

/** Vue spécialisée d'une ressource Coolify d'une stack : son état, les conteneurs qu'elle porte, leurs domaines. */
function ResourceView({ model, stack, status, res, coolifyAvailable, onPick, onBack, onClose }: { model: Model; stack: NonNullable<ReturnType<Model["stacks"]["get"]>>; status: StackStatus | undefined; res: ResourceStatus; coolifyAvailable: boolean; onPick: (id: string) => void; onBack: () => void; onClose: () => void }) {
  const services = model.view.catalog.nodes[res.path]?.own_services ?? [];
  const containers = stack.containers.filter((c) => services.includes(c.name));
  const st = STATE_STYLE[res.state];
  return (
    <Frame>
      <Header title={res.name} sub={`Ressource Coolify · ${res.kind}`} icon={<NodeIcon name={stack.name} stack={stack.id} kind="stack" size={26} />} onClose={onClose} onCenter={() => onPick(stack.id)}
        crumbs={[{ label: stack.server, onClick: () => onPick(`srv:${stack.server}`) }, { label: stack.name, onClick: onBack }, { label: res.name }]}>
        <span className={`badge badge-md gap-1.5 bg-base-200 border-0 font-semibold ${st.text}`}><StateDot state={res.state} />{st.label}</span>
      </Header>
      <div className="p-4 space-y-3">
        <Section title="Coolify · ressource"><CoolifyCard status={status} available={coolifyAvailable} only={[res]} /></Section>
        <Section title="Conteneurs de la ressource" count={containers.length}>
          <ul className="space-y-0.5">
            {containers.map((c) => (
              <li key={c.id}>
                <button className="flex items-center gap-2.5 w-full text-left text-sm px-1.5 py-1 rounded-lg hover:bg-base-200" onClick={() => onPick(c.id)}>
                  <span className="grid place-items-center w-7 h-7 rounded-lg bg-white ring-1 ring-base-300 shrink-0"><NodeIcon name={c.name} size={16} /></span>
                  <span className="truncate flex-1" title={c.name}>{c.name}</span>
                </button>
              </li>
            ))}
            {!containers.length && <li className="text-sm text-base-content/60">Aucun conteneur propre à cette ressource.</li>}
          </ul>
        </Section>
        {containers.length > 0 && domainsOf(status).some((d) => services.includes(d.service ?? "")) && (
          <Exposure stackStatus={status} exposed={stack.exposed} available={coolifyAvailable} service={services} internal={[]} />
        )}
      </div>
    </Frame>
  );
}

interface Props {
  model: Model;
  selection: Selection;
  status: Map<string, StackStatus>;
  coolifyAvailable: boolean;
  backups?: BackupsRead;
  onPick: (id: string) => void;
  onClose: () => void;
}

const sevClass = (s: Severity) => (s === "error" ? "alert-error" : s === "warning" ? "alert-warning" : "alert-info");

function Frame({ children }: { children: ReactNode }) {
  return <div className="panel-in flex flex-col min-h-full">{children}</div>;
}

function Header({ title, sub, icon, onClose, onCenter, crumbs, children }: { title: string; sub: string; icon: ReactNode; onClose: () => void; onCenter?: () => void; crumbs?: { label: string; onClick?: () => void }[]; children?: ReactNode }) {
  return (
    <header className="sticky top-0 z-10 bg-base-100/95 backdrop-blur px-4 pt-4 pb-3 border-b border-base-300/70 space-y-2.5">
      {crumbs && (
        <nav className="flex items-center gap-1 text-xs text-base-content/60 min-w-0" aria-label="Fil d'Ariane">
          {crumbs.map((c, i) => (
            <span key={i} className="flex items-center gap-1 min-w-0">
              {i > 0 && <span className="text-base-content/30">›</span>}
              {c.onClick ? <button className="link link-hover truncate max-w-[9rem]" title={c.label} onClick={c.onClick}>{c.label}</button> : <span className="truncate font-medium text-base-content/80 max-w-[9rem]" title={c.label}>{c.label}</span>}
            </span>
          ))}
        </nav>
      )}
      <div className="flex items-start gap-3">
        <span className="grid place-items-center w-12 h-12 rounded-2xl bg-white ring-1 ring-base-300 shadow-sm shrink-0">{icon}</span>
        <div className="min-w-0 flex-1">
          <h2 className="font-bold text-lg leading-tight truncate" title={title}>{title}</h2>
          <div className="text-xs text-base-content/60 truncate" title={sub}>{sub}</div>
        </div>
        {onCenter && <button className="btn btn-ghost btn-sm btn-square" onClick={onCenter} aria-label="Centrer" title="Centrer sur le diagramme"><Crosshair size={16} /></button>}
        <button className="btn btn-ghost btn-sm btn-square" onClick={onClose} aria-label="Fermer" title="Fermer (Échap)"><X size={16} /></button>
      </div>
      {children && <div className="flex flex-wrap gap-1.5">{children}</div>}
    </header>
  );
}

/** Résumé global quand rien n'est sélectionné. */
function Overview({ model, status, coolifyAvailable, onClose, onPick }: Pick<Props, "model" | "status" | "coolifyAvailable" | "onClose" | "onPick">) {
  const states = { running: 0, degraded: 0, stopped: 0, unknown: 0 };
  for (const st of model.stacks.keys()) states[status.get(st)?.state ?? "unknown"]++;
  const vias = { public: 0, tailnet: 0, local: 0 } as Record<string, number>;
  for (const rf of model.flows) vias[rf.flow.via] = (vias[rf.flow.via] ?? 0) + 1;
  const f = model.view.findings;
  const sev = (k: Severity) => f.filter((x) => x.severity === k).length;
  return (
    <Frame>
      <div className="p-4 space-y-4">
        <div className="flex items-start">
          <div className="flex-1">
            <h2 className="font-bold text-lg">Vue d'ensemble</h2>
            <p className="text-xs text-base-content/60">{model.servers.length} serveurs · {model.stacks.size} stacks · {model.flows.length} flux</p>
          </div>
          <button className="btn btn-ghost btn-sm btn-square" onClick={onClose} aria-label="Fermer" title="Fermer"><X size={16} /></button>
        </div>
        <Section title="État Coolify" count={model.stacks.size}>
          {!coolifyAvailable && <p className="text-xs text-warning">Coolify est injoignable : états inconnus.</p>}
          <div className="grid grid-cols-2 gap-2">
            {(Object.keys(states) as (keyof typeof states)[]).map((k) => (
              <div key={k} className="flex items-center gap-2 rounded-lg bg-base-200/60 px-3 py-2">
                <StateDot state={k} />
                <span className="text-xl font-bold leading-none">{states[k]}</span>
                <span className={`text-xs ${STATE_STYLE[k].text}`}>{STATE_STYLE[k].label}</span>
              </div>
            ))}
          </div>
        </Section>
        {(() => {
          const bad = [...model.stacks.values()].map((st) => ({ st, state: status.get(st.id)?.state ?? "unknown" })).filter((x) => x.state !== "running").sort((a, b) => ["stopped", "degraded", "unknown"].indexOf(a.state) - ["stopped", "degraded", "unknown"].indexOf(b.state));
          return bad.length > 0 && (
            <Section title="Stacks à regarder" count={bad.length}>
              {bad.slice(0, 10).map(({ st, state }) => (
                <button key={st.id} className="flex items-center gap-2 w-full text-left text-sm px-1.5 py-1 rounded-lg hover:bg-base-200" onClick={() => onPick(st.id)}>
                  <StateDot state={state} /><span className="truncate flex-1" title={st.id}>{st.id}</span><span className={`text-xs ${STATE_STYLE[state].text}`}>{STATE_STYLE[state].label}</span>
                </button>
              ))}
            </Section>
          );
        })()}
        {(() => {
          const all = [...model.stacks.keys()].flatMap((id) => domainsOf(status.get(id)).map((d) => ({ ...d, id })));
          return (
            <Section title="Domaines exposés" count={all.length} open={all.length > 0 && all.length <= 12}>
              {all.length === 0 && <p className="text-xs text-base-content/60">Coolify ne renvoie aucun domaine{coolifyAvailable ? "" : " (injoignable)"}.</p>}
              {all.map((d) => <a key={d.url} href={d.url} target="_blank" rel="noreferrer noopener" className="flex items-center gap-2 text-sm hover:underline" title={d.id}><Globe size={13} className="text-base-content/50 shrink-0" /><span className="truncate flex-1">{d.host}</span><ExternalLink size={11} className="text-base-content/40" /></a>)}
            </Section>
          );
        })()}
        <Section title="Flux par type" count={model.flows.length}>
          <div className="space-y-1.5">
            {(Object.keys(vias) as (keyof typeof VIA_COLOR)[]).map((v) => (
              <div key={v} className="flex items-center gap-2 text-sm">
                <ViaBadge via={v} /><div className="flex-1 h-1.5 rounded-full bg-base-200 overflow-hidden"><div className="h-full" style={{ width: `${(vias[v] / Math.max(1, model.flows.length)) * 100}%`, background: VIA_COLOR[v] }} /></div><span className="tabular-nums w-6 text-right">{vias[v]}</span>
              </div>
            ))}
          </div>
        </Section>
        <Section title="Constats de cohérence" count={f.length} open={f.length > 0 && f.length < 8}>
          {f.length === 0 ? <p className="text-sm text-success">Aucun constat.</p> : (
            <>
              <div className="flex gap-1.5 text-xs">
                {sev("error") > 0 && <span className="badge badge-error badge-soft">{sev("error")} erreur{sev("error") > 1 ? "s" : ""}</span>}
                {sev("warning") > 0 && <span className="badge badge-warning badge-soft">{sev("warning")} avertissement{sev("warning") > 1 ? "s" : ""}</span>}
                {sev("info") > 0 && <span className="badge badge-info badge-soft">{sev("info")} infos</span>}
              </div>
              {f.slice(0, 6).map((x, i) => <div key={i} className={`alert alert-soft ${sevClass(x.severity)} py-1.5 text-xs`}><TriangleAlert size={13} /><span className="min-w-0"><b>{x.code}</b> · {x.message}</span></div>)}
            </>
          )}
        </Section>
        <p className="text-xs text-base-content/50 leading-relaxed">Cliquez une carte ou un lien pour le détail · double-clic pour déplier une stack · <kbd className="kbd kbd-xs">/</kbd> chercher · <kbd className="kbd kbd-xs">Échap</kbd> désélectionner.</p>
      </div>
    </Frame>
  );
}

export default function DetailPanel({ model, selection, status, coolifyAvailable, backups, onPick, onClose }: Props) {
  const [subUuid, setSubUuid] = useState<string | null>(null);
  const selId = selection?.type === "node" ? selection.id : null;
  // Clic sur un port de carte : ouvre et met en avant la section correspondante.
  const wantedSection = selection?.type === "node" ? selection.section : undefined;
  useEffect(() => {
    if (!wantedSection) return;
    const t = setTimeout(() => {
      const el = document.querySelector<HTMLDetailsElement>(`aside[aria-label="Détail"] details[data-section="${wantedSection}"]`);
      if (!el) return;
      el.open = true;
      el.scrollIntoView({ block: "nearest", behavior: "smooth" });
      el.classList.add("section-flash");
      setTimeout(() => el.classList.remove("section-flash"), 1400);
    }, 80);
    return () => clearTimeout(t);
  }, [wantedSection, selId]);
  useEffect(() => setSubUuid(null), [selId]);
  // Échap remonte d'un niveau (ressource → stack) avant de désélectionner.
  useEffect(() => {
    if (!subUuid) return;
    const h = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); setSubUuid(null); } };
    document.addEventListener("keydown", h, true);
    return () => document.removeEventListener("keydown", h, true);
  }, [subUuid]);
  const subStack = selId ? model.stacks.get(selId) : undefined;
  const subRes = subStack ? status.get(subStack.id)?.resources.find((r) => r.uuid === subUuid) : undefined;
  if (subStack && subRes) return <ResourceView model={model} stack={subStack} status={status.get(subStack.id)} res={subRes} coolifyAvailable={coolifyAvailable} onPick={onPick} onBack={() => setSubUuid(null)} onClose={onClose} />;
  if (selection?.type === "port") return <ConnectorView model={model} sel={selection} status={status} backups={backups} coolifyAvailable={coolifyAvailable} onPick={onPick} onClose={onClose} />;
  if (!selection) return <Overview model={model} status={status} coolifyAvailable={coolifyAvailable} onClose={onClose} onPick={onPick} />;
  if (selection.type === "edge") {
    return (
      <Frame>
        <Header title={selection.title} sub={`${selection.flows.length} flux`} icon={<ArrowLeftRight size={22} className="text-base-content/60" />} onClose={onClose} />
        <div className="p-4 space-y-2.5">
          {selection.source && selection.target && (
            <Section title="Coolify · extrémités du lien"><LinkEnds model={model} source={selection.source} target={selection.target} status={status} onPick={onPick} />{!coolifyAvailable && <p className="text-xs text-warning">Coolify injoignable : états inconnus.</p>}</Section>
          )}
          {selection.flows.map((rf) => (
            <div key={rf.index} className="rounded-lg bg-base-200/50 p-2 space-y-1.5">
              <div className="flex items-center gap-1.5 text-xs font-mono min-w-0">
                <button className="link link-hover truncate" title={rf.flow.de} onClick={() => onPick(endpointTarget(rf.from))}>{rf.flow.de}</button>
                <ArrowRight size={12} className="shrink-0 text-base-content/50" />
                <button className="link link-hover truncate" title={rf.flow.vers} onClick={() => onPick(endpointTarget(rf.to))}>{rf.flow.vers}</button>
              </div>
              <FlowLine rf={rf} />
            </div>
          ))}
        </div>
      </Frame>
    );
  }
  const id = selection.id;
  const stack = model.stacks.get(id);
  const container = model.containers.get(id);
  const { incoming, outgoing, internal } = flowsOf(model, id);
  const findings = model.view.findings.filter((f) => {
    const first = f.subject.split(" → ")[0];
    return stack ? first === id || first.startsWith(`${id}/`) : first === id;
  });
  const stackStatus = stack ? status.get(stack.id) : container ? status.get(container.stack) : undefined;

  let title = id, sub = "", kind: Parameters<typeof NodeIcon>[0]["kind"] = "container", iconName = leaf(id);
  if (stack) { title = stack.name; sub = `Stack · ${stack.server}`; kind = "stack"; iconName = stack.name; }
  else if (container) { title = container.name; sub = `Conteneur · ${container.stack}`; iconName = container.name; }
  else if (id.startsWith("ext:")) { title = model.externals.get(id)?.label ?? id.slice(4); sub = "Extérieur"; kind = "external"; iconName = id.slice(4); }
  else if (id.startsWith("traefik:")) { title = "Traefik"; sub = `Reverse proxy · ${id.slice(8)}`; kind = "traefik"; iconName = "traefik"; }
  else if (id.startsWith("host:")) { title = `Hôte ${id.slice(5)}`; sub = model.servers.find((s) => s.id === id.slice(5))?.host ?? ""; kind = "host"; }
  else if (id.startsWith("srv:")) { title = id.slice(4); sub = `Serveur · ${model.servers.find((s) => s.id === id.slice(4))?.host ?? ""}`; kind = "server"; iconName = title; }

  const st = stackStatus ? STATE_STYLE[stackStatus.state] : STATE_STYLE.unknown;
  return (
    <Frame>
      <Header title={title} sub={container ? containerRole(container.name, container.db) : sub} icon={<NodeIcon name={iconName} stack={stack?.id} kind={kind} size={26} />} onClose={onClose} onCenter={() => onPick(stack?.id ?? container?.id ?? id)}
        crumbs={container ? [
          { label: model.stacks.get(container.stack)?.server ?? "", onClick: () => onPick(`srv:${model.stacks.get(container.stack)?.server}`) },
          { label: leaf(container.stack), onClick: () => onPick(container.stack) },
          { label: container.name },
        ] : stack ? [{ label: stack.server, onClick: () => onPick(`srv:${stack.server}`) }, { label: stack.name }] : undefined}>
        {(stack || container) && <span className={`badge badge-md gap-1.5 bg-base-200 border-0 font-semibold ${st.text}`}><StateDot state={stackStatus?.state ?? "unknown"} />{st.label}</span>}
        {stack?.exposed && <span className="badge badge-md badge-warning badge-soft gap-1"><Globe size={12} />publique</span>}
        {stack?.hasDb && <span className="badge badge-md badge-info badge-soft gap-1"><Database size={12} />base</span>}
        {container?.db && <span className="badge badge-md badge-info badge-soft gap-1"><Database size={12} />{container.db === "stockage" ? "avec stockage" : "sans stockage"}</span>}
      </Header>
      <div className="p-4 space-y-3">
        {(stack || container) && (() => {
          const own = container ? resourceOfContainer(model, stackStatus, container.name) : undefined;
          return (
            <Section title={container ? (own ? "Coolify · ressource du conteneur" : "Coolify · état de la stack") : `Coolify · stack (${stackStatus?.resources.length ?? 0} ressource${(stackStatus?.resources.length ?? 0) > 1 ? "s" : ""})`}>
              {container && !own && <p className="text-xs text-base-content/55 px-0.5">État par stack : Coolify ne distingue pas les conteneurs d'une stack, l'état affiché est celui de <b>{leaf(container.stack)}</b>.</p>}
              {container && own && <p className="text-xs text-base-content/55 px-0.5">Ressource <b>{own.name}</b> qui contient ce conteneur (<span className="font-mono">{own.path}</span>).</p>}
              <CoolifyCard status={stackStatus} available={coolifyAvailable} only={own ? [own] : undefined} onSelect={stack && (stackStatus?.resources.length ?? 0) > 1 ? (r) => setSubUuid(r.uuid) : undefined} />
            </Section>
          );
        })()}
        {!stack && !container && (id.startsWith("srv:") || id.startsWith("traefik:") || id.startsWith("host:")) && (
          <Section title="Coolify · serveur"><ServerSummary model={model} server={id.replace(/^(srv|traefik|host):/, "")} status={status} onPick={onPick} /></Section>
        )}
        {container && <ContainerPorts incoming={incoming} outgoing={outgoing} />}
        {(stack || container) && (stack?.exposed || domainsOf(stackStatus).some((d) => !container || d.service === container.name) || incoming.some((r) => r.flow.via === "public")) && (
          <Exposure stackStatus={stackStatus} exposed={!!stack?.exposed || incoming.some((r) => r.flow.via === "public")} available={coolifyAvailable} service={container?.name}
            internal={[...new Set(incoming.filter((r) => r.flow.via === "public").flatMap((r) => r.flow.ports_internes))]} />
        )}
        {(stack || container) && <BackupSection model={model} id={id} backups={backups} isStack={!!stack} />}
        {(stack || container) && <TransverseSection ports={portsOf(model, id, { backups, status: stackStatus }).filter((p) => p.group === "svc" && p.kind !== "backup")} onPick={onPick} />}
        {stack && (
          <Section title="Conteneurs" count={stack.containers.length}>
            <ul className="space-y-0.5">
              {stack.containers.map((c) => (
                <li key={c.id}>
                  <button className="flex items-center gap-2.5 w-full text-left text-sm px-1.5 py-1 rounded-lg hover:bg-base-200" onClick={() => onPick(c.id)}>
                    <span className="grid place-items-center w-7 h-7 rounded-lg bg-white ring-1 ring-base-300 shrink-0"><NodeIcon name={c.name} size={16} /></span>
                    <span className="truncate flex-1" title={c.name}>{c.name}</span>
                    {c.db && <span className="badge badge-sm badge-info badge-soft gap-1 shrink-0"><Database size={10} />{c.db === "stockage" ? "stockage" : "sans stockage"}</span>}
                  </button>
                </li>
              ))}
              {!stack.containers.length && <li className="text-sm text-base-content/60">Aucun conteneur connu.</li>}
            </ul>
          </Section>
        )}
        {findings.length > 0 && (
          <Section title="Constats" count={findings.length}>
            {findings.map((f, i) => <div key={i} className={`alert alert-soft ${sevClass(f.severity)} py-1.5 text-xs`}><TriangleAlert size={13} /><span className="min-w-0"><b>{f.code}</b> · {f.message}</span></div>)}
          </Section>
        )}
        <Section title="Flux entrants" count={incoming.length}><FlowGroups flows={incoming} dir="in" onPick={onPick} /></Section>
        <Section title="Flux sortants" count={outgoing.length}><FlowGroups flows={outgoing} dir="out" onPick={onPick} /></Section>
        {internal > 0 && <p className="text-xs text-base-content/50 px-1">{internal} flux interne{internal > 1 ? "s" : ""} entre conteneurs de cette stack (visibles au niveau Conteneurs).</p>}
      </div>
    </Frame>
  );
}
