// Tableau de bord : bilan chiffré (24 h / 7 j), santé du service et du clone, verrous de déploiement, alertes à traiter, activité par
// pipeline, tâches en cours en direct et accès rapides. Tout vient des routes existantes (GET /api/tasks et ses filtres, /api/depot,
// /api/diagram/status, /api/confirmations, /api/conformite/coolify, tâche applications-lecture) : aucun agrégat côté serveur.
// Chaque carte charge ses données seule et affiche sa propre erreur : une source en panne ou une réponse de forme inattendue
// n'emporte pas le reste de la page.
import { LayoutDashboard,
  AlertTriangle, ArrowRight, CheckCircle2, Clock, DatabaseBackup, FileCheck2, GitCommitHorizontal, History, Lock, Network, Package, RefreshCw, Rocket,
  ServerCog, Timer, Waypoints, XCircle,
} from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { api, ApiError, READ_TASKS, searchTasks } from "../api";
import { StatusBadge } from "../components/Badges";
import { ageText, type useDepot } from "../components/DepotFraicheur";
import { Debloquer } from "../components/Debloquer";
import { ErrorBoundary } from "../components/ErrorBoundary";
import { CarteClusters } from "../components/CarteClusters";
import { PageHero } from "../components/PageHero";
import { fmtDate, fmtTime } from "../format";
import { useAsync } from "../hooks";
import { bilan, DAY, execLink, fmtMs, hourly, parPipeline, within, type Bilan } from "../stats";
import type { ApplicationRead, Me, RunSummary, TaskSearch } from "../types";

const EXCLURE = READ_TASKS.join(",");
const SAMPLE = 200;

/** Heure courante rafraîchie chaque seconde tant que `active` : durées « en direct » sans rappeler le serveur. */
function useNow(active: boolean): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    setNow(Date.now());
    if (!active) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [active]);
  return now;
}

function Carte({ titre, icone, actions, erreur, id, children, className = "" }: { titre: string; icone: ReactNode; actions?: ReactNode; erreur?: Error; id: string; children: ReactNode; className?: string }) {
  return (
    <section className={`card bg-base-100 border border-base-300 min-w-0 ui-carte ui-neutre ${className}`} data-testid={`carte-${id}`}>
      <div className="card-body p-4 gap-3">
        <div className="flex items-center justify-between gap-2">
          <h2 className="font-semibold flex items-center gap-2 text-base"><span className="text-base-content/60">{icone}</span>{titre}</h2>
          {actions}
        </div>
        {erreur && <div role="alert" data-testid={`erreur-${id}`} className="alert alert-error alert-soft text-sm py-2">{titre} indisponible : {erreur.message}</div>}
        <ErrorBoundary inline={titre}>{children}</ErrorBoundary>
      </div>
    </section>
  );
}

const Vide = ({ children }: { children: ReactNode }) => <p className="text-sm text-base-content/60">{children}</p>;

// ───────────────────────────── Bilan chiffré ─────────────────────────────

function Chiffre({ label, valeur, to, tone, sous, testid }: { label: string; valeur: ReactNode; to?: string; tone?: string; sous?: ReactNode; testid: string }) {
  const body = (
    <div className={`rounded-box border border-base-300 bg-base-200/50 px-3 py-2 h-full ${to ? "hover:bg-base-200 transition-colors" : ""}`}>
      <div className="text-xs text-base-content/60">{label}</div>
      <div className={`text-2xl font-semibold tabular-nums ${tone ?? ""}`} data-testid={testid}>{valeur}</div>
      {sous && <div className="text-xs text-base-content/60">{sous}</div>}
    </div>
  );
  return to ? <Link to={to} className="block">{body}</Link> : body;
}

