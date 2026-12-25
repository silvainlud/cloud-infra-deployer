import type { BackupJob, BackupsView, HcState } from "../types";
import type { Model, ResolvedFlow } from "./model";
import type { Via } from "../types";
import type { Rect } from "./layout";
import { domainsOf, type StackStatus } from "./status";

/** Famille d'un port : entrées (gauche), sorties (droite) ou service transverse (bord bas). */
export type PortGroup = "in" | "out" | "svc";
export type PortKind = "http" | "tailnet" | "local" | "internet" | "sso" | "logs" | "backup" | "vpn";
export type PortTone = "ok" | "warn" | "bad" | "info" | "muted";

/** Une poignée typée : correspond toujours à une donnée réelle (flux de reseau.yaml, exposition Coolify, job de sauvegarde). */
export interface Port {
  key: string; group: PortGroup; kind: PortKind;
  count: number; tone: PortTone;
  /** Libellé court de l'infobulle (une ligne par élément derrière le port). */
  title: string; lines: string[];
  /** Flux du port, pour mettre ses liens en avant. */
  flows: ResolvedFlow[];
  /** Section du panneau à ouvrir au clic. */
  section: "Exposition" | "Flux entrants" | "Flux sortants" | "Sauvegarde" | "Services transverses";
  tool?: "databasus" | "zerobyte";
}

const HC_RANK: Record<HcState, number> = { up: 0, new: 1, paused: 1, unknown: 2, late: 3, down: 4 };
const toneOf = (s: HcState): PortTone => (s === "up" ? "ok" : s === "late" ? "warn" : s === "down" ? "bad" : "muted");
export const HC_LABEL: Record<HcState, string> = { up: "à l'heure", late: "en retard", down: "en échec", new: "jamais pingué", paused: "en pause", unknown: "état inconnu" };

/** `<serveur>/<stack>#<service>[:chemin]` → identifiant de conteneur `<serveur>/<stack>/<service>`. */
const sourceContainer = (src: string) => src.replace(/:.*$/, "").replace("#", "/");
const stackOfSource = (src: string) => src.split("#")[0].split("/").slice(0, 2).join("/");

/** Jobs de sauvegarde d'une stack (toutes ses sources) ou d'un conteneur (sa source exacte). */
export function jobsOf(backups: BackupsView | undefined, id: string, isStack: boolean): BackupJob[] {
  if (!backups) return [];
  return backups.jobs.filter((j) => (isStack ? j.sources.some((s) => stackOfSource(s) === id) || j.stack === id : j.sources.some((s) => sourceContainer(s) === id)));
}

const VIA_KIND: Record<Via, PortKind> = { public: "http", tailnet: "tailnet", local: "local" };
const PORT_TITLE: Record<string, string> = {
  "in:http": "Entrée HTTP (via Traefik)", "in:tailnet": "Entrée tailnet (Headscale)", "in:local": "Entrée réseau Docker local",
  "out:http": "Sortie vers Internet / public", "out:tailnet": "Sortie tailnet (Headscale)", "out:local": "Sortie réseau Docker local",
};
const flowLabel = (rf: ResolvedFlow, dir: "in" | "out") => {
  const other = dir === "in" ? rf.flow.de : rf.flow.vers;
  const ports = rf.flow.ports_internes?.length ? ` · ${rf.flow.ports_internes.join(", ")}` : "";
  return `${dir === "in" ? "←" : "→"} ${other}${ports}`;
};
const nameOf = (ep: string) => ep.split("/")[1] ?? ep;
const isSso = (rf: ResolvedFlow, dir: "in" | "out") => dir === "out" && /keycloak/.test(nameOf(rf.flow.vers)) && !/keycloak/.test(nameOf(rf.flow.de));
const isLogs = (rf: ResolvedFlow, dir: "in" | "out") => /dozzle/.test(nameOf(dir === "in" ? rf.flow.de : rf.flow.vers));

