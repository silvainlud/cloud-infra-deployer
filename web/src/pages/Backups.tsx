import { CheckCircle2, CircleHelp, Clock, Database, ExternalLink, FolderArchive, Info, Loader2, Network, PauseCircle, RefreshCw, Search, TriangleAlert, X, XCircle } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import type { BackupJob, BackupsView, HcState, Me, SyncOp, ToolReach } from "../types";

/** Rafraîchissement de la liste (ms). À valider avec l'équipe : Healthchecks n'a pas besoin de plus fréquent. */
const REFRESH_MS = 60_000;

type Sev = "bad" | "warn" | "unknown" | "ok";
const SEV_ORDER: Sev[] = ["bad", "warn", "unknown", "ok"];
const SEV_STYLE: Record<Sev, { label: string; badge: string; dot: string }> = {
  bad: { label: "En échec", badge: "badge-error", dot: "bg-error" },
  warn: { label: "À surveiller", badge: "badge-warning", dot: "bg-warning" },
  unknown: { label: "Inconnu", badge: "badge-ghost", dot: "bg-base-content/30" },
  ok: { label: "OK", badge: "badge-success", dot: "bg-success" },
};
const HC_LABEL: Record<HcState, string> = { up: "Dans les temps", late: "En retard", down: "Silencieux (down)", new: "Jamais pingué", paused: "En pause", unknown: "État inconnu" };
const RUN_LABEL = { ok: "Réussie", echec: "Échec", en_cours: "En cours", unknown: "Inconnue" } as const;

/** Gravité synthétique d'un job : le pire de l'état côté outil et de l'état du check Healthchecks. */
export function severity(j: BackupJob): Sev {
  if (!j.active) return "unknown";
  const hc = j.healthcheck.state, run = j.last_run.state;
  if (run === "echec" || hc === "down") return "bad";
  if (hc === "late" || hc === "new" || hc === "paused") return "warn";
  if (run === "unknown" && hc === "unknown") return "unknown";
  if (hc === "unknown" || run === "unknown") return "warn";
  return "ok";
}

const ago = (iso: string | null) => {
  if (!iso) return "jamais";
  const s = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
  if (s < 90) return "à l'instant";
  if (s < 5400) return `il y a ${Math.round(s / 60)} min`;
  if (s < 129600) return `il y a ${Math.round(s / 3600)} h`;
  return `il y a ${Math.round(s / 86400)} j`;
};
const dur = (s: number | null) => (s == null ? "—" : s % 3600 === 0 ? `${s / 3600} h` : s % 60 === 0 ? `${s / 60} min` : `${s} s`);

function SevDot({ sev }: { sev: Sev }) {
  return <span className={`inline-block w-2.5 h-2.5 rounded-full shrink-0 ${SEV_STYLE[sev].dot}`} aria-hidden />;
}

function ToolChip({ name, reach }: { name: string; reach: ToolReach }) {
  const m = { ok: ["badge-success", "joignable"], injoignable: ["badge-error", "injoignable"], non_configure: ["badge-ghost", "non configuré"] }[reach];
  return <span className={`badge badge-soft ${m[0]} gap-1.5`} title={`${name} : ${m[1]}`}><span className="font-medium">{name}</span>{m[1]}</span>;
}

function ToolBadge({ tool }: { tool: BackupJob["tool"] }) {
  return tool === "databasus"
    ? <span className="badge badge-sm badge-info badge-soft gap-1"><Database size={11} />Databasus</span>
    : <span className="badge badge-sm badge-secondary badge-soft gap-1"><FolderArchive size={11} />Zerobyte</span>;
}

function HcBadge({ state }: { state: HcState }) {
  const m = { up: ["badge-success", <CheckCircle2 key="i" size={12} />], late: ["badge-warning", <Clock key="i" size={12} />], down: ["badge-error", <XCircle key="i" size={12} />], new: ["badge-ghost", <CircleHelp key="i" size={12} />], paused: ["badge-ghost", <PauseCircle key="i" size={12} />], unknown: ["badge-ghost", <CircleHelp key="i" size={12} />] }[state];
  return <span className={`badge badge-sm badge-soft gap-1 whitespace-nowrap ${m[0]}`}>{m[1]}{HC_LABEL[state]}</span>;
}

