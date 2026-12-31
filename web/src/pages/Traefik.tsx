// Page Traefik : routes déclarées dans cloud-infra (par serveur, exposition), fichiers dynamiques parsés, synchronisation (état, historique, comparaison).
import { EtatVide, PageHero, type TonPastille } from "../components/PageHero";
import { ArrowRight, ChevronRight, Copy, FileX2, FolderOpen, Inbox, RouteOff, CircleCheck, CircleHelp, CircleX, FileCode, FileText, Globe, KeyRound, Layers, Lock, Network, Puzzle, Route, Search, Server, ShieldCheck, TriangleAlert, Workflow } from "lucide-react";
import { useMemo, useState } from "react";
import CarteStack from "../components/CarteStack";
import DrawerRoute from "./traefik/DrawerRoute";
import { accentRoute, type Accent, type Route_ } from "./traefik/route";
import { Handle, MarkerType, type Node, type NodeProps, Position } from "@xyflow/react";
import { ApiError } from "../api";
import FlowCanvas from "../flow/FlowCanvas";
import { layoutDag } from "../flow/layout";
import IconeTooltip from "../components/IconeTooltip";
import StackIcon from "../components/StackIcon";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { ErreurChargement } from "../components/PageErreur";

interface TargetResult { etat: string; erreur?: string; resultat?: { ecrits?: string[]; supprimes?: string[]; inchanges?: string[] } }
interface TraefikOp { id: string; type: string; etat: string; commit?: string; debut: string; fin?: string; cibles: Record<string, TargetResult> }
interface TraefikConfig { variables: Record<string, boolean>; equipe_coolify: string | null; manquant: string[]; complete: boolean; exemple_env: string }
interface DynRouter { nom: string; protocole: string; regle?: string; service?: string; points_entree?: string[]; middlewares?: string[]; tls?: boolean }
interface DynService { nom: string; protocole: string; serveurs: string[]; transport?: string }
interface DynMiddleware { nom: string; protocole: string; type: string; parametres: Record<string, unknown> }
interface DynFile { fichier: string; genre: "yaml" | "autre"; taille: number; erreur?: string; routeurs?: DynRouter[]; services?: DynService[]; middlewares?: DynMiddleware[]; autres?: { section: string; nom: string }[] }
interface Dynamic { present: boolean; racine: string; note?: string; lots?: { lot: string; fichiers: DynFile[] }[] }
interface Depot {
  domaines?: { etat: "lu" | "indisponible"; cause?: string; lu_a?: string; indisponibles?: Record<string, string>; revision?: string | null; composes_illisibles?: Record<string, string>; provenance?: string };
  headscale?: { etat: "lu" | "non_verifiable"; cause?: string; fichier: string };
  serveurs: { serveur: string; routes: Route_[] }[];
  synchronisation: { fichier: string; cibles: string[]; depots?: string[]; refs?: string[]; environnements?: string[]; workflows?: string[]; historique?: number } | null;
  dynamique?: Dynamic;
}
interface Deployed { operation: string; type: string; commit?: string; fin?: string; fichiers: string[]; supprimes: string[] }
interface View {
  actif: boolean; cibles?: string[]; verrou?: { verrou: boolean; id?: string; type?: string; bail?: string }; operations: TraefikOp[];
  configuration?: TraefikConfig; depot?: Depot; deploye?: Record<string, Deployed>; simulation?: { disponible: boolean; raison: string };
}

const get = <T,>(path: string) =>
  fetch(path, { credentials: "same-origin", headers: { "X-Requested-With": "deployer" } }).then(async (r) => {
    if (!r.ok) throw new ApiError(r.status, (await r.json().catch(() => ({}))).message ?? `HTTP ${r.status}`);
    return r.json() as Promise<T>;
  });

/** Pastille d'accès : libellé visible + info-bulle (data-tip, title, aria-label) ; le testId reste celui des anciennes icônes. */
function PastilleInfo({ ton, icon: Icon, label, detail, testId, data, children }: { ton: TonPastille; icon: typeof Globe; label: string; detail?: string; testId?: string; data?: Record<string, string>; children: string }) {
  const text = detail ? `${label} — ${detail}` : label;
  return (
    <span className="ui-pastille tooltip tooltip-top" data-ton={ton} data-tip={text} title={text} aria-label={text} role="img" data-testid={testId}
      {...Object.fromEntries(Object.entries(data ?? {}).map(([k, v]) => [`data-${k}`, v]))}><Icon size={12} aria-hidden />{children}</span>
  );
}