function Histogramme({ tasks, now }: { tasks: RunSummary[]; now: number }) {
  const b = hourly(tasks, now), max = Math.max(1, ...b.map((x) => x.ok + x.ko + x.other));
  return (
    <div data-testid="histogramme" role="img" aria-label="Exécutions par heure sur les 24 dernières heures">
      <div className="flex items-end gap-[3px] h-14">
        {b.map((x) => {
          const n = x.ok + x.ko + x.other, h = (n / max) * 100;
          return (
            <div key={x.start} className="flex-1 flex flex-col justify-end h-full" title={`${fmtTime(new Date(x.start).toISOString())} : ${x.ok} réussi(s), ${x.ko} échec(s), ${x.other} autre(s)`}>
              {n === 0 ? <div className="h-px bg-base-content/20" /> : (
                <div className="flex flex-col-reverse rounded-sm overflow-hidden" style={{ height: `${Math.max(h, 8)}%` }}>
                  <div className="bg-success" style={{ flex: x.ok }} /><div className="bg-error" style={{ flex: x.ko }} /><div className="bg-warning" style={{ flex: x.other }} />
                </div>
              )}
            </div>
          );
        })}
      </div>
      <div className="flex justify-between text-[10px] text-base-content/50 mt-1"><span>−24 h</span><span>−12 h</span><span>maintenant</span></div>
    </div>
  );
}

function BilanCarte({ r, semaine, onFenetre, now }: { r: ReturnType<typeof useAsync<TaskSearch>>; semaine: boolean; onFenetre: (s: boolean) => void; now: number }) {
  const tasks = r.data?.taches ?? [];
  const sel = semaine ? tasks : within(tasks, now, DAY);
  const b: Bilan = bilan(sel);
  const tronque = !!r.data && r.data.total > tasks.length;
  const periode = semaine ? "7j" : "24h";
  const lien = (statut?: string) => execLink({ periode, statut });
  return (
    <Carte id="bilan" titre="Bilan" icone={<Clock size={16} />} erreur={r.error}
      actions={
        <div className="join" role="group" aria-label="Fenêtre du bilan">
          {[false, true].map((s) => <button key={String(s)} className={`btn btn-xs join-item ${semaine === s ? "btn-primary" : "btn-outline"}`} aria-pressed={semaine === s} onClick={() => onFenetre(s)} data-testid={s ? "fenetre-7j" : "fenetre-24h"}>{s ? "7 jours" : "24 heures"}</button>)}
        </div>}>
      {r.loading && !r.data ? <span className="loading loading-spinner" /> : r.data && (
        <>
          <div className="grid grid-cols-2 sm:grid-cols-3 xl:grid-cols-5 gap-2">
            <Chiffre testid="bilan-reussis" label="Réussites" valeur={b.succeeded} to={lien("succeeded")} tone="text-success" sous={b.rate === null ? "—" : `${Math.round(b.rate * 100)} % des tâches finies`} />
            <Chiffre testid="bilan-echecs" label="Échecs" valeur={b.failed} to={lien("failed")} tone={b.failed ? "text-error" : ""} />
            <Chiffre testid="bilan-interrompues" label="Interrompues" valeur={b.interrupted} to={lien("interrupted")} tone={b.interrupted ? "text-warning" : ""} />
            <Chiffre testid="bilan-en-cours" label="En cours" valeur={b.running} to={lien("running")} tone={b.running ? "text-info" : ""} />
            <Chiffre testid="bilan-mediane" label="Durée médiane" valeur={fmtMs(b.medianMs)} sous="réussies et en échec" />
          </div>
          {tronque && <p className="text-xs text-base-content/60" data-testid="bilan-tronque">Chiffres calculés sur les {tasks.length} dernières tâches des 7 jours ({r.data.total} au total).</p>}
          <Histogramme tasks={tasks} now={now} />
        </>
      )}
    </Carte>
  );
}

// ───────────────────────────── Santé ─────────────────────────────