function Row({ k, children }: { k: string; children: ReactNode }) {
  return <><dt className="text-base-content/50">{k}</dt><dd className="min-w-0 break-words">{children}</dd></>;
}

function Detail({ job, onClose }: { job: BackupJob; onClose: () => void }) {
  const sev = severity(job);
  return (
    <aside className="panel-in bg-base-100 border border-base-300 rounded-box shadow-lg overflow-y-auto max-h-[calc(100vh-9rem)] sticky top-4" aria-label={`Détail de ${job.nom}`}>
      <div className="p-4 border-b border-base-300 flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5 mb-1"><ToolBadge tool={job.tool} /><span className={`badge badge-sm badge-soft ${SEV_STYLE[sev].badge}`}>{SEV_STYLE[sev].label}</span></div>
          <h2 className="font-semibold text-lg leading-tight truncate" title={job.nom}>{job.nom}</h2>
          <p className="text-xs text-base-content/55 font-mono truncate" title={job.id}>{job.namespace} / {job.id}</p>
        </div>
        <button className="btn btn-ghost btn-sm btn-square" onClick={onClose} aria-label="Fermer le détail"><X size={16} /></button>
      </div>
      <div className="p-4 space-y-4 text-sm">
        {!job.active && <div className="alert alert-soft alert-info py-2 text-xs"><Info size={14} />Job décrit mais inactif (<code>actif: false</code>) : ni validé ni synchronisé.</div>}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-base-content/55 mb-1.5">Sauvegarde · {job.tool === "databasus" ? "Databasus" : "Zerobyte"}</h3>
          <dl className="grid grid-cols-[6.5rem_1fr] gap-y-1 text-xs">
            <Row k="Dernier ping">{job.last_run.at ? <>{fmtDate(job.last_run.at)} <span className="text-base-content/50">({ago(job.last_run.at)})</span></> : "jamais"}</Row>
            <Row k="Résultat">{RUN_LABEL[job.last_run.state]}{job.last_run.detail ? <span className="text-base-content/55"> · {job.last_run.detail}</span> : null}</Row>
            <Row k="Planification"><code className="px-1 rounded bg-base-200">{job.cron}</code> <span className="text-base-content/50">{job.tz}</span></Row>
            <Row k="Rétention">{job.retention}</Row>
            <Row k={job.kind === "base" ? "Base" : "Sources"}>
              <ul className="space-y-0.5">{job.sources.map((s) => <li key={s} className="font-mono break-all">{s}</li>)}</ul>{job.db_type && <span className="text-base-content/50">type {job.db_type}</span>}
            </Row>
          </dl>
        </section>
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-base-content/55 mb-1.5">Healthchecks</h3>
          <dl className="grid grid-cols-[6.5rem_1fr] gap-y-1 text-xs">
            <Row k="État"><HcBadge state={job.healthcheck.state} /></Row>
            <Row k="Check"><code className="px-1 rounded bg-base-200">{job.healthcheck.slug}</code></Row>
            <Row k="Dernier ping">{job.healthcheck.last_ping ? <>{fmtDate(job.healthcheck.last_ping)} <span className="text-base-content/50">({ago(job.healthcheck.last_ping)})</span></> : "aucun"}</Row>
            <Row k="Période / grâce">{dur(job.healthcheck.period_s)} / {dur(job.healthcheck.grace_s)}</Row>
          </dl>
        </section>
        <div className="flex flex-wrap gap-2 pt-1">
          {job.tool_url && <a className="btn btn-sm btn-soft gap-1" href={job.tool_url} target="_blank" rel="noreferrer noopener"><ExternalLink size={13} />{job.tool === "databasus" ? "Databasus" : "Zerobyte"}</a>}
          {job.healthcheck.url && <a className="btn btn-sm btn-soft gap-1" href={job.healthcheck.url} target="_blank" rel="noreferrer noopener"><ExternalLink size={13} />Healthchecks</a>}
          {job.stack && <Link className="btn btn-sm btn-soft gap-1" to={`/diagramme?focus=${encodeURIComponent(job.stack)}`}><Network size={13} />Voir dans le diagramme</Link>}
        </div>
      </div>
    </aside>
  );
}