/** Ports d'un nœud (stack ou conteneur) d'après les flux du modèle, les domaines Coolify et les jobs de sauvegarde. Rien n'est inventé : pas de donnée, pas de port. */
export function portsOf(model: Model, id: string, opts: { backups?: BackupsView; status?: StackStatus; hideSvc?: boolean }): Port[] {
  const stack = model.stacks.get(id), c = model.containers.get(id);
  if (!stack && !c) return [];
  const mine = (ep: ResolvedFlow["from"]) => (stack ? ep.stack === id : ep.container === id);
  const flows = model.flows.filter((rf) => mine(rf.from) !== mine(rf.to));
  const ports: Port[] = [];
  const svcFlows = { sso: [] as ResolvedFlow[], logs: [] as ResolvedFlow[] };
  for (const dir of ["in", "out"] as const) {
    const byKind = new Map<PortKind, ResolvedFlow[]>();
    for (const rf of flows.filter((f) => (dir === "in" ? mine(f.to) : mine(f.from)))) {
      if (!opts.hideSvc && isSso(rf, dir)) { svcFlows.sso.push(rf); continue; }
      if (!opts.hideSvc && isLogs(rf, dir)) { svcFlows.logs.push(rf); continue; }
      const k = VIA_KIND[rf.flow.via];
      (byKind.get(k) ?? byKind.set(k, []).get(k)!).push(rf);
    }
    for (const kind of ["http", "tailnet", "local"] as const) {
      const list = byKind.get(kind);
      if (!list?.length) continue;
      const lines = list.map((rf) => flowLabel(rf, dir));
      if (dir === "in" && kind === "http") {
        // Domaines exposés : ce que le visiteur tape, plus utile que le nom de l'origine.
        const doms = domainsOf(opts.status).filter((d) => !c || d.service === c.name).map((d) => d.host + d.path);
        if (doms.length) lines.unshift(...doms.map((d) => `🌐 ${d}`));
      }
      ports.push({
        key: `${dir}:${kind}`, group: dir, kind, count: list.length, tone: kind === "http" ? "warn" : kind === "tailnet" ? "ok" : "muted",
        title: PORT_TITLE[`${dir}:${kind}`], lines, flows: list, section: kind === "http" && dir === "in" ? "Exposition" : dir === "in" ? "Flux entrants" : "Flux sortants",
      });
    }
  }
  if (opts.hideSvc) return ports;
  if (svcFlows.sso.length) ports.push({ key: "svc:sso", group: "svc", kind: "sso", count: svcFlows.sso.length, tone: "info", title: "Authentification SSO (Keycloak)", lines: svcFlows.sso.map((rf) => flowLabel(rf, "out")), flows: svcFlows.sso, section: "Flux sortants" });
  if (svcFlows.logs.length) ports.push({ key: "svc:logs", group: "svc", kind: "logs", count: svcFlows.logs.length, tone: "muted", title: "Logs (Dozzle)", lines: svcFlows.logs.map((rf) => flowLabel(rf, "in")), flows: svcFlows.logs, section: "Services transverses" });
  // VPN : stack reliée au tailnet (flux tailnet, conteneur tailscale-*, ou serveur Headscale lui-même).
  const tsNames = (stack ? stack.containers.map((x) => x.name) : c ? [c.name] : []).filter((n) => /^tailscale/.test(n));
  const tailFlows = flows.filter((rf) => rf.flow.via === "tailnet" && (mine(rf.from) || mine(rf.to)));
  const isHeadscale = /^headscale$/.test(stack?.name ?? "") || /^headscale/.test(c?.name ?? "");
  if (tsNames.length || tailFlows.length || isHeadscale) {
    const role = isHeadscale ? "Serveur Headscale" : tsNames.length ? "Nœud tailnet" : "Client tailnet (flux via Headscale)";
    // Tag Headscale déduit du nom du conteneur (`tailscale-keycloak` → keycloak) : indicatif, Headscale n'est pas interrogé.
    const tags = tsNames.map((n) => n.replace(/^tailscale-?/, "")).filter(Boolean);
    ports.push({
      key: "svc:vpn", group: "svc", kind: "vpn", count: Math.max(tailFlows.length, 1), tone: "ok", title: `VPN · ${role}`,
      lines: [...tsNames.map((n) => `conteneur ${n}`), ...(tags.length ? [`tag Headscale probable : ${tags.join(", ")} (d'après le nom)`] : []), ...tailFlows.map((rf) => flowLabel(rf, mine(rf.to) ? "in" : "out"))],
      flows: tailFlows, section: "Services transverses",
    });
  }
  // Sauvegarde : un port par outil, couleur = pire état Healthchecks de ses jobs.
  const jobs = jobsOf(opts.backups, id, !!stack);
  for (const tool of ["databasus", "zerobyte"] as const) {
    const js = jobs.filter((j) => j.tool === tool);
    if (!js.length) continue;
    const worst = js.map((j) => j.healthcheck.state).reduce((a, b) => (HC_RANK[b] > HC_RANK[a] ? b : a));
    ports.push({
      key: `svc:backup:${tool}`, group: "svc", kind: "backup", tool, count: js.length, tone: toneOf(worst),
      title: `Sauvegarde ${tool === "databasus" ? "Databasus" : "Zerobyte"} · ${HC_LABEL[worst]}`,
      lines: js.map((j) => `${j.nom} · ${j.cron} · ${j.healthcheck.last_ping ? `dernier ping ${new Date(j.healthcheck.last_ping).toLocaleString("fr-FR", { dateStyle: "short", timeStyle: "short" })}` : "aucun ping"} · ${HC_LABEL[j.healthcheck.state]}`),
      flows: [], section: "Sauvegarde",
    });
  }
  return ports;
}

/** Clé du port par lequel un flux sort (`out`) ou entre (`in`) dans une stack. */
export function portKeyOf(rf: ResolvedFlow, dir: "in" | "out", hideSvc: boolean): string {
  if (!hideSvc && isSso(rf, dir)) return "svc:sso";
  if (!hideSvc && isLogs(rf, dir)) return "svc:logs";
  return `${dir}:${VIA_KIND[rf.flow.via]}`;
}

/** Géométrie des poignées : pastilles de 18 px à cheval sur le bord (entrées à gauche, sorties à droite, services en bas). */
export const CHIP = 18, CHIP_GAP = 3;
export function portSlots(frame: Rect, ports: Port[]): Map<string, Rect> {
  const out = new Map<string, Rect>();
  for (const [group, x] of [["in", frame.x - CHIP / 2], ["out", frame.x + frame.w - CHIP / 2]] as const) {
    const list = ports.filter((p) => p.group === group);
    const total = list.length * CHIP + Math.max(0, list.length - 1) * CHIP_GAP;
    list.forEach((p, i) => out.set(p.key, { x, y: frame.y + frame.h / 2 - total / 2 + i * (CHIP + CHIP_GAP), w: CHIP, h: CHIP }));
  }
  ports.filter((p) => p.group === "svc").forEach((p, i) => out.set(p.key, { x: frame.x + 14 + i * (CHIP + CHIP_GAP), y: frame.y + frame.h - CHIP / 2, w: CHIP, h: CHIP }));
  return out;
}