function Pastille({ ok, warn }: { ok: boolean; warn?: boolean }) {
  return <span className={`inline-block size-2.5 rounded-full shrink-0 ${ok ? "bg-success" : warn ? "bg-warning" : "bg-error"}`} aria-hidden />;
}
const Ligne = ({ ok, warn, label, children, testid }: { ok: boolean; warn?: boolean; label: string; children: ReactNode; testid?: string }) => (
  <li className="flex items-start gap-2 text-sm" data-testid={testid} data-ok={ok ? "oui" : "non"}><span className="mt-1.5"><Pastille ok={ok} warn={warn} /></span><span className="min-w-0"><span className="font-medium">{label}</span> <span className="text-base-content/70">{children}</span></span></li>
);

function SanteCarte({ depot, service }: { depot: ReturnType<typeof useDepot>; service: Error | undefined }) {
  const coolify = useAsync(api.diagramStatus, [], () => 60000);
  const d = depot.data, r = d?.revision;
  const res = coolify.data?.resources ?? [];
  const mal = res.filter((x) => x.state === "degraded" || x.health === "unhealthy").length;
  const arretes = res.filter((x) => x.state === "stopped").length;
  const illisibles = Object.keys(coolify.data?.unreachable ?? {});
  return (
    <Carte id="sante" titre="Santé" icone={<ServerCog size={16} />} erreur={undefined}>
      <ul className="space-y-2">
        <Ligne testid="sante-service" ok={!service} label="Service">{service ? `les tâches ne répondent pas (${service.message})` : "API joignable, tâches lisibles"}</Ligne>
        {depot.error && !d
          ? <Ligne testid="sante-clone" ok={false} label="Clone cloud-infra">indisponible : {depot.error.message}</Ligne>
          : d && <Ligne testid="sante-clone" ok={!d.perime} label="Clone cloud-infra">
              <GitCommitHorizontal size={13} className="inline -mt-0.5" /> <span className="font-mono">{r?.court ?? "?"}</span>, {ageText(d.age_secondes)}
              {d.perime ? ` : périmé (seuil ${Math.round(d.seuil_secondes / 60)} min), à synchroniser` : ""}
            </Ligne>}
        {coolify.error
          ? <Ligne testid="sante-coolify" ok={false} warn label="Coolify">état indisponible : {coolify.error.message}</Ligne>
          : coolify.data && <Ligne testid="sante-coolify" ok={mal === 0 && illisibles.length === 0} warn={illisibles.length === 0} label="Coolify">
              {res.length} ressources suivies, {res.length - mal - arretes} en service{mal ? `, ${mal} dégradée(s)` : ""}{arretes ? `, ${arretes} arrêtée(s)` : ""}{illisibles.length ? `, équipe(s) illisible(s) : ${illisibles.join(", ")}` : ""}
            </Ligne>}
      </ul>
      <Link to="/diagramme" className="link link-hover text-sm inline-flex items-center gap-1 self-start">Diagramme détaillé <ArrowRight size={14} /></Link>
    </Carte>
  );
}

// ───────────────────────────── Verrous ─────────────────────────────