/** Indicateurs d'accès d'une route : réseau, authentification OIDC, DNS Headscale, middlewares (pastilles colorées avec info-bulles). */
function Acces({ r }: { r: Route_ }) {
  return (
    <span className="inline-flex flex-wrap items-center gap-1.5" data-testid="acces" data-reseau={r.reseau} data-auth={r.auth}>
      {r.acces === "inconnu"
        ? <PastilleInfo ton="warn" icon={CircleHelp} label="Accès inconnu" detail={r.acces_cause ?? "association ou lecture impossible : la route n'est pas classée publique"} testId="icone-acces-inconnu">Accès inconnu</PastilleInfo>
        : r.reseau === "restreint_vpn"
        ? <PastilleInfo ton="ok" icon={Lock} label="Accès restreint · VPN requis" detail="réservé au réseau Headscale (middleware private-app)" testId="icone-vpn">VPN requis</PastilleInfo>
        : <PastilleInfo ton="warn" icon={Globe} label="Public" detail="aucun middleware d'accès : joignable depuis Internet" testId="icone-public">Public</PastilleInfo>}
      {r.auth === "oidc_forward_auth" && <PastilleInfo ton="primary" icon={KeyRound} label="Authentification OIDC" detail="un middleware forwardAuth (oauth2-proxy, Keycloak) authentifie l'utilisateur par-dessus" testId="icone-oidc">OIDC</PastilleInfo>}
      {r.dns_headscale === true && <PastilleInfo ton="info" icon={Network} label="DNS Headscale présent" detail="le domaine figure dans commun/headscale/ips-tailnet.yaml" testId="icone-dns-ok">DNS</PastilleInfo>}
      {r.dns_headscale === false && <PastilleInfo ton="warn" icon={TriangleAlert} label="DNS Headscale manquant" detail="un domaine en private-app doit figurer dans commun/headscale/ips-tailnet.yaml, puis make dns" testId="icone-dns-manquant">DNS manquant</PastilleInfo>}
      {r.middlewares.length > 0 && <PastilleInfo ton="neutre" icon={Layers} label="Middlewares" detail={r.middlewares.join(", ")}>{`${r.middlewares.length} middleware${r.middlewares.length > 1 ? "s" : ""}`}</PastilleInfo>}
      {r.middlewares_inconnus.map((m) => <PastilleInfo key={m} ton="warn" icon={Puzzle} label={`Middleware non reconnu : ${m}`} detail="affiché tel quel, sans effet sur l'accès">{m}</PastilleInfo>)}
    </span>
  );
}

const opTon = (s: string): TonPastille => (s === "reussi" ? "ok" : s === "echec" ? "bad" : s === "en_cours" ? "info" : "neutre");
const opAccent = (s: string) => (s === "reussi" ? "ui-ok" : s === "echec" ? "ui-erreur" : s === "en_cours" ? "ui-info" : "ui-neutre");

/* ---------- Routes ---------- */
type Filtre = "tous" | "vpn" | "public" | "inconnu" | "examiner";
const FILTRES: [Filtre, string][] = [["tous", "Tous les accès"], ["vpn", "VPN requis"], ["public", "Public"], ["inconnu", "Accès inconnu / non vérifiable"], ["examiner", "À examiner"]];
const correspond = (r: Route_, f: Filtre) =>
  f === "tous" ? true
    : f === "vpn" ? r.acces === "connu" && r.reseau === "restreint_vpn"
    : f === "public" ? r.acces === "connu" && r.reseau === "public"
    : f === "inconnu" ? r.acces === "inconnu" || r.etat === "non_verifiable"
    : accentRoute(r) === "ui-examiner";

/** Routes d'une stack fusionnées quand elles ont le même accès : une ligne par profil d'accès, avec tous ses domaines. */
interface Fusion { cle: string; routes: Route_[] }
const cleAcces = (r: Route_) => [r.etat, r.acces, r.reseau, r.auth, r.dns_headscale, r.middlewares.join(","), r.middlewares_inconnus.join(","), r.acces_cause ?? ""].join("|");
const fusionner = (routes: Route_[]): Fusion[] => {
  const m = new Map<string, Route_[]>();
  routes.forEach((r) => m.set(cleAcces(r), [...(m.get(cleAcces(r)) ?? []), r]));
  return [...m.entries()].map(([cle, rs]) => ({ cle, routes: rs }));
};
const GRAVITE: Accent[] = ["ui-neutre", "ui-info", "ui-ok", "ui-examiner"];
const pire = (routes: Route_[]): Accent => routes.map(accentRoute).reduce((a, b) => (GRAVITE.indexOf(b) > GRAVITE.indexOf(a) ? b : a), "ui-neutre" as Accent);

/** Ligne d'accès d'une stack : domaines (hôte en gras, chemin atténué) à gauche, accès au centre, détails à droite. */
const MAX_DOMAINES = 4;
/** Teinte stable par serveur (même nom ⇒ même couleur) : pastille, fond d'icône et légende. */
const teinteServeur = (nom: string) => { let h = 0; for (const c of nom) h = (h * 31 + c.charCodeAt(0)) % 360; return h; };
const couleur = (nom: string, l = 55, c = 0.15) => `oklch(${l}% ${c} ${teinteServeur(nom)})`;
function PastilleServeur({ nom }: { nom: string }) {
  return <span className="inline-flex items-center gap-1.5"><span className="inline-block size-2.5 rounded-full" style={{ background: couleur(nom) }} aria-hidden />serveur {nom}</span>;
}

/** Met en évidence le terme recherché dans un texte. */
function Surligne({ texte, q }: { texte: string; q: string }) {
  const i = q ? texte.toLocaleLowerCase().indexOf(q) : -1;
  if (i < 0) return <>{texte}</>;
  return <>{texte.slice(0, i)}<mark className="bg-warning/40 rounded-sm px-0.5 text-inherit">{texte.slice(i, i + q.length)}</mark>{texte.slice(i + q.length)}</>;
}