const ACTION_STYLE = {
  creer: ["badge-success", "Création"], modifier: ["badge-warning", "Modification"], supprimer: ["badge-error", "Suppression"],
  orphelin: ["badge-warning", "Orphelin"], echec: ["badge-error", "Échec"], inchange: ["badge-ghost", "Inchangé"],
} as const;
type Cat = keyof typeof ACTION_STYLE;
/** Actions du moteur (`cree`, `cree (simulation)`, `mis_a_jour`, `supprime`, `orphelin`, `echec`, `inchange`) → catégories d'affichage. */
function cat(action: string): Cat {
  if (action.startsWith("cree")) return "creer";
  if (action.startsWith("mis_a_jour")) return "modifier";
  if (action.startsWith("supprime")) return "supprimer";
  if (action === "orphelin") return "orphelin";
  if (action === "echec") return "echec";
  return "inchange";
}

/** Plan d'une simulation, groupé par action ; les éléments inchangés restent repliés. */
function Plan({ op }: { op: SyncOp }) {
  const els = op.rapport?.elements ?? [];
  const by = (a: Cat) => els.filter((e) => cat(e.action) === a);
  const changes = els.filter((e) => cat(e.action) !== "inchange");
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap gap-1.5">
        {(["creer", "modifier", "supprimer", "orphelin", "echec", "inchange"] as const).filter((a) => by(a).length > 0 || a === "creer" || a === "modifier" || a === "inchange").map((a) => <span key={a} className={`badge badge-soft ${ACTION_STYLE[a][0]}`}>{by(a).length} {ACTION_STYLE[a][1].toLowerCase()}{by(a).length > 1 ? "s" : ""}</span>)}
      </div>
      {changes.length === 0
        ? <p className="text-sm text-base-content/65">Rien à changer : les outils sont déjà alignés sur <code>jobs.yaml</code>.</p>
        : <ul className="max-h-64 overflow-y-auto divide-y divide-base-300 border border-base-300 rounded-lg text-xs">
            {changes.map((e, i) => (
              <li key={i} className="flex items-start gap-2 px-2.5 py-1.5">
                <span className={`badge badge-xs badge-soft mt-0.5 shrink-0 ${ACTION_STYLE[cat(e.action)][0]}`}>{ACTION_STYLE[cat(e.action)][1]}</span>
                <span className="min-w-0"><b>{e.type}</b> <span className="font-mono break-all">{e.namespace ? `${e.namespace}/` : ""}{e.cle}</span>{e.detail && <span className="block text-base-content/55">{e.detail}</span>}</span>
              </li>
            ))}
          </ul>}
    </div>
  );
}