function VerrousCarte({ me }: { me: Me }) {
  const r = useAsync(async () => {
    try { return await api.applicationsRead(); } catch (e) { if (e instanceof ApiError && (e.status === 403 || e.status === 404)) return null; throw e; }
  }, []);
  const verrous = (r.data?.applications ?? []).filter((a): a is ApplicationRead & { verrou: NonNullable<ApplicationRead["verrou"]> } => !!a.verrou);
  const canUnlock = me.role === "operator";
  return (
    <Carte id="verrous" titre="Verrous de déploiement" icone={<Lock size={16} />} erreur={r.error}
      actions={<button className="btn btn-ghost btn-xs" onClick={r.reload} aria-label="Relire les verrous"><RefreshCw size={14} /></button>}>
      {r.loading && !r.data && !r.error && <span className="loading loading-spinner" />}
      {r.data === null && <Vide>Déploiement d'applications non configuré (pas de ressources.yaml).</Vide>}
      {r.data && !r.data.actif && <Vide>{r.data.raison ?? "Déploiement d'applications inactif."}</Vide>}
      {r.data?.actif && verrous.length === 0 && <p className="text-sm flex items-center gap-2" data-testid="aucun-verrou"><CheckCircle2 size={16} className="text-success" /> Aucun verrou : tous les déploiements sont libres.</p>}
      <ul className="space-y-2">
        {verrous.map((a) => (
          <li key={a.alias} className="flex flex-wrap items-center justify-between gap-2 rounded-box border border-warning/50 bg-warning/10 px-3 py-2" data-testid={`verrou-${a.alias}`}>
            <div className="min-w-0 text-sm">
              <div className="font-medium flex items-center gap-2"><Lock size={14} className="text-warning" />{a.alias}</div>
              <div className="text-base-content/70">tenu par {a.verrou.acteur} depuis {fmtDate(a.verrou.depuis)}{a.verrou.tache && <> · <Link className="link link-primary font-mono" to={`/runs/${a.verrou.tache}`}>{a.verrou.tache}</Link></>}</div>
            </div>
            <Debloquer alias={a.alias} canUnlock={canUnlock} holder={a.verrou.acteur} />
          </li>
        ))}
      </ul>
    </Carte>
  );
}

// ───────────────────────────── Alertes ─────────────────────────────

type Gravite = "error" | "warning" | "info";
interface Alerte { id: string; gravite: Gravite; titre: string; detail?: string; to: string; action: string }
const ICONE: Record<Gravite, ReactNode> = { error: <XCircle size={16} className="text-error" />, warning: <AlertTriangle size={16} className="text-warning" />, info: <AlertTriangle size={16} className="text-info" /> };

function AlertesCarte({ depot, recentes, now }: { depot: ReturnType<typeof useDepot>; recentes: RunSummary[] | undefined; now: number }) {
  const conf = useAsync(api.confirmations, [], () => 60000);
  const liens = useAsync(api.conformiteCoolify, [], () => 60000);
  const suiviLiens = useAsync(api.liensSuivi, [], () => 60000);
  const suiviConf = useAsync(api.confirmationsSuivi, [], () => 60000);
  const alertes: Alerte[] = [];
  const sources: string[] = [];
  const f24 = within(recentes ?? [], now, DAY);
  const echecs = f24.filter((t) => t.status === "failed"), inter = f24.filter((t) => t.status === "interrupted");
  if (echecs.length) alertes.push({ id: "echecs", gravite: "error", titre: `${echecs.length} échec${echecs.length > 1 ? "s" : ""} en 24 h`, detail: echecs.slice(0, 3).map((t) => `${t.pipeline}${t.summary ? ` : ${t.summary}` : ""}`).join(" · "), to: execLink({ statut: "failed", periode: "24h" }), action: "Voir les échecs" });
  if (inter.length) alertes.push({ id: "interrompues", gravite: "warning", titre: `${inter.length} tâche${inter.length > 1 ? "s" : ""} interrompue${inter.length > 1 ? "s" : ""} en 24 h`, detail: "arrêtée(s) par un redémarrage ou un déblocage manuel", to: execLink({ statut: "interrupted", periode: "24h" }), action: "Voir" });
  if (depot.data?.perime) alertes.push({ id: "clone", gravite: "warning", titre: "Clone cloud-infra périmé", detail: `dernière révision lue ${ageText(depot.data.age_secondes)} ; bouton de synchronisation dans la barre du haut`, to: "", action: "" });
  const attente = conf.data?.elements.filter((e) => e.etat === "en_attente").length ?? 0;
  if (attente) alertes.push({ id: "confirmations", gravite: "info", titre: `${attente} élément${attente > 1 ? "s" : ""} à confirmer`, detail: "flux réseau « à confirmer » de cloud-infra", to: "/confirmations", action: "Confirmer" });
  const s = liens.data?.resume, ecarts = s ? s.manquants + s.incoherents + s.illisibles : 0;
  if (ecarts) alertes.push({ id: "liens", gravite: "warning", titre: `${ecarts} stack${ecarts > 1 ? "s" : ""} sans lien Coolify valide`, detail: `${s!.manquants} manquant(s), ${s!.incoherents} incohérent(s), ${s!.illisibles} illisible(s)`, to: "/liens-coolify", action: "Corriger" });
  if (suiviConf.data && suiviConf.data.total > 0) alertes.push({ id: "brouillon-confirmations", gravite: "info", titre: `${suiviConf.data.total} décision${suiviConf.data.total > 1 ? "s" : ""} au brouillon des confirmations`, detail: "à valider puis proposer dans une pull request", to: "/confirmations", action: "Ouvrir" });
  if (suiviLiens.data && suiviLiens.data.total > 0) alertes.push({ id: "brouillon-liens", gravite: "info", titre: `${suiviLiens.data.total} liaison${suiviLiens.data.total > 1 ? "s" : ""} au brouillon des liens Coolify`, detail: "à valider puis proposer dans une pull request", to: "/liens-coolify", action: "Ouvrir" });
  for (const [nom, e] of [["confirmations", conf.error], ["liens Coolify", liens.error], ["brouillon des liens Coolify", suiviLiens.error], ["brouillon des confirmations", suiviConf.error]] as const) if (e) sources.push(`${nom} (${e.message})`);
  const attend = (conf.loading && !conf.data && !conf.error) || (liens.loading && !liens.data && !liens.error);
  return (
    <Carte id="alertes" titre="À traiter" icone={<AlertTriangle size={16} />}
      actions={alertes.length > 0 ? <span className="badge badge-warning" data-testid="nb-alertes">{alertes.length}</span> : undefined}>
      {attend && alertes.length === 0 && <span className="loading loading-spinner" />}
      {!attend && alertes.length === 0 && sources.length === 0 && <p className="text-sm flex items-center gap-2" data-testid="aucune-alerte"><CheckCircle2 size={16} className="text-success" /> Rien ne demande d'action.</p>}
      <ul className="divide-y divide-base-300">
        {alertes.map((a) => (
          <li key={a.id} className="py-2 first:pt-0 flex items-start gap-2" data-testid={`alerte-${a.id}`}>
            <span className="mt-0.5">{ICONE[a.gravite]}</span>
            <div className="min-w-0 grow text-sm"><div className="font-medium">{a.titre}</div>{a.detail && <div className="text-base-content/70 truncate" title={a.detail}>{a.detail}</div>}</div>
            {a.to && <Link to={a.to} className="btn btn-ghost btn-xs shrink-0">{a.action} <ArrowRight size={13} /></Link>}
          </li>
        ))}
      </ul>
      {sources.length > 0 && <p className="text-xs text-base-content/60" data-testid="sources-indisponibles">Sources indisponibles : {sources.join(" ; ")}.</p>}
    </Carte>
  );
}

// ───────────────────────────── En cours / activité / récentes ─────────────────────────────

function EnCoursCarte({ onRunning }: { onRunning: (n: number) => void }) {
  const r = useAsync(() => searchTasks({ statut: "running", exclure: EXCLURE, limit: 20, ordre: "asc" }), [], (v) => (v?.taches.length ? 2000 : 10000));
  const n = r.data?.taches.length ?? 0;
  useEffect(() => { onRunning(n); }, [n, onRunning]);
  const now = useNow(n > 0);
  return (
    <Carte id="en-cours" titre="En cours" icone={<RefreshCw size={16} className={n ? "animate-spin" : ""} />} erreur={r.error}>
      {r.data && n === 0 && <Vide>Aucune tâche en cours.</Vide>}
      <ul className="space-y-2">
        {r.data?.taches.map((t) => (
          <li key={t.id} className="flex items-center justify-between gap-2 text-sm" data-testid="tache-en-cours">
            <div className="min-w-0"><Link className="link link-primary font-medium" to={`/runs/${t.id}`}>{t.pipeline}</Link><div className="text-xs text-base-content/60 truncate">{t.trigger.actor} · démarrée à {fmtTime(t.started_at)}</div></div>
            <span className="badge badge-info gap-1 tabular-nums shrink-0">{fmtMs(Math.max(0, now - new Date(t.started_at).getTime()))}</span>
          </li>
        ))}
      </ul>
    </Carte>
  );
}

function ActiviteCarte({ src, titres, erreur }: { src: RunSummary[] | undefined; titres: Record<string, string>; erreur?: Error }) {
  const a = src ? parPipeline(src) : [];
  return (
    <Carte id="activite" titre="Activité par pipeline (7 j)" icone={<History size={16} />} erreur={erreur} className="lg:col-span-2">
      {src && a.length === 0 && <Vide>Aucune exécution sur les 7 derniers jours.</Vide>}
      {a.length > 0 && (
        <div className="overflow-x-auto">
          <table className="table table-sm">
            <thead><tr><th>Pipeline</th><th className="w-40">Répartition</th><th className="text-right">Tâches</th><th>Dernière</th></tr></thead>
            <tbody>
              {a.map((x) => (
                <tr key={x.pipeline} data-testid="ligne-activite" className="hover:bg-base-200">
                  <td><Link className="link link-hover font-medium" to={execLink({ pipeline: x.pipeline, periode: "7j" })}>{titres[x.pipeline] ?? x.pipeline}</Link>{titres[x.pipeline] && <div className="text-xs font-mono text-base-content/50">{x.pipeline}</div>}</td>
                  <td>
                    <div className="flex h-2 rounded-full overflow-hidden bg-base-300" title={`${x.ok} réussi(s), ${x.ko} échec(s), ${x.other} autre(s)`}>
                      <div className="bg-success" style={{ width: `${(x.ok / x.total) * 100}%` }} /><div className="bg-error" style={{ width: `${(x.ko / x.total) * 100}%` }} /><div className="bg-warning" style={{ width: `${(x.other / x.total) * 100}%` }} />
                    </div>
                  </td>
                  <td className="text-right tabular-nums">{x.total}{x.ko > 0 && <span className="text-error"> · {x.ko} ✗</span>}</td>
                  <td className="whitespace-nowrap"><Link to={`/runs/${x.last.id}`}><StatusBadge status={x.last.status} /></Link></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Carte>
  );
}

function RecentesCarte({ titres }: { titres: Record<string, string> }) {
  const r = useAsync(() => searchTasks({ exclure: EXCLURE, limit: 8 }), [], (v) => (v?.taches.some((t) => t.status === "running") ? 2000 : 30000));
  return (
    <Carte id="recentes" titre="Dernières exécutions" icone={<History size={16} />} erreur={r.error} className="lg:col-span-2"
      actions={<Link to="/executions" className="btn btn-ghost btn-xs" data-testid="toutes-les-executions">Toutes les exécutions <ArrowRight size={13} /></Link>}>
      {r.data?.taches.length === 0 && <Vide>Aucune exécution pour l'instant.</Vide>}
      {r.data && r.data.taches.length > 0 && (
        <div className="overflow-x-auto">
          <table className="table table-sm">
            <tbody>
              {r.data.taches.map((t) => (
                <tr key={t.id} className="hover:bg-base-200" data-testid="ligne-recente">
                  <td className="whitespace-nowrap"><StatusBadge status={t.status} /></td>
                  <td><Link className="link link-hover font-medium" to={`/runs/${t.id}`}>{titres[t.pipeline] ?? t.pipeline}</Link><div className="text-xs text-base-content/60 truncate max-w-md">{t.summary}</div></td>
                  <td className="text-xs text-base-content/70 whitespace-nowrap">{t.trigger.actor}</td>
                  <td className="text-xs text-base-content/70 whitespace-nowrap">{fmtDate(t.started_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Carte>
  );
}

const ACCES: { to: string; label: string; detail: string; icon: typeof Rocket }[] = [
  { to: "/pipelines", label: "Pipelines", detail: "lancer, consulter les entrées", icon: Rocket },
  { to: "/applications", label: "Applications", detail: "changer une version", icon: Package },
  { to: "/sauvegardes", label: "Sauvegardes", detail: "jobs, synchronisation", icon: DatabaseBackup },
  { to: "/traefik", label: "Traefik", detail: "routes et domaines", icon: Waypoints },
  { to: "/crons", label: "Crons", detail: "dernières synchros", icon: Timer },
  { to: "/diagramme", label: "Diagramme", detail: "réseau et état Coolify", icon: Network },
  { to: "/liens-coolify", label: "Liens Coolify", detail: "stacks et ressources Coolify", icon: FileCheck2 },
  { to: "/confirmations", label: "Confirmations", detail: "brouillon et pull request", icon: FileCheck2 },
];

function AccesCarte() {
  return (
    <Carte id="acces" titre="Accès rapides" icone={<ArrowRight size={16} />}>
      <div className="grid grid-cols-2 gap-2">
        {ACCES.map(({ to, label, detail, icon: Icon }) => (
          <Link key={to} to={to} className="flex items-center gap-2 rounded-box border border-base-300 px-3 py-2 hover:bg-base-200 transition-colors" data-testid={`acces-${to.slice(1)}`}>
            <Icon size={18} className="text-primary shrink-0" /><span className="min-w-0"><span className="block text-sm font-medium">{label}</span><span className="block text-xs text-base-content/60 truncate">{detail}</span></span>
          </Link>
        ))}
      </div>
    </Carte>
  );
}

// ───────────────────────────── Page ─────────────────────────────

export default function Dashboard({ me, depot }: { me: Me; depot: ReturnType<typeof useDepot> }) {
  const [sp, setSp] = useSearchParams();
  const semaine = sp.get("fenetre") === "7j";
  const [running, setRunning] = useState(0);
  const pipelines = useAsync(api.pipelines, []);
  const titres = Object.fromEntries((pipelines.data ?? []).map((p) => [p.id, p.title]));
  // Activité et alertes partagent les tâches des 7 derniers jours (une seule requête, rafraîchie à l'arrivée d'une tâche en cours).
  const semaineTasks = useAsync(() => searchTasks({ exclure: EXCLURE, depuis: new Date(Date.now() - 7 * DAY).toISOString(), limit: SAMPLE }), [running], () => 30000);
  const tasks = semaineTasks.data?.taches;
  return (
    <div className="space-y-4">
      <PageHero icon={LayoutDashboard} titre="Tableau de bord" sousTitre="Ce qui s'est passé, ce qui tourne et ce qui demande une action."
        actions={<Link to="/executions?statut=failed" className="btn btn-sm btn-outline" data-testid="voir-echecs"><XCircle size={16} /> Échecs récents</Link>} />
      <ErrorBoundary inline="Tableau de bord"><div className="grid gap-4 lg:grid-cols-3">
        <div className="lg:col-span-2"><BilanCarte r={semaineTasks} semaine={semaine} now={Date.now()} onFenetre={(s) => setSp(s ? { fenetre: "7j" } : {}, { replace: true })} /></div>
        <SanteCarte depot={depot} service={semaineTasks.error} />
        <AlertesCarte depot={depot} recentes={tasks} now={Date.now()} />
        <VerrousCarte me={me} />
        <CarteClusters />
        <EnCoursCarte onRunning={setRunning} />
        <ActiviteCarte src={tasks} titres={titres} erreur={semaineTasks.error} />
        <AccesCarte />
        <RecentesCarte titres={titres} />
      </div></ErrorBoundary>
    </div>
  );
}