function BlocRoutes({ f, stack, serveur, ouvrir, q }: { f: Fusion; stack: string; serveur: string; ouvrir: (r: Route_) => void; q: string }) {
  const [deplie, setDeplie] = useState(false);
  const [premiere] = f.routes;
  const visibles = deplie || q ? f.routes : f.routes.slice(0, MAX_DOMAINES);
  const caches = f.routes.length - visibles.length;
  const services = [...new Set(f.routes.flatMap((r) => (r.service ? [r.service] : [])))];
  const ports = [...new Set(f.routes.flatMap((r) => (r.port ? [r.port] : [])))];
  const decoupe = (u: string) => { try { const x = new URL(u); return [x.host, x.pathname === "/" ? "" : x.pathname] as const; } catch { return [u, ""] as const; } };
  return (
    <div className="flex items-start gap-2" data-testid="carte-route">
      <div className="min-w-0 flex-1 space-y-1.5">
        <ul className="space-y-0.5">
          {visibles.map((r, i) => {
            const [hote, chemin] = r.domaine ? decoupe(r.domaine) : ["", ""];
            return (
              <li key={i} className="min-w-0">
                {r.domaine
                  ? <span className="inline-flex items-center gap-1.5 max-w-full">
                      <a href={r.domaine} target="_blank" rel="noreferrer noopener" className="link link-hover break-all" title={`Ouvrir ${r.domaine}`}><span className="font-medium"><Surligne texte={hote} q={q} /></span><span className="text-base-content/55"><Surligne texte={chemin} q={q} /></span></a>
                      <button type="button" className="btn btn-ghost btn-xs btn-square shrink-0 text-base-content/50" onClick={() => void navigator.clipboard?.writeText(r.domaine ?? "")} title="Copier l'adresse" aria-label={`Copier ${r.domaine}`}><Copy size={13} /></button>
                    </span>
                  : <span className="font-medium" data-testid="url-non-renseignee"><TriangleAlert size={13} className="inline mr-1 -mt-0.5" aria-hidden />Domaines non vérifiables{r.acces_cause ? <span className="font-normal text-base-content/70"> : {r.acces_cause}</span> : null}</span>}
              </li>
            );
          })}
        </ul>
        {(caches > 0 || (deplie && f.routes.length > MAX_DOMAINES)) && (
          <button type="button" className="btn btn-ghost btn-xs" onClick={() => setDeplie(!deplie)} aria-expanded={deplie} data-testid="plus-domaines">
            {deplie ? "Réduire la liste" : `+ ${caches} autre${caches > 1 ? "s" : ""} domaine${caches > 1 ? "s" : ""}`}
          </button>
        )}
        <div className="flex flex-wrap items-center gap-1.5 text-xs text-base-content/60">
          <Acces r={premiere} />
          {(services.length > 0 || ports.length > 0) && <>
            {services.map((sv) => <span key={sv} className="inline-flex items-center gap-1"><StackIcon stack={stack} service={sv} server={serveur} size={12} /><span className="font-mono">{sv}</span></span>)}
            {ports.length > 0 && <span>· port{ports.length > 1 ? "s" : ""} <span className="font-mono">{ports.join(", ")}</span></span>}
          </>}
        </div>
      </div>
      <button type="button" className="btn btn-ghost btn-sm btn-square shrink-0" onClick={() => ouvrir(premiere)} aria-haspopup="dialog" title="Voir le détail de l'accès" aria-label={`Détails de la route ${premiere.domaine ?? premiere.stack}`}><ChevronRight size={16} /></button>
    </div>
  );
}