/** Synchronisation en deux temps : simulation (par défaut), relecture du plan, puis « Appliquer ». */
function SyncDialog({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [sim, setSim] = useState<SyncOp | null>(null);
  const [real, setReal] = useState<SyncOp | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const op = real ?? sim;

  const start = async (dry: boolean) => {
    if (busy) return;
    setBusy(true); setError(null);
    try {
      const o = await api.syncBackups(dry);
      dry ? setSim(o) : setReal(o);
    } catch (e) {
      setError(e instanceof ApiError && e.status === 409 ? "Une synchronisation est déjà en cours : attendez sa fin avant d'en lancer une autre." : (e as Error).message);
    } finally { setBusy(false); }
  };
  useEffect(() => { void start(true); /* simulation d'abord, à l'ouverture */ // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!op || op.etat !== "en_cours") return;
    const t = setTimeout(async () => {
      try { const o = await api.syncOp(op.id); op.dry_run ? setSim(o) : setReal(o); if (o.etat !== "en_cours" && !o.dry_run) onDone(); } catch (e) { setError((e as Error).message); }
    }, 1000);
    return () => clearTimeout(t);
  }, [op, onDone]);

  const running = op?.etat === "en_cours";
  const planReady = sim?.etat === "reussi" && !real;
  return (
    <dialog className="modal modal-open" aria-labelledby="sync-title">
      <div className="modal-box max-w-2xl space-y-3">
        <div className="flex items-center gap-2">
          <h3 id="sync-title" className="font-semibold text-lg flex-1">{real ? "Synchronisation réelle" : "Simulation de la synchronisation"}</h3>
          <button className="btn btn-ghost btn-sm btn-square" onClick={onClose} aria-label="Fermer"><X size={16} /></button>
        </div>
        {!real && <p className="text-sm text-base-content/65">Rien n'est modifié tant que vous n'avez pas relu le plan et cliqué sur « Appliquer ».</p>}
        {error && <div role="alert" className="alert alert-soft alert-error py-2 text-sm"><TriangleAlert size={16} />{error}</div>}
        {running && <div className="flex items-center gap-2 text-sm"><Loader2 size={16} className="animate-spin" />{op?.dry_run ? "Simulation" : "Synchronisation"} en cours…</div>}
        {op?.etat === "echec" && <div role="alert" className="alert alert-soft alert-error py-2 text-sm"><XCircle size={16} />{op.erreur || "La synchronisation a échoué."}</div>}
        {op?.etat === "reussi" && <Plan op={op} />}
        {real?.etat === "reussi" && <div className="alert alert-soft alert-success py-2 text-sm"><CheckCircle2 size={16} />Synchronisation appliquée.{real.run_id && <> <Link className="link" to={`/runs/${real.run_id}`}>Voir l'exécution</Link></>}</div>}
        {sim?.run_id && !real && <Link className="link text-xs" to={`/runs/${sim.run_id}`}>Trace de la simulation dans Exécutions</Link>}
        <div className="modal-action">
          <button className="btn btn-ghost" onClick={onClose}>{real?.etat === "reussi" ? "Fermer" : "Annuler"}</button>
          {planReady && <button className="btn btn-primary" disabled={busy} onClick={() => start(false)}>{busy ? <Loader2 size={14} className="animate-spin" /> : null}Appliquer la synchronisation</button>}
        </div>
      </div>
      <form method="dialog" className="modal-backdrop"><button onClick={onClose} aria-label="Fermer">fermer</button></form>
    </dialog>
  );
}

function Summary({ jobs, active, onPick }: { jobs: BackupJob[]; active: Sev | "all"; onPick: (s: Sev | "all") => void }) {
  const n = (s: Sev) => jobs.filter((j) => severity(j) === s).length;
  const worst = SEV_ORDER.find((s) => n(s) > 0) ?? "ok";
  return (
    <div className="flex flex-wrap items-center gap-2" role="group" aria-label="Synthèse">
      <span className={`badge badge-lg gap-2 ${worst === "ok" ? "badge-success" : worst === "bad" ? "badge-error" : worst === "warn" ? "badge-warning" : "badge-ghost"}`}>
        {worst === "ok" ? <CheckCircle2 size={16} /> : <TriangleAlert size={16} />}{worst === "ok" ? "Tout est sauvegardé" : worst === "bad" ? `${n("bad")} en échec` : worst === "warn" ? `${n("warn")} à surveiller` : "État inconnu"}
      </span>
      {SEV_ORDER.map((s) => (
        <button key={s} className={`btn btn-sm gap-1.5 ${active === s ? "btn-primary" : "btn-ghost"}`} onClick={() => onPick(active === s ? "all" : s)} aria-pressed={active === s}><SevDot sev={s} />{SEV_STYLE[s].label} <b>{n(s)}</b></button>
      ))}
    </div>
  );
}

function SyncBar({ view, me, onOpen }: { view: BackupsView; me: Me; onOpen: () => void }) {
  const operator = me.role === "operator";
  const running = view.sync.running;
  const last = view.sync.last;
  return (
    <div className="flex flex-wrap items-center gap-3">
      <div className={operator && !running ? "" : "tooltip tooltip-left"} data-tip={!operator ? "Réservé au rôle operator" : running ? "Une synchronisation est déjà en cours" : undefined}>
        <button className="btn btn-primary btn-sm gap-1.5" onClick={onOpen} disabled={!operator || running}>
          {running ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />}Synchroniser
        </button>
      </div>
      {!operator && <span className="text-xs text-base-content/55">Lecture seule : le rôle operator est nécessaire pour synchroniser.</span>}
      {running && last && <span className="text-xs text-base-content/65">Synchronisation en cours{last.run_id && <> · <Link className="link" to={`/runs/${last.run_id}`}>voir l'exécution</Link></>}</span>}
      {!running && last && <span className="text-xs text-base-content/55">Dernière synchro {last.dry_run ? "(simulation) " : ""}: {last.etat === "reussi" ? "réussie" : last.etat === "echec" ? "en échec" : "en cours"} {ago(last.fin ?? last.debut)}</span>}
      {(view.sync.history?.length ?? 0) > 1 && (
        <details className="basis-full text-xs">
          <summary className="cursor-pointer text-base-content/60">Historique des synchronisations ({view.sync.history!.length})</summary>
          <ul className="mt-1 divide-y divide-base-300 border border-base-300 rounded-lg">
            {view.sync.history!.map((o) => (
              <li key={o.id} className="flex flex-wrap items-center gap-2 px-2.5 py-1.5">
                <span className={`badge badge-xs badge-soft ${o.etat === "reussi" ? "badge-success" : o.etat === "echec" ? "badge-error" : "badge-info"}`}>{o.etat === "reussi" ? "réussie" : o.etat === "echec" ? "échec" : "en cours"}</span>
                <span>{o.dry_run ? "simulation" : "application"}</span>
                <span className="text-base-content/55">{fmtDate(o.debut)}</span>
                {o.commit?.startsWith("web:") && <span className="text-base-content/55">par {o.commit.slice(4)}</span>}
                {o.erreur && <span className="text-error break-all">{o.erreur}</span>}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

export default function Backups({ me }: { me: Me }) {
  const data = useAsync(api.backups, [], () => REFRESH_MS);
  const [tool, setTool] = useState<"all" | BackupJob["tool"]>("all");
  const [ns, setNs] = useState("all");
  const [sev, setSev] = useState<Sev | "all">("all");
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const view = data.data;

  const jobs = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (view?.jobs ?? [])
      .filter((j) => (tool === "all" || j.tool === tool) && (ns === "all" || j.namespace === ns) && (sev === "all" || severity(j) === sev)
        && (!t || [j.nom, j.id, j.namespace, j.healthcheck.slug, ...j.sources].some((x) => x.toLowerCase().includes(t))))
      .sort((a, b) => SEV_ORDER.indexOf(severity(a)) - SEV_ORDER.indexOf(severity(b)) || a.nom.localeCompare(b.nom, "fr"));
  }, [view, tool, ns, sev, q]);
  const selected = view?.jobs.find((j) => j.id === sel) ?? null;

  if (data.error && !view) return <div role="alert" className="alert alert-error"><TriangleAlert size={16} />Impossible de charger les sauvegardes : {data.error.message}</div>;
  if (!view) return <div className="grid place-items-center py-24"><span className="loading loading-spinner loading-lg" /></div>;

  const down = (Object.entries(view.tools) as [string, ToolReach][]).filter(([, r]) => r !== "ok");
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
        <h1 className="text-2xl font-semibold">Sauvegardes</h1>
        <div className="flex flex-wrap gap-1.5"><ToolChip name="Databasus" reach={view.tools.databasus} /><ToolChip name="Zerobyte" reach={view.tools.zerobyte} /><ToolChip name="Healthchecks" reach={view.tools.healthchecks} /></div>
        <div className="ml-auto flex items-center gap-3">
          <span className="text-xs text-base-content/50">Mis à jour {ago(view.generated_at)}</span>
          <button className="btn btn-ghost btn-sm btn-square" onClick={() => data.reload()} aria-label="Actualiser"><RefreshCw size={15} /></button>
        </div>
      </div>

      {down.length > 0 && (
        <div role="alert" className="alert alert-soft alert-warning py-2 text-sm"><TriangleAlert size={16} />
          {down.map(([n, r]) => `${n} ${r === "injoignable" ? "injoignable" : "non configuré"}`).join(" · ")} : les états correspondants sont affichés comme inconnus.
        </div>
      )}
      {data.error && <div role="alert" className="alert alert-soft alert-warning py-2 text-sm"><TriangleAlert size={16} />Actualisation impossible ({data.error.message}) : données du dernier chargement réussi.</div>}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <Summary jobs={view.jobs} active={sev} onPick={setSev} />
        <SyncBar view={view} me={me} onOpen={() => setSyncing(true)} />
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <label className="input input-sm w-64"><Search size={14} className="opacity-50" /><input type="search" placeholder="Rechercher un job, une stack, un check…" value={q} onChange={(e) => setQ(e.target.value)} aria-label="Rechercher" /></label>
        <div className="join" role="group" aria-label="Outil">
          {([["all", "Tous"], ["databasus", "Databasus"], ["zerobyte", "Zerobyte"]] as const).map(([v, l]) => <button key={v} className={`btn btn-sm join-item ${tool === v ? "btn-primary" : ""}`} onClick={() => setTool(v)} aria-pressed={tool === v}>{l}</button>)}
        </div>
        <select className="select select-sm w-auto" value={ns} onChange={(e) => setNs(e.target.value)} aria-label="Namespace">
          <option value="all">Tous les namespaces</option>
          {view.namespaces.map((n) => <option key={n.id} value={n.id}>{n.nom}</option>)}
        </select>
        <span className="text-xs text-base-content/50 ml-auto">{jobs.length} sur {view.jobs.length} jobs</span>
      </div>

      <div className={`grid gap-4 ${selected ? "lg:grid-cols-[minmax(0,1fr)_24rem]" : ""} items-start`}>
        <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
          <table className="table table-sm">
            <thead><tr><th>Job</th><th>Outil</th><th>Planification</th><th>Dernier ping</th><th>Healthchecks</th></tr></thead>
            <tbody>
              {jobs.map((j) => (
                <tr key={j.id} className={`cursor-pointer hover:bg-base-200 ${sel === j.id ? "bg-base-200" : ""}`} onClick={() => setSel(sel === j.id ? null : j.id)} tabIndex={0}
                  onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSel(sel === j.id ? null : j.id); } }} aria-selected={sel === j.id}>
                  <td className="max-w-[22rem]"><div className="flex items-center gap-2"><SevDot sev={severity(j)} /><div className="min-w-0"><div className="font-medium truncate" title={j.nom}>{j.nom}</div><div className="text-xs text-base-content/50 truncate">{view.namespaces.find((n) => n.id === j.namespace)?.nom ?? j.namespace}{!j.active && " · inactif"}</div></div></div></td>
                  <td><ToolBadge tool={j.tool} /></td>
                  <td className="whitespace-nowrap"><code className="text-xs">{j.cron}</code></td>
                  <td className="text-sm whitespace-nowrap" title={j.last_run.at ? fmtDate(j.last_run.at) : undefined}>{ago(j.last_run.at)} <span className={`text-xs ${j.last_run.state === "echec" ? "text-error" : "text-base-content/50"}`}>· {RUN_LABEL[j.last_run.state].toLowerCase()}</span></td>
                  <td><HcBadge state={j.healthcheck.state} /></td>
                </tr>
              ))}
              {jobs.length === 0 && (
                <tr><td colSpan={5} className="text-center text-base-content/60 py-10">
                  {view.jobs.length === 0 ? "Aucun job de sauvegarde défini dans jobs.yaml." : "Aucun job ne correspond aux filtres."}
                  {view.jobs.length > 0 && <button className="btn btn-link btn-sm" onClick={() => { setTool("all"); setNs("all"); setSev("all"); setQ(""); }}>Réinitialiser les filtres</button>}
                </td></tr>
              )}
            </tbody>
          </table>
        </div>
        {selected && <Detail job={selected} onClose={() => setSel(null)} />}
      </div>

      {syncing && <SyncDialog onClose={() => setSyncing(false)} onDone={() => data.reload()} />}
    </div>
  );
}