function Routes({ d }: { d: Depot }) {
  const [ouverte, setOuverte] = useState<{ r: Route_; serveur: string }>();
  const [query, setQuery] = useState("");
  const [filtre, setFiltre] = useState<Filtre>("tous");
  const [serveur, setServeur] = useState("tous");
  const dom = d.domaines;
  const bandeau = (
    <div className="space-y-1" data-testid="domaines-source">
      <div role="note" className="alert bg-base-100 border border-base-300 text-sm">
        <CircleHelp size={18} className="shrink-0 text-info" />
        <span>Domaines lus dans Coolify{dom?.lu_a ? <> à {new Date(dom.lu_a).toLocaleTimeString("fr-FR")}</> : null} ; accès d'après les labels des compose du dépôt{dom?.revision ? <> (révision <code>{dom.revision}</code>)</> : null}, configuration déclarée : le routage effectivement déployé n'est pas vérifié. Les stacks sans domaine configuré ne sont pas listées.</span>
      </div>
      {dom?.etat === "indisponible" && <p role="alert" className="alert alert-warning text-sm" data-testid="domaines-indisponibles"><TriangleAlert size={16} aria-hidden />Domaines non vérifiables : {dom.cause}</p>}
      {Object.entries(dom?.indisponibles ?? {}).map(([t, c]) => <p key={t} role="alert" className="alert alert-warning text-sm" data-testid="equipe-indisponible"><TriangleAlert size={16} aria-hidden />Équipe Coolify « {t} » non lue ({c}) : ses domaines sont non vérifiables, pas absents.</p>)}
      {Object.entries(dom?.composes_illisibles ?? {}).map(([t, c]) => <p key={t} role="alert" className="alert alert-warning text-sm"><TriangleAlert size={16} aria-hidden />Compose de {t} illisible : {c}</p>)}
      {d.headscale?.etat === "non_verifiable" && <p role="alert" className="alert alert-warning text-sm" data-testid="headscale-non-verifiable"><TriangleAlert size={16} aria-hidden />DNS Headscale non vérifiable : {d.headscale.cause}</p>}
    </div>
  );
  const toutes = useMemo(() => d.serveurs.flatMap((s) => s.routes.map((r) => ({ r, serveur: s.serveur }))), [d.serveurs]);
  const groupes = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    // Comme la page Images Docker : une stack `serveur/parent/enfant` rejoint le groupe `serveur/parent` ; les autres forment leur groupe.
    const parentOf = (stack: string) => { const p = stack.split("/"); return p.length >= 3 ? p.slice(0, -1).join("/") : stack; };
    const par = new Map<string, { serveur: string; subs: Map<string, Route_[]> }>();
    for (const { r, serveur: sv } of toutes) {
      if (serveur !== "tous" && sv !== serveur) continue;
      if (!correspond(r, filtre)) continue;
      if (q && !`${r.stack} ${r.service ?? ""} ${r.domaine ?? ""} ${r.ressource ?? ""}`.toLocaleLowerCase().includes(q)) continue;
      const cle = parentOf(r.stack);
      const g = par.get(cle) ?? { serveur: sv, subs: new Map() };
      g.subs.set(r.stack, [...(g.subs.get(r.stack) ?? []), r]);
      par.set(cle, g);
    }
    const examiner = (g: { subs: Map<string, Route_[]> }) => [...g.subs.values()].flat().filter((r) => accentRoute(r) === "ui-examiner").length;
    return [...par.entries()]
      .map(([cle, g]) => [cle, { serveur: g.serveur, sections: [...g.subs.entries()].sort((x, y) => x[0].localeCompare(y[0])), routes: [...g.subs.values()].flat() }] as const)
      .sort((x, y) => examiner({ subs: new Map(y[1].sections) }) - examiner({ subs: new Map(x[1].sections) }) || x[0].localeCompare(y[0]));
  }, [toutes, query, filtre, serveur]);
  const nExaminer = toutes.filter(({ r }) => accentRoute(r) === "ui-examiner").length;
  const nVpn = toutes.filter(({ r }) => correspond(r, "vpn")).length;
  return (
    <div className="space-y-4" data-testid="routes">
      {bandeau}
      <div className="flex flex-wrap gap-2 text-sm items-center">
        <span className="badge badge-outline">{toutes.length} route{toutes.length === 1 ? "" : "s"}</span>
        <span className="badge badge-ghost">{nVpn} VPN requis</span>
        <span className={`badge ${nExaminer ? "badge-warning" : "badge-success"}`}>{nExaminer} à examiner</span>
      </div>
      <div className="flex flex-wrap gap-2">
        <label className="input input-bordered input-sm flex items-center gap-2 min-w-64">
          <Search size={15} className="text-base-content/50" />
          <input aria-label="Rechercher une route" placeholder="Stack, service ou domaine" value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
        <select className="select select-bordered select-sm" aria-label="Filtrer par accès" value={filtre} onChange={(e) => setFiltre(e.target.value as Filtre)}>
          {FILTRES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
        </select>
        <select className="select select-bordered select-sm" aria-label="Filtrer par serveur" value={serveur} onChange={(e) => setServeur(e.target.value)}>
          <option value="tous">Tous les serveurs</option>
          {d.serveurs.map((s) => <option key={s.serveur} value={s.serveur}>{s.serveur}</option>)}
        </select>
        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Légende des serveurs" data-testid="legende-serveurs">
          {d.serveurs.map((s) => (
            <button key={s.serveur} type="button" className={`btn btn-xs ${serveur === s.serveur ? "btn-active" : "btn-ghost"} gap-1.5`} aria-pressed={serveur === s.serveur}
              onClick={() => setServeur(serveur === s.serveur ? "tous" : s.serveur)} title={`Filtrer sur ${s.serveur}`}>
              <span className="inline-block size-2.5 rounded-full" style={{ background: couleur(s.serveur) }} aria-hidden />{s.serveur}
            </button>
          ))}
        </div>
      </div>
      {groupes.length ? (
        <div className="columns-1 lg:columns-2 2xl:columns-3 gap-4" data-testid="grille-stacks">
          {groupes.map(([stack, g]) => {
            const [server, ...rest] = stack.split("/");
            const aExaminer = pire(g.routes) === "ui-examiner";
            return (
              <div key={stack} className="mb-4 break-inside-avoid">
                <CarteStack id={stack} testId="carte-stack" diagramme={stack}
                  icone={<span className="grid place-items-center size-12 rounded-2xl" style={{ background: couleur(server, 94, 0.04), boxShadow: `inset 0 0 0 2px ${couleur(server, 75, 0.1)}` }}><StackIcon stack={stack} service={g.routes[0].service ?? undefined} server={server} size={26} /></span>}
                  titre={rest.length ? rest.join("/") : stack} sousTitre={<><PastilleServeur nom={server} /> · {g.routes.length} route{g.routes.length > 1 ? "s" : ""}</>}
                  alerte={aExaminer}
                  corps={<div className="space-y-3">{g.sections.map(([sub, rs]) => (
                    <div key={sub} data-testid="sous-stack" className="space-y-2">
                      {sub !== stack && <div className="text-sm font-medium border-b border-base-300/70 pb-1" data-testid="intertitre-sous-stack">{sub.slice(stack.length + 1)}</div>}
                      <div className="divide-y divide-base-300/70">
                        {fusionner(rs).map((f) => <div key={f.cle} className="py-2.5 first:pt-0 last:pb-0"><BlocRoutes q={query.trim().toLocaleLowerCase()} f={f} stack={sub} serveur={g.serveur} ouvrir={(r) => setOuverte({ r, serveur: g.serveur })} /></div>)}
                      </div>
                    </div>))}</div>} />
              </div>
            );
          })}
        </div>
      ) : (
        <EtatVide icon={RouteOff} titre={toutes.length ? "Aucune route ne correspond aux filtres" : "Aucune route trouvée"}>
          {toutes.length ? <button className="btn btn-ghost btn-sm" onClick={() => { setQuery(""); setFiltre("tous"); setServeur("tous"); }}>Effacer les filtres</button>
            : <>Aucun domaine Coolify rattaché à une stack du dépôt{dom?.etat === "indisponible" || Object.keys(dom?.indisponibles ?? {}).length ? " (lecture incomplète : voir ci-dessus)" : ""}.</>}
        </EtatVide>
      )}
      {ouverte && <DrawerRoute route={ouverte.r} serveur={ouverte.serveur} onClose={() => setOuverte(undefined)} />}
    </div>
  );
}

/* ---------- Fichiers dynamiques ---------- */
type SyncState = "ok" | "absent" | "aucune";
const syncOf = (file: string, target: string, dep: Record<string, Deployed> | undefined): SyncState => {
  const d = dep?.[target];
  if (!d) return "aucune";
  return d.fichiers.some((f) => f === file || f.endsWith(`/${file}`)) ? "ok" : "absent";
};
function SyncChip({ target, st }: { target: string; st: SyncState }) {
  const m = st === "ok" ? { i: CircleCheck, t: "ok" as const, l: "Synchronisé", d: "présent dans la dernière synchronisation réussie" }
    : st === "absent" ? { i: CircleX, t: "warn" as const, l: "À synchroniser", d: "absent de la dernière synchronisation réussie de cette cible" }
    : { i: CircleHelp, t: "muted" as const, l: "Inconnu", d: "aucune synchronisation reçue pour cette cible" };
  return <span className="inline-flex items-center gap-1 text-xs"><span className="font-mono">{target}</span><IconeTooltip icon={m.i} tone={m.t} label={`${target} : ${m.l}`} detail={m.d} data={{ sync: st }} /></span>;
}

const KV = ({ o }: { o: Record<string, unknown> }) => (
  <dl className="text-xs grid grid-cols-[auto_1fr] gap-x-2">{Object.entries(o).map(([k, v]) => <><dt key={`k${k}`} className="text-base-content/60">{k}</dt><dd key={`v${k}`} className="font-mono break-all">{typeof v === "string" ? v : JSON.stringify(v)}</dd></>)}</dl>
);

function FileCard({ f, targets, dep }: { f: DynFile; targets: string[]; dep?: Record<string, Deployed> }) {
  const [open, setOpen] = useState(false);
  const n = (f.routeurs?.length ?? 0) + (f.services?.length ?? 0) + (f.middlewares?.length ?? 0);
  return (
    <div className={`border border-base-300 bg-base-100 p-3 space-y-2 ui-carte ui-entree ${f.erreur ? "ui-erreur" : f.genre === "yaml" ? "ui-ok" : "ui-neutre"}`} data-testid="fichier-dynamique">
      <div className="flex flex-wrap items-center gap-2">
        {f.genre === "yaml" ? <FileCode size={16} className="text-primary" /> : <FileText size={16} className="text-base-content/60" />}
        <span className="font-mono text-sm font-medium">{f.fichier}</span>
        <span className="text-xs text-base-content/60">{f.taille} o</span>
        {f.genre === "yaml" && !f.erreur && <span className="inline-flex flex-wrap gap-1"><span className="ui-pastille" data-ton="primary"><Route size={11} />{f.routeurs?.length ?? 0} routeur(s)</span><span className="ui-pastille" data-ton="info"><Server size={11} />{f.services?.length ?? 0} service(s)</span><span className="ui-pastille" data-ton="neutre"><ShieldCheck size={11} />{f.middlewares?.length ?? 0} middleware(s)</span></span>}
        <span className="ml-auto flex flex-wrap gap-1">{targets.map((t) => <SyncChip key={t} target={t} st={syncOf(f.fichier, t, dep)} />)}</span>
      </div>
      {f.genre === "autre" && <p className="text-xs text-base-content/60">Fichier non YAML (certificat ou autre) : contenu non affiché, écrit tel quel par la synchronisation.</p>}
      {f.erreur && <p className="text-sm font-medium flex items-center gap-1.5"><span className="ui-pastille" data-ton="bad"><FileX2 size={12} />YAML illisible</span>{f.erreur}</p>}
      {n > 0 && (
        <>
          <button type="button" className="btn btn-ghost btn-xs" onClick={() => setOpen(!open)}>{open ? "Masquer le détail" : "Voir le détail"}</button>
          {open && (
            <div className="grid gap-4 lg:grid-cols-3">
              <div className="space-y-2"><h4 className="text-sm font-semibold">Routeurs</h4>{f.routeurs?.map((r) => (
                <div key={r.nom} className="rounded-lg bg-base-200/60 p-2 text-sm"><div className="font-medium flex items-center gap-1"><Route size={14} />{r.nom}</div><KV o={{ règle: r.regle ?? "", service: r.service ?? "", entrées: (r.points_entree ?? []).join(", "), middlewares: (r.middlewares ?? []).join(", "), tls: r.tls ? "oui" : "non" }} /></div>
              ))}</div>
              <div className="space-y-2"><h4 className="text-sm font-semibold">Services</h4>{f.services?.map((s) => (
                <div key={s.nom} className="rounded-lg bg-base-200/60 p-2 text-sm"><div className="font-medium flex items-center gap-1"><Server size={14} />{s.nom}</div><KV o={{ serveurs: s.serveurs.join(", "), ...(s.transport ? { transport: s.transport } : {}) }} /></div>
              ))}</div>
              <div className="space-y-2"><h4 className="text-sm font-semibold">Middlewares</h4>{f.middlewares?.map((m) => (
                <div key={m.nom} className="rounded-lg bg-base-200/60 p-2 text-sm"><div className="font-medium flex items-center gap-1"><ShieldCheck size={14} />{m.nom} <span className="ui-pastille" data-ton="neutre">{m.type}</span></div><KV o={m.parametres} /></div>
              ))}</div>
            </div>
          )}
        </>
      )}
    </div>
  );
}

/** Graphe routeur → service → serveur d'un lot, avec le module de flow partagé. */
function DynNode({ data }: NodeProps) {
  const d = data as { kind: "router" | "service" | "upstream"; label: string; sub?: string };
  const tone = d.kind === "router" ? "border-primary" : d.kind === "service" ? "border-info" : "border-base-300";
  return (
    <div className={`h-full w-full rounded-lg border-2 bg-base-100 px-2 py-1 ${tone}`} data-testid="noeud-dynamique">
      <Handle type="target" position={Position.Left} style={{ opacity: 0 }} isConnectable={false} />
      <Handle type="source" position={Position.Right} style={{ opacity: 0 }} isConnectable={false} />
      <div className="text-xs font-medium truncate flex items-center gap-1" title={d.label}>{d.kind !== "upstream" && <StackIcon stack={d.label.split("@")[0]} size={14} />}{d.label}</div>
      {d.sub && <div className="text-[11px] text-base-content/60 truncate" title={d.sub}>{d.sub}</div>}
    </div>
  );
}
const dynTypes = { dyn: DynNode };
function lotGraph(files: DynFile[]) {
  type N = { id: string; kind: "router" | "service" | "upstream"; label: string; sub?: string };
  const ns = new Map<string, N>(); const es: [string, string][] = [];
  for (const f of files) {
    for (const r of f.routeurs ?? []) ns.set(`r:${r.nom}`, { id: `r:${r.nom}`, kind: "router", label: r.nom, sub: r.regle });
    for (const s of f.services ?? []) {
      ns.set(`s:${s.nom}`, { id: `s:${s.nom}`, kind: "service", label: s.nom });
      for (const u of s.serveurs) { ns.set(`u:${u}`, { id: `u:${u}`, kind: "upstream", label: u }); es.push([`s:${s.nom}`, `u:${u}`]); }
    }
    for (const r of f.routeurs ?? []) if (r.service) { const t = r.service.split("@")[0]; if (!ns.has(`s:${t}`)) ns.set(`s:${t}`, { id: `s:${t}`, kind: "service", label: r.service, sub: "défini ailleurs" }); es.push([`r:${r.nom}`, `s:${t}`]); }
  }
  const items = [...ns.values()].map((n) => ({ id: n.id, w: 210, h: 46 }));
  const lay = layoutDag(items, es, { nodesep: 14, ranksep: 70 });
  const nodes: Node[] = [...ns.values()].map((n) => ({ id: n.id, type: "dyn", position: lay.pos.get(n.id)!, width: 210, height: 46, data: n }));
  const edges = es.map(([a, b]) => ({ id: `${a}>${b}`, source: a, target: b, type: "smoothstep", markerEnd: { type: MarkerType.ArrowClosed }, style: { strokeWidth: 1.5 } }));
  return { nodes, edges, height: Math.min(560, Math.max(220, lay.h + 60)) };
}

function Dynamique({ d, targets, dep }: { d?: Dynamic; targets: string[]; dep?: Record<string, Deployed> }) {
  const [view, setView] = useState<"fichiers" | "graphe">("fichiers");
  const [sel, setSel] = useState<string>("");
  const lots = d?.lots ?? [];
  const lot = lots.find((l) => l.lot === sel) ?? lots[0];
  const g = useMemo(() => (lot ? lotGraph(lot.fichiers) : null), [lot]);
  if (!d?.present) return <EtatVide icon={FolderOpen} titre="Aucun fichier dynamique" testId="dynamique-absent">{d?.note ?? "Aucun fichier dynamique Traefik dans le dépôt."}</EtatVide>;
  return (
    <div className="space-y-7" data-testid="dynamique">
      <p className="text-sm text-base-content/70">Fichiers de <code>{d.racine}</code>, tels que lus dans le dépôt (lecture seule). Le lot <code>commun</code> vise toutes les cibles ; les autres lots, la cible du même nom. Les valeurs sensibles des middlewares sont masquées.</p>
      <div className="flex flex-wrap items-center gap-2">
        <div role="tablist" className="tabs tabs-box tabs-sm">{lots.map((l) => <button key={l.lot} role="tab" type="button" className={`tab ${l.lot === lot?.lot ? "tab-active" : ""}`} onClick={() => setSel(l.lot)}>{l.lot} <span className="badge badge-xs ml-1">{l.fichiers.length}</span></button>)}</div>
        <div className="join ml-auto">
          <button type="button" className={`btn btn-xs join-item ${view === "fichiers" ? "btn-active" : ""}`} onClick={() => setView("fichiers")}><FileCode size={12} /> Fichiers</button>
          <button type="button" className={`btn btn-xs join-item ${view === "graphe" ? "btn-active" : ""}`} onClick={() => setView("graphe")}><Workflow size={12} /> Routeurs → services</button>
        </div>
      </div>
      {lot && view === "fichiers" && <div className="space-y-6">{lot.fichiers.map((f) => <FileCard key={f.fichier} f={f} targets={lot.lot === "commun" ? targets : [lot.lot]} dep={dep} />)}</div>}
      {lot && view === "graphe" && g && (g.nodes.length ? <FlowCanvas nodes={g.nodes} edges={g.edges} nodeTypes={dynTypes} height={g.height} minimap={false} /> : <EtatVide icon={Inbox} titre="Lot vide">Aucun routeur ni service dans ce lot.</EtatVide>)}
    </div>
  );
}

/* ---------- Synchronisation ---------- */
function ConfigCard({ c, actif }: { c?: TraefikConfig; actif: boolean }) {
  if (!c) return null;
  return (
    <div className={`border border-base-300 bg-base-100 p-4 space-y-2 ui-carte ui-entree ${c.complete && actif ? "ui-ok" : "ui-examiner"}`} data-testid="traefik-config">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="font-semibold">Synchronisation Traefik</h2>
        {c.complete && actif ? <span className="ui-pastille" data-ton="ok"><CircleCheck size={12} />configurée</span> : <span className="ui-pastille" data-ton="warn"><TriangleAlert size={12} />non configurée</span>}
      </div>
      {c.complete ? <p className="text-sm text-base-content/70">Variables réglées{c.equipe_coolify ? ` (équipe Coolify ${c.equipe_coolify})` : ""}.</p> : (
        <>
          <p className="text-sm">Il manque : {c.manquant.map((m) => <code key={m} className="ui-pastille mr-1 font-mono" data-ton="warn">{m}</code>)}</p>
          <p className="text-sm text-base-content/70">Exemple pour <code>.env.local</code> (valeurs à remplacer ; ne jamais commiter le jeton) :</p>
          <pre className="bg-neutral text-neutral-content rounded-box p-3 text-xs overflow-x-auto">{c.exemple_env}</pre>
        </>
      )}
    </div>
  );
}

function Sync({ v }: { v: View }) {
  const sync = v.depot?.synchronisation;
  const targets = sync?.cibles ?? v.cibles ?? [];
  return (
    <div className="ui-sections" data-testid="synchro">
      <ConfigCard c={v.configuration} actif={v.actif} />
      <div className="grid gap-6 md:grid-cols-2">
        <div className="border border-base-300 bg-base-100 p-4 space-y-2 ui-carte ui-neutre">
          <h3 className="font-semibold">Cibles</h3>
          {targets.length === 0 && <p className="text-sm text-base-content/70">Aucune cible connue.</p>}
          {targets.map((t) => {
            const d = v.deploye?.[t];
            return (
              <div key={t} className="rounded-lg bg-base-200/60 px-2.5 py-2 text-sm" data-testid="cible">
                <div className="flex items-center gap-2"><Server size={14} /><span className="font-mono">{t}</span>{d ? <span className="ui-pastille" data-ton="ok"><CircleCheck size={12} />synchronisée</span> : <span className="ui-pastille" data-ton="neutre"><CircleHelp size={12} />aucune synchronisation reçue</span>}</div>
                {d && <div className="text-xs text-base-content/70">Dernière réussie : {d.fin ? fmtDate(d.fin) : ""} · commit <code>{d.commit?.slice(0, 7)}</code> · {d.fichiers.length} fichier(s){d.supprimes.length ? ` · ${d.supprimes.length} supprimé(s)` : ""}</div>}
              </div>
            );
          })}
          <p className="text-xs text-base-content/60">Verrou : {v.verrou?.verrou ? <span className="ui-pastille" data-ton="warn"><Lock size={12} />{v.verrou.type} {v.verrou.id}</span> : "libre"}</p>
        </div>
        <div className="border border-base-300 bg-base-100 p-4 space-y-2 ui-carte ui-info">
          <h3 className="font-semibold">Prochaine synchronisation</h3>
          {v.simulation && !v.simulation.disponible && <p className="text-sm" data-testid="simulation">Diff non disponible : {v.simulation.raison}.</p>}
          {sync && (
            <div className="text-sm space-y-1">
              <div>Configuration <code>{sync.fichier}</code></div>
              {sync.depots && <div>Dépôts : {sync.depots.join(", ")} · refs : {sync.refs?.join(", ")}</div>}
              {sync.environnements && <div>Environnements GitHub : {sync.environnements.join(", ")}</div>}
              {sync.workflows && <div className="break-all">Workflows : {sync.workflows.join(", ")}</div>}
            </div>
          )}
        </div>
      </div>
      <section className="space-y-4">
        <h3 className="font-semibold">Historique</h3>
        {v.operations.length === 0 && <EtatVide icon={Inbox} titre="Aucune synchronisation enregistrée">Les opérations apparaissent ici quand le workflow du dépôt appelle le proxy.</EtatVide>}
        <div className="grid gap-5 md:grid-cols-2">
          {v.operations.map((o) => (
            <div key={o.id} className={`border border-base-300 bg-base-100 p-3 space-y-1 ui-carte ui-entree ${opAccent(o.etat)}`} data-testid="operation">
              <div className="flex flex-wrap items-center gap-2"><span className="ui-pastille" data-ton={opTon(o.etat)}>{o.etat}</span><span className="ui-pastille" data-ton="neutre">{o.type}</span><span className="font-mono text-xs">{o.id}</span></div>
              <div className="text-xs text-base-content/70">{fmtDate(o.debut)}{o.fin ? ` → ${fmtDate(o.fin)}` : ""}{o.commit ? ` · commit ${o.commit.slice(0, 7)}` : ""}</div>
              {Object.entries(o.cibles).map(([c, r]) => (
                <div key={c} className="text-sm flex flex-wrap items-center gap-2"><ArrowRight size={12} /><span className="font-mono">{c}</span><span className="ui-pastille" data-ton={opTon(r.etat)}>{r.etat}</span>
                  {r.resultat && <span className="text-xs text-base-content/60">{(r.resultat.ecrits?.length ?? 0)} écrit(s) · {(r.resultat.inchanges?.length ?? 0)} inchangé(s) · {(r.resultat.supprimes?.length ?? 0)} supprimé(s)</span>}
                  {r.erreur && <span className="text-xs font-medium">{r.erreur}</span>}</div>
              ))}
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}

type Tab = "routes" | "dynamique" | "synchro";
export default function TraefikPage() {
  const v = useAsync(() => get<View>("/api/traefik"), [], (d) => (d?.operations.some((o) => o.etat === "en_cours") ? 2000 : null));
  const [tab, setTab] = useState<Tab>("routes");
  if (v.error) return <ErreurChargement erreur={v.error} reload={v.reload} />;
  if (!v.data) return <span className="loading loading-spinner" />;
  const d = v.data;
  const nRoutes = d.depot?.serveurs.reduce((n, s) => n + s.routes.length, 0) ?? 0;
  const nFiles = d.depot?.dynamique?.lots?.reduce((n, l) => n + l.fichiers.length, 0) ?? 0;
  const targets = d.depot?.synchronisation?.cibles ?? d.cibles ?? [];
  const tabs: [Tab, string, number | null][] = [["routes", "Routes", nRoutes], ["dynamique", "Fichiers dynamiques", nFiles], ["synchro", "Synchronisation", d.operations.length]];
  return (
    <div className="space-y-4">
      <PageHero icon={Route} titre="Traefik" sousTitre="Routes déclarées, fichiers dynamiques et synchronisation du proxy.">
        {d.actif && d.configuration?.complete
          ? <IconeTooltip icon={CircleCheck} tone="ok" size={20} label="Synchronisation configurée" detail="les variables DEPLOY_TRAEFIK_* sont réglées" testId="synchro-ok" sens="bottom" />
          : <IconeTooltip icon={TriangleAlert} tone="warn" size={20} label="Synchronisation non configurée" detail="voir l'onglet Synchronisation pour les variables manquantes" testId="synchro-ko" sens="bottom" />}
      </PageHero>
      <div role="tablist" className="tabs tabs-border">
        {tabs.map(([k, l, n]) => <button key={k} role="tab" type="button" data-testid={`onglet-${k}`} className={`tab gap-1.5 ${tab === k ? "tab-active" : ""}`} onClick={() => setTab(k)}>{l}{n !== null && <span className="ui-pastille" data-ton={tab === k ? "primary" : "neutre"}>{n}</span>}</button>)}
      </div>
      {tab === "routes" && (d.depot ? <Routes d={d.depot} /> : <EtatVide icon={FolderOpen} titre="Dépôt non configuré">Dépôt cloud-infra non configuré (<code>CLOUD_INFRA_DIR</code>).</EtatVide>)}
      {tab === "dynamique" && <Dynamique d={d.depot?.dynamique} targets={targets} dep={d.deploye} />}
      {tab === "synchro" && <Sync v={d} />}
    </div>
  );
}
