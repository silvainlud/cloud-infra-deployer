import { CheckCircle2, CircleHelp, Clock, Database, ExternalLink, FolderArchive, History, Info, Loader2, Network, PauseCircle, RefreshCw, Search, ShieldCheck, TriangleAlert, X, XCircle } from "lucide-react";
import { useFilAriane } from "../components/FilAriane";
import { EtatVide, PageHero } from "../components/PageHero";
import { ErreurChargement } from "../components/PageErreur";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { api, ApiError } from "../api";
import { AppLogo } from "../components/AppLogo";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import type { BackupJob, BackupsView, HcState, Me, SyncOp, ToolReach } from "../types";

/** Rafraîchissement de la liste (ms). Healthchecks n'a pas besoin de plus fréquent. */
const REFRESH_MS = 60_000;
/** Rafraîchissement pendant qu'une synchronisation tourne (suivre sa fin). */
const REFRESH_SYNC_MS = 4_000;

type Sev = "bad" | "warn" | "unknown" | "ok";
const SEV_ORDER: Sev[] = ["bad", "warn", "unknown", "ok"];
const SEV_ACCENT: Record<Sev, string> = { bad: "ui-erreur", warn: "ui-examiner", unknown: "ui-neutre", ok: "ui-ok" };
const SEV_TON: Record<Sev, string> = { bad: "bad", warn: "warn", unknown: "neutre", ok: "ok" };
const SEV_STYLE: Record<Sev, { label: string; badge: string; dot: string; bar: string; text: string }> = {
  bad: { label: "En échec", badge: "badge-error", dot: "bg-error", bar: "bg-error", text: "text-error" },
  warn: { label: "À surveiller", badge: "badge-warning", dot: "bg-warning", bar: "bg-warning", text: "text-warning" },
  unknown: { label: "Inconnu", badge: "badge-ghost", dot: "bg-base-content/30", bar: "bg-base-content/25", text: "text-base-content/60" },
  ok: { label: "OK", badge: "badge-success", dot: "bg-success", bar: "bg-success", text: "text-success" },
};
const HC_LABEL: Record<HcState, string> = { up: "Dans les temps", late: "En retard", down: "Silencieux (down)", new: "Jamais pingué", paused: "En pause", unknown: "État inconnu" };
const RUN_LABEL = { ok: "Réussie", echec: "Échec", en_cours: "En cours", unknown: "Inconnue" } as const;
const TOOL_LABEL = { databasus: "Databasus", zerobyte: "Zerobyte" } as const;
const TOOL_HINT = { databasus: "Bases de données", zerobyte: "Fichiers et volumes" } as const;
const TOOLS = ["databasus", "zerobyte"] as const;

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
const worstOf = (jobs: BackupJob[]): Sev => SEV_ORDER.find((s) => jobs.some((j) => severity(j) === s)) ?? "ok";
const countBy = (jobs: BackupJob[]) => Object.fromEntries(SEV_ORDER.map((s) => [s, jobs.filter((j) => severity(j) === s).length])) as Record<Sev, number>;

const ago = (iso: string | null | undefined) => {
  if (!iso) return "jamais";
  const s = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
  if (s < 90) return "à l'instant";
  if (s < 5400) return `il y a ${Math.round(s / 60)} min`;
  if (s < 129600) return `il y a ${Math.round(s / 3600)} h`;
  return `il y a ${Math.round(s / 86400)} j`;
};
const dur = (s: number | null) => (s == null ? "—" : s % 3600 === 0 ? `${s / 3600} h` : s % 60 === 0 ? `${s / 60} min` : `${s} s`);
const dureeOp = (o: SyncOp) => (o.fin ? `${Math.max(1, Math.round((new Date(o.fin).getTime() - new Date(o.debut).getTime()) / 1000))} s` : null);
const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n > 1 ? many : one}`;

// --- Logos : l'application sauvegardée (stack, service, chemin) ; pour une base, le moteur en pastille ---
const ENGINE: Record<string, string> = { postgres: "postgresql", postgresql: "postgresql", mongo: "mongodb", mongodb: "mongodb", redis: "redis" };

/** Noms essayés pour le logo de la ressource sauvegardée : stack, puis service, puis segments des sources. */
function logoNamesOfJob(j: BackupJob): string[] {
  const cands: string[] = [];
  if (j.stack) cands.push(j.stack);
  for (const s of j.sources) {
    const [path, svc] = s.split("#");
    if (svc) cands.push(svc);
    cands.push(...path.split("/").filter(Boolean).reverse());
  }
  return cands.flatMap((c) => [c, c.split("/").pop() ?? c]);
}
/** Nom d'icône du moteur de la base sauvegardée (pastille). */
const engineName = (j: BackupJob) => (j.db_type ? ENGINE[j.db_type.toLowerCase()] ?? j.db_type : undefined);

function ResLogo({ job, size = 40 }: { job: BackupJob; size?: number }) {
  const eng = job.kind === "base" ? engineName(job) : undefined;
  const Fallback = job.tool === "databasus" ? Database : FolderArchive;
  return (
    <span className="relative shrink-0 grid place-items-center rounded-box bg-base-200" style={{ width: size, height: size }}>
      <AppLogo stack={job.stack ?? undefined} names={logoNamesOfJob(job)} fallback={<Fallback size={size * 0.5} className="text-base-content/50" />} style={{ width: size * 0.62, height: size * 0.62 }} />
      {eng && <AppLogo names={[eng]} fallback={null} alt={job.db_type} className="absolute -right-1 -bottom-1 rounded-full bg-base-100 p-0.5 border border-base-300" style={{ width: size * 0.42, height: size * 0.42 }} />}
    </span>
  );
}

/** Ressource = stack sauvegardée (« data2/paperless »). Repli : chemin de la première source, puis nom du job. */
const resKey = (j: BackupJob) => j.stack ?? (j.sources[0]?.split("#")[0].split("/").slice(0, 2).join("/") || j.id);
const resName = (key: string) => (key.split("/").pop() ?? key).replace(/[-_]/g, " ").replace(/^./, (c) => c.toUpperCase());

/** Logos distincts des ressources d'un namespace (aperçu sur sa carte). */
function LogoStrip({ jobs, max = 6 }: { jobs: BackupJob[]; max?: number }) {
  const apps = useMemo(() => [...new Map(jobs.map((j) => [resKey(j), j])).entries()], [jobs]);
  if (apps.length === 0) return null;
  return (
    <div className="flex items-center -space-x-1.5" aria-hidden>
      {apps.slice(0, max).map(([k, j]) => <span key={k} className="grid place-items-center w-7 h-7 rounded-full bg-base-100 border border-base-300"><AppLogo stack={j.stack ?? undefined} names={logoNamesOfJob(j)} fallback={<FolderArchive size={14} className="text-base-content/50" />} className="w-4 h-4" /></span>)}
      {apps.length > max && <span className="grid place-items-center w-7 h-7 rounded-full bg-base-200 border border-base-300 text-[10px] font-medium">+{apps.length - max}</span>}
    </div>
  );
}

function SevDot({ sev }: { sev: Sev }) {
  return <span className={`inline-block w-2.5 h-2.5 rounded-full shrink-0 ${SEV_STYLE[sev].dot}`} aria-hidden />;
}

/** Barre segmentée de la répartition des états d'un ensemble de jobs. */
function SevBar({ jobs }: { jobs: BackupJob[] }) {
  const c = countBy(jobs), total = jobs.length || 1;
  return (
    <div className="flex h-1.5 w-full overflow-hidden rounded-full bg-base-300" role="img" aria-label={SEV_ORDER.filter((s) => c[s]).map((s) => `${c[s]} ${SEV_STYLE[s].label.toLowerCase()}`).join(", ")}>
      {SEV_ORDER.map((s) => c[s] > 0 && <span key={s} className={SEV_STYLE[s].bar} style={{ width: `${(c[s] / total) * 100}%` }} />)}
    </div>
  );
}

function ToolChip({ name, reach, why }: { name: string; reach: ToolReach; why?: string }) {
  const m = { ok: ["ok", "joignable"], injoignable: ["bad", "injoignable"], non_configure: ["neutre", "non configuré"] }[reach];
  return <span className="ui-pastille" data-ton={m[0]} title={why ? `${name} : ${why}` : `${name} : ${m[1]}`}><span className="font-semibold">{name}</span>{m[1]}</span>;
}

function ToolBadge({ tool }: { tool: BackupJob["tool"] }) {
  return tool === "databasus"
    ? <span className="ui-pastille" data-ton="info"><Database size={11} />Databasus</span>
    : <span className="ui-pastille" data-ton="primary"><FolderArchive size={11} />Zerobyte</span>;
}

function HcBadge({ state }: { state: HcState }) {
  const m = { up: ["ok", <CheckCircle2 key="i" size={12} />], late: ["warn", <Clock key="i" size={12} />], down: ["bad", <XCircle key="i" size={12} />], new: ["neutre", <CircleHelp key="i" size={12} />], paused: ["neutre", <PauseCircle key="i" size={12} />], unknown: ["neutre", <CircleHelp key="i" size={12} />] }[state];
  return <span className="ui-pastille whitespace-nowrap" data-ton={m[0] as string}>{m[1]}{HC_LABEL[state]}</span>;
}

function Row({ k, children }: { k: string; children: ReactNode }) {
  return <><dt className="text-base-content/50">{k}</dt><dd className="min-w-0 break-words">{children}</dd></>;
}

/** Détail d'un job dans un tiroir à droite : fond cliquable, Échap, focus sur « Fermer » puis restitué, navigation entre les jobs de la ressource. */
function Detail({ job, siblings, onPick, onClose }: { job: BackupJob; siblings: BackupJob[]; onPick: (id: string) => void; onClose: () => void }) {
  const sev = severity(job);
  const box = useRef<HTMLElement>(null);
  const closeBtn = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    closeBtn.current?.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.preventDefault(); onClose(); return; }
      if (e.key !== "Tab" || !box.current) return;
      const f = [...box.current.querySelectorAll<HTMLElement>("a[href], button:not([disabled])")];
      if (f.length === 0) return;
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
      else if (!box.current.contains(document.activeElement)) { e.preventDefault(); first.focus(); }
    };
    document.addEventListener("keydown", key);
    return () => { document.removeEventListener("keydown", key); prev?.focus?.(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <div className="fixed inset-0 z-50">
      <div className="drawer-fade absolute inset-0 bg-black/45" onClick={onClose} data-drawer-backdrop aria-hidden />
    <aside ref={box} role="dialog" aria-modal="true" className="drawer-in absolute inset-y-0 right-0 w-[28rem] max-w-full bg-base-100 border-l border-base-300 shadow-2xl overflow-y-auto overscroll-contain" aria-label={`Détail de ${job.nom}`}>
      <div className="p-4 border-b border-base-300 flex items-start gap-3">
        <ResLogo job={job} size={44} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5 mb-1"><ToolBadge tool={job.tool} /><span className="ui-pastille" data-ton={SEV_TON[sev]}>{SEV_STYLE[sev].label}</span></div>
          <h2 className="font-semibold text-lg leading-tight truncate" title={job.nom}>{job.nom}</h2>
          <p className="text-xs text-base-content/55 font-mono truncate" title={job.id}>{job.namespace} / {job.id}</p>
        </div>
        <button ref={closeBtn} className="btn btn-ghost btn-sm btn-square" onClick={onClose} aria-label="Fermer le détail"><X size={16} /></button>
      </div>
      {siblings.length > 1 && (
        <nav className="px-4 pt-3 flex flex-wrap gap-1.5" aria-label="Sauvegardes de cette ressource">
          {siblings.map((j) => (
            <button key={j.id} type="button" onClick={() => onPick(j.id)} aria-current={j.id === job.id ? "true" : undefined}
              className={`btn btn-xs gap-1.5 ${j.id === job.id ? "btn-primary" : "btn-soft"}`} title={j.nom}>
              <SevDot sev={severity(j)} />{TOOL_LABEL[j.tool]}<span className="max-w-32 truncate font-normal">{j.kind === "base" ? "base" : "fichiers"}</span>
            </button>
          ))}
        </nav>
      )}
      <div className="p-4 space-y-4 text-sm">
        {!job.active && <div className="alert alert-soft alert-info py-2 text-xs"><Info size={14} />Job décrit mais inactif (<code>actif: false</code>) : ni validé ni synchronisé.</div>}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-base-content/55 mb-1.5">Sauvegarde · {TOOL_LABEL[job.tool]}</h3>
          <dl className="grid grid-cols-[6.5rem_1fr] gap-y-1 text-xs">
            <Row k="Dernière sauvegarde">{job.last_run.at ? <>{fmtDate(job.last_run.at)} <span className="text-base-content/50">({ago(job.last_run.at)})</span></> : "jamais"}</Row>
            <Row k="Résultat">{RUN_LABEL[job.last_run.state]}{job.last_run.detail ? <span className="text-base-content/55"> · {job.last_run.detail}</span> : null}</Row>
            <Row k="Planification"><code className="px-1 rounded bg-base-200">{job.cron}</code></Row>
            <Row k="Fuseau du cron">{job.tz ? <><span className="badge badge-sm badge-soft" data-testid="job-tz">{job.tz}</span>{job.tool === "databasus" && <span className="text-base-content/50"> · lu en UTC par Databasus</span>}</> : <span className="text-base-content/50">—</span>}</Row>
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
          {job.tool_url && <a className="btn btn-sm btn-soft gap-1" href={job.tool_url} target="_blank" rel="noreferrer noopener"><ExternalLink size={13} />{TOOL_LABEL[job.tool]}</a>}
          {job.healthcheck.url && <a className="btn btn-sm btn-soft gap-1" href={job.healthcheck.url} target="_blank" rel="noreferrer noopener"><ExternalLink size={13} />Healthchecks</a>}
          {job.stack && <Link className="btn btn-sm btn-soft gap-1" to={`/diagramme?focus=${encodeURIComponent(job.stack)}`}><Network size={13} />Voir dans le diagramme</Link>}
        </div>
      </div>
    </aside>
    </div>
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
  const [delOrph, setDelOrph] = useState(false);
  const op = real ?? sim;

  const start = async (dry: boolean) => {
    if (busy) return;
    setBusy(true); setError(null);
    try {
      const o = await api.syncBackups(dry, !dry && delOrph);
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
      try { const o = await api.syncOp(op.id, op.dry_run); op.dry_run ? setSim(o) : setReal(o); if (o.etat !== "en_cours" && !o.dry_run) onDone(); } catch (e) { setError((e as Error).message); }
    }, 1000);
    return () => clearTimeout(t);
  }, [op, onDone]);

  const running = op?.etat === "en_cours";
  const planReady = sim?.etat === "reussi" && !real;
  const els = sim?.rapport?.elements ?? [];
  const nbChanges = els.filter((e) => ["creer", "modifier", "supprimer"].includes(cat(e.action))).length;
  const nbOrph = els.filter((e) => cat(e.action) === "orphelin").length;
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
        {op?.etat === "reussi" && (op.rapport?.avertissements?.length ?? 0) > 0 && (
          <div className="alert alert-soft alert-warning py-2 text-xs"><TriangleAlert size={14} /><ul className="space-y-0.5">{op.rapport!.avertissements!.map((w, i) => <li key={i}>{w}</li>)}</ul></div>
        )}
        {planReady && nbOrph > 0 && (
          <label className="flex items-start gap-2 text-sm cursor-pointer">
            <input type="checkbox" className="checkbox checkbox-sm checkbox-error mt-0.5" checked={delOrph} onChange={(e) => setDelOrph(e.target.checked)} />
            <span>Supprimer aussi {plural(nbOrph, "orphelin")} <span className="text-base-content/55">(présent{nbOrph > 1 ? "s" : ""} dans les outils, absent{nbOrph > 1 ? "s" : ""} de <code>jobs.yaml</code>). Irréversible.</span></span>
          </label>
        )}
        {real?.etat === "reussi" && <div className="alert alert-soft alert-success py-2 text-sm"><CheckCircle2 size={16} />Synchronisation appliquée.{real.run_id && <> <Link className="link" to={`/runs/${real.run_id}`}>Voir l'exécution</Link></>}</div>}
        {sim?.run_id && !real && <Link className="link text-xs" to={`/runs/${sim.run_id}`}>Trace de la simulation dans Exécutions</Link>}
        <div className="modal-action">
          <button className="btn btn-ghost" onClick={onClose}>{real?.etat === "reussi" ? "Fermer" : "Annuler"}</button>
          {planReady && <button className="btn btn-primary" disabled={busy} onClick={() => start(false)}>{busy ? <Loader2 size={14} className="animate-spin" /> : null}{nbChanges > 0 ? `Appliquer ${plural(nbChanges, "changement")}` : "Appliquer la synchronisation"}</button>}
        </div>
      </div>
      <form method="dialog" className="modal-backdrop"><button onClick={onClose} aria-label="Fermer">fermer</button></form>
    </dialog>
  );
}

// --- Accueil : états globaux uniquement, puis les namespaces ---

/** Bandeau d'état global : verdict, répartition et fraîcheur par outil. Aucun détail par ressource. */
function GlobalStatus({ view }: { view: BackupsView }) {
  const jobs = view.jobs.filter((j) => j.active);
  const worst = worstOf(jobs), c = countBy(jobs);
  const verdict = jobs.length === 0 ? "Aucun job actif" : worst === "ok" ? "Tout est sauvegardé" : worst === "bad" ? `${plural(c.bad, "sauvegarde")} en échec` : worst === "warn" ? `${plural(c.warn, "sauvegarde")} à surveiller` : "État inconnu";
  const icon = worst === "ok" && jobs.length > 0 ? <ShieldCheck size={28} /> : <TriangleAlert size={28} />;
  const tone = jobs.length === 0 ? "text-base-content/50 bg-base-200" : worst === "ok" ? "text-success bg-success/10" : worst === "bad" ? "text-error bg-error/10" : worst === "warn" ? "text-warning bg-warning/10" : "text-base-content/60 bg-base-200";
  const last = jobs.map((j) => j.last_run.at).filter((x): x is string => !!x).sort().pop() ?? null;
  return (
    <section className={`bg-base-100 border border-base-300 p-5 space-y-4 ui-carte ui-entree ${jobs.length === 0 ? "ui-neutre" : SEV_ACCENT[worst]}`} aria-label="État global">
      <div className="flex flex-wrap items-center gap-4">
        <span className={`grid place-items-center w-14 h-14 rounded-box ${tone}`}>{icon}</span>
        <div className="min-w-0">
          <h2 className="text-xl font-semibold leading-tight">{verdict}</h2>
          <p className="text-sm text-base-content/60">{plural(jobs.length, "job actif", "jobs actifs")} · dernière sauvegarde {ago(last)}</p>
        </div>
        <div className="ml-auto flex flex-wrap gap-2" role="group" aria-label="Répartition des états">
          {SEV_ORDER.map((s) => (
            <div key={s} className="min-w-20 rounded-box border border-base-300 px-3 py-2 text-center">
              <div className={`text-2xl font-semibold tabular-nums ${c[s] > 0 ? SEV_STYLE[s].text : "text-base-content/30"}`}>{c[s]}</div>
              <div className="text-[11px] text-base-content/55 flex items-center justify-center gap-1"><SevDot sev={s} />{SEV_STYLE[s].label}</div>
            </div>
          ))}
        </div>
      </div>
      <SevBar jobs={jobs} />
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {TOOLS.map((t) => {
          const tj = jobs.filter((j) => j.tool === t), tc = countBy(tj), lastT = tj.map((j) => j.last_run.at).filter((x): x is string => !!x).sort().pop() ?? null;
          return (
            <div key={t} className="rounded-box bg-base-200/60 p-3 space-y-1.5">
              <div className="flex items-center gap-2"><ToolBadge tool={t} /><span className="text-xs text-base-content/55">{TOOL_HINT[t]}</span></div>
              <div className="flex items-baseline gap-2"><span className="text-lg font-semibold tabular-nums">{tj.length}</span><span className="text-xs text-base-content/60">jobs · dernière {ago(lastT)}</span></div>
              <div className="flex flex-wrap gap-1.5 text-xs">
                {SEV_ORDER.filter((s) => tc[s] > 0).map((s) => <span key={s} className="ui-pastille" data-ton={SEV_TON[s]}>{tc[s]} {SEV_STYLE[s].label.toLowerCase()}</span>)}
                {tj.length === 0 && <span className="text-base-content/45">aucun job</span>}
              </div>
            </div>
          );
        })}
        <div className="rounded-box bg-base-200/60 p-3 space-y-1.5">
          <div className="flex items-center gap-2"><span className="badge badge-sm badge-accent badge-soft gap-1"><AppLogo names={["healthchecks"]} fallback={null} className="w-3 h-3" />Healthchecks</span><span className="text-xs text-base-content/55">Surveillance des récurrences</span></div>
          {(() => {
            const hc = (["up", "late", "down", "new", "paused", "unknown"] as const).map((st) => [st, jobs.filter((j) => j.healthcheck.state === st).length] as const).filter(([, n]) => n > 0);
            return <div className="flex flex-wrap gap-1.5 text-xs">{hc.length === 0 ? <span className="text-base-content/45">aucun check</span> : hc.map(([st, n]) => <span key={st} className={`badge badge-xs badge-soft ${st === "up" ? "badge-success" : st === "late" ? "badge-warning" : st === "down" ? "badge-error" : "badge-ghost"}`}>{n} {HC_LABEL[st].toLowerCase()}</span>)}</div>;
          })()}
        </div>
      </div>
    </section>
  );
}

/** Synchronisation : bouton (rôle operator), dernière exécution et historique. */
function SyncPanel({ view, me, onOpen }: { view: BackupsView; me: Me; onOpen: () => void }) {
  const operator = me.role === "operator";
  const running = view.sync.running;
  const last = view.sync.last;
  const history = view.sync.history ?? [];
  return (
    <section className="bg-base-100 border border-base-300 p-5 space-y-3 ui-carte ui-neutre" aria-label="Synchronisation">
      <div>
        <h2 className="font-semibold">Synchronisation</h2>
        <p className="text-xs text-base-content/55">Aligne Databasus, Zerobyte et Healthchecks sur <code>jobs.yaml</code>.</p>
      </div>
      <div className={operator && !running ? "" : "tooltip tooltip-right"} data-tip={!operator ? "Réservé au rôle operator" : running ? "Une synchronisation est déjà en cours" : undefined}>
        <button className="btn btn-primary btn-sm gap-1.5" onClick={onOpen} disabled={!operator || running}>
          {running ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />}Synchroniser
        </button>
      </div>
      {!operator && <p className="text-xs text-base-content/55">Lecture seule : le rôle operator est nécessaire.</p>}
      {running && <p className="text-xs text-base-content/65">Synchronisation en cours{last?.run_id && <> · <Link className="link" to={`/runs/${last.run_id}`}>voir l'exécution</Link></>}</p>}
      {!running && last && <p className="text-xs text-base-content/60">Dernière : {last.dry_run ? "simulation " : "application "}{last.etat === "reussi" ? "réussie" : last.etat === "echec" ? "en échec" : "en cours"} {ago(last.fin ?? last.debut)}</p>}
      {history.length > 0 && (
        <details className="text-xs">
          <summary className="cursor-pointer text-base-content/60 flex items-center gap-1.5"><History size={13} />Historique ({history.length})</summary>
          <ul className="mt-2 space-y-1.5">
            {history.map((o) => (
              <li key={o.id} className="rounded-lg bg-base-200/60 px-2.5 py-1.5 flex flex-wrap items-center gap-x-2 gap-y-0.5">
                <span className={`badge badge-xs badge-soft ${o.etat === "reussi" ? "badge-success" : o.etat === "echec" ? "badge-error" : "badge-info"}`}>{o.etat === "reussi" ? "réussie" : o.etat === "echec" ? "échec" : "en cours"}</span>
                <span>{o.dry_run ? "simulation" : "application"}</span>
                <span className="text-base-content/55">{fmtDate(o.debut)}{dureeOp(o) ? ` · ${dureeOp(o)}` : ""}</span>
                {o.run_id && <Link className="link" to={`/runs/${o.run_id}`}>exécution</Link>}
                {o.commit?.startsWith("web:") && <span className="text-base-content/55">par {o.commit.slice(4)}</span>}
                {o.erreur && <span className="basis-full text-error break-all">{o.erreur}</span>}
              </li>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}

function NamespaceCard({ id, nom, jobs, orphans }: { id: string; nom: string; jobs: BackupJob[]; orphans: number }) {
  const worst = worstOf(jobs.filter((j) => j.active)), c = countBy(jobs);
  const last = jobs.map((j) => j.last_run.at).filter((x): x is string => !!x).sort().pop() ?? null;
  const tools = TOOLS.filter((t) => jobs.some((j) => j.tool === t));
  const nbRes = new Set(jobs.map(resKey)).size;
  return (
    <Link to={`?ns=${encodeURIComponent(id)}`} className={`group block bg-base-100 border border-base-300 p-4 space-y-3 ui-carte ui-entree ${SEV_ACCENT[worst]} focus-visible:outline-2 focus-visible:outline-primary`} aria-label={`Namespace ${nom} : ${SEV_STYLE[worst].label}, ${plural(nbRes, "ressource")}`}>
      <div className="flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="font-semibold leading-tight truncate" title={nom}>{nom}</h3>
          <p className="text-xs text-base-content/50 font-mono truncate">{id}</p>
        </div>
        <span className="ui-pastille" data-ton={SEV_TON[worst]}><SevDot sev={worst} />{SEV_STYLE[worst].label}</span>
      </div>
      <LogoStrip jobs={jobs} />
      <SevBar jobs={jobs} />
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-base-content/60">
        <span className="font-medium text-base-content/80">{plural(nbRes, "ressource")} <span className="font-normal text-base-content/55">({plural(jobs.length, "job")})</span></span>
        {SEV_ORDER.filter((s) => s !== "ok" && c[s] > 0).map((s) => <span key={s} className={SEV_STYLE[s].text}>{c[s]} {SEV_STYLE[s].label.toLowerCase()}</span>)}
        {orphans > 0 && <span className="text-warning">{plural(orphans, "orphelin")}</span>}
        <span className="ml-auto">{ago(last)}</span>
      </div>
      <div className="flex gap-1.5">{tools.map((t) => <ToolBadge key={t} tool={t} />)}</div>
    </Link>
  );
}

// --- Vue d'un namespace : ses ressources en cartes ---

/** Une ressource (stack) : logo, nom, état pire-de, barre d'état et une ligne compacte par sauvegarde. */
function ResourceGroup({ g, sel, onSel }: { g: { key: string; nom: string; jobs: BackupJob[] }; sel: string | null; onSel: (id: string | null) => void }) {
  const act = g.jobs.filter((j) => j.active), gw = worstOf(act);
  return (
    <section className={`min-w-0 bg-base-100 border border-base-300 p-4 space-y-3 ui-carte ${SEV_ACCENT[gw]}`} aria-label={g.nom}>
      <div className="flex items-center gap-3">
        <ResLogo job={g.jobs[0]} size={48} />
        <div className="min-w-0 flex-1">
          <h3 className="font-semibold leading-tight truncate" title={g.nom}>{g.nom}</h3>
          <p className="text-xs text-base-content/50 font-mono truncate" title={g.key}>{g.key}</p>
        </div>
        <span className="ui-pastille shrink-0" data-ton={SEV_TON[gw]}><SevDot sev={gw} />{SEV_STYLE[gw].label}</span>
      </div>
      <SevBar jobs={g.jobs} />
      <ul className="space-y-1">
        {g.jobs.map((j) => {
          const selected = sel === j.id;
          return (
            <li key={j.id}>
              <button type="button" data-job={j.id} aria-pressed={selected} onClick={() => onSel(selected ? null : j.id)}
                className={`w-full min-w-0 text-left rounded-lg border-l-4 px-2.5 py-2 flex flex-wrap items-center gap-x-2 gap-y-1 transition ${severity(j) === "bad" ? "border-l-error" : severity(j) === "warn" ? "border-l-warning" : severity(j) === "ok" ? "border-l-success" : "border-l-base-300"} ${selected ? "bg-primary/10 ring-2 ring-primary/40" : "bg-base-200/60 hover:bg-base-200"} ${j.active ? "" : "opacity-60"}`}>
                <SevDot sev={severity(j)} />
                <ToolBadge tool={j.tool} />
                <span className="font-medium text-sm truncate min-w-0 flex-1 basis-32" title={j.nom}>{j.nom}</span>
                <span className="text-xs text-base-content/60 whitespace-nowrap" title={j.last_run.at ? fmtDate(j.last_run.at) : undefined}>{ago(j.last_run.at)}{j.last_run.state === "echec" && <span className="text-error"> · échec</span>}</span>
                <HcBadge state={j.healthcheck.state} />
                {!j.active && <span className="badge badge-xs badge-ghost">inactif</span>}
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function NamespaceView({ view, id, sel, onSel }: { view: BackupsView; id: string; sel: string | null; onSel: (id: string | null) => void }) {
  const ns = view.namespaces.find((n) => n.id === id);
  const all = useMemo(() => view.jobs.filter((j) => j.namespace === id), [view, id]);
  const orphans = (view.orphelins ?? []).filter((o) => o.namespace === id);
  const [tool, setTool] = useState<"all" | BackupJob["tool"]>("all");
  const [sev, setSev] = useState<Sev | "all">("all");
  const [q, setQ] = useState("");
  const jobs = useMemo(() => {
    const t = q.trim().toLowerCase();
    return all
      .filter((j) => (tool === "all" || j.tool === tool) && (sev === "all" || severity(j) === sev) && (!t || [j.nom, j.id, j.healthcheck.slug, j.stack ?? "", resName(resKey(j)), ...j.sources].some((x) => x.toLowerCase().includes(t))))
      .sort((a, b) => SEV_ORDER.indexOf(severity(a)) - SEV_ORDER.indexOf(severity(b)) || a.nom.localeCompare(b.nom, "fr"));
  }, [all, tool, sev, q]);
  /** Regroupement par application (stack) : ses bases et ses fichiers ensemble, les groupes en difficulté d'abord. */
  const groups = useMemo(() => {
    const m = new Map<string, BackupJob[]>();
    for (const j of jobs) { const k = resKey(j); m.set(k, [...(m.get(k) ?? []), j]); }
    return [...m.entries()]
      .map(([key, js]) => ({ key, nom: resName(key), jobs: js.sort((a, b) => SEV_ORDER.indexOf(severity(a)) - SEV_ORDER.indexOf(severity(b)) || a.tool.localeCompare(b.tool)) }))
      .sort((x, y) => SEV_ORDER.indexOf(worstOf(x.jobs)) - SEV_ORDER.indexOf(worstOf(y.jobs)) || x.nom.localeCompare(y.nom, "fr"));
  }, [jobs]);
  const selected = all.find((j) => j.id === sel) ?? null;
  const c = countBy(all), worst = worstOf(all.filter((j) => j.active));

  return (
    <div className="space-y-4">
      <section className={`bg-base-100 border border-base-300 p-4 space-y-3 ui-carte ${SEV_ACCENT[worst]}`}>
        <div className="flex flex-wrap items-center gap-3">
          <div className="min-w-0">
            <h2 className="text-xl font-semibold leading-tight">{ns?.nom ?? id}</h2>
            <p className="text-xs text-base-content/50 font-mono">{id}</p>
          </div>
          <LogoStrip jobs={all} max={8} />
          <span className="ui-pastille ml-auto" data-ton={SEV_TON[worst]}><SevDot sev={worst} />{SEV_STYLE[worst].label}</span>
        </div>
        <SevBar jobs={all} />
        <div className="flex flex-wrap gap-2 items-center">
          <label className="input input-sm w-60"><Search size={14} className="opacity-50" /><input type="search" placeholder="Rechercher une ressource…" value={q} onChange={(e) => setQ(e.target.value)} aria-label="Rechercher" /></label>
          <div className="join" role="group" aria-label="Outil">
            {([["all", "Tous"], ["databasus", "Bases"], ["zerobyte", "Fichiers"]] as const).map(([v, l]) => <button key={v} className={`btn btn-sm join-item ${tool === v ? "btn-primary" : ""}`} onClick={() => setTool(v)} aria-pressed={tool === v}>{l}</button>)}
          </div>
          <div className="flex flex-wrap gap-1" role="group" aria-label="État">
            {SEV_ORDER.filter((s) => c[s] > 0).map((s) => (
              <button key={s} className={`btn btn-sm gap-1.5 ${sev === s ? "btn-primary" : "btn-ghost"}`} onClick={() => setSev(sev === s ? "all" : s)} aria-pressed={sev === s}><SevDot sev={s} />{SEV_STYLE[s].label} <b>{c[s]}</b></button>
            ))}
          </div>
          <span className="text-xs text-base-content/50 ml-auto">{jobs.length} sur {all.length}</span>
        </div>
      </section>

      <div className="grid grid-cols-1 gap-4 items-start">
        <div className="space-y-5 min-w-0">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
            {groups.map((g) => <ResourceGroup key={g.key} g={g} sel={sel} onSel={onSel} />)}
          </div>
          {jobs.length === 0 && (
            <div className="ui-vide py-10 text-center text-base-content/70 text-sm">
              {all.length === 0 ? "Aucune ressource dans ce namespace." : "Aucune ressource ne correspond aux filtres."}
              {all.length > 0 && <button className="btn btn-link btn-sm" onClick={() => { setTool("all"); setSev("all"); setQ(""); }}>Réinitialiser les filtres</button>}
            </div>
          )}
          {orphans.length > 0 && (
            <details className="bg-base-100 border border-warning/40 rounded-box p-3 text-sm">
              <summary className="cursor-pointer flex items-center gap-2"><TriangleAlert size={15} className="text-warning" />{plural(orphans.length, "orphelin")} dans les outils, absent{orphans.length > 1 ? "s" : ""} de <code>jobs.yaml</code></summary>
              <ul className="mt-2 flex flex-wrap gap-1.5">{orphans.map((o, i) => <li key={i} className="badge badge-soft badge-warning gap-1"><b>{o.type}</b><span className="font-mono">{o.cle}</span></li>)}</ul>
            </details>
          )}
        </div>
        {selected && <Detail job={selected} siblings={groups.find((g) => g.jobs.some((j) => j.id === selected.id))?.jobs ?? all.filter((j) => resKey(j) === resKey(selected))} onPick={onSel} onClose={() => onSel(null)} />}
      </div>
    </div>
  );
}

export default function Backups({ me }: { me: Me }) {
  // État courant : tâche `sauvegardes-lecture` ; synchronisations : recherche de tâches `sauvegardes-sync` (plus de route /api/sauvegardes).
  const read = useAsync(api.backupsRead, [], () => REFRESH_MS);
  const syncs = useAsync(api.backupSyncs, [], (v) => (v?.running ? REFRESH_SYNC_MS : REFRESH_MS));
  const data = useMemo(() => ({
    data: read.data ? { ...read.data, sync: syncs.data ?? { running: false } } as BackupsView : undefined,
    error: read.error, reload: () => { void read.reload(); void syncs.reload(); },
  }), [read.data, read.error, read.reload, syncs.data, syncs.reload]);
  // Une synchronisation qui se termine change l'état des outils : relire.
  const wasRunning = useRef(false);
  useEffect(() => { const r = !!syncs.data?.running; if (wasRunning.current && !r) void read.reload(); wasRunning.current = r; }, [syncs.data?.running]); // eslint-disable-line react-hooks/exhaustive-deps
  const [sp, setSp] = useSearchParams();
  const [syncing, setSyncing] = useState(false);
  const view = data.data;

  const jobParam = sp.get("job");
  const jobFromUrl = view?.jobs.find((j) => j.id === jobParam) ?? null;
  const nsParam = sp.get("ns") ?? jobFromUrl?.namespace ?? null;
  const nsId = nsParam && view?.namespaces.some((n) => n.id === nsParam) ? nsParam : null;
  useFilAriane(nsId ? view?.namespaces.find((n) => n.id === nsId)?.nom ?? nsId : undefined);
  const setSel = (id: string | null) => setSp((p) => { const n = new URLSearchParams(p); if (id) n.set("job", id); else n.delete("job"); return n; }, { replace: true });

  if (read.data === null)
    return (
      <div className="space-y-6">
        <PageHero icon={FolderArchive} titre="Sauvegardes" sousTitre="Jobs, exécutions et fraîcheur des sauvegardes" />
        <EtatVide icon={FolderArchive} titre="Le volet sauvegardes n'est pas configuré" testId="sauvegardes-inactives">
          Le fichier <code>jobs.yaml</code> du dépôt cloud-infra est introuvable. Vérifiez que le dépôt est bien cloné et à jour (voir le diagnostic), puis rechargez la page.
        </EtatVide>
      </div>
    );
  if (data.error && !view) return <ErreurChargement erreur={data.error} reload={data.reload} />;
  if (!view) return <div className="grid place-items-center py-24"><span className="loading loading-spinner loading-lg" /></div>;

  const down = (Object.entries(view.tools) as [string, ToolReach][]).filter(([, r]) => r !== "ok");
  const why = view.indisponible ?? {};
  const orphans = view.orphelins ?? [];
  return (
    <div className="space-y-4">
      <PageHero icon={FolderArchive} titre="Sauvegardes" actions={<>
          <span className="text-xs text-base-content/70">Mis à jour {ago(view.generated_at)}</span>
          <button className="btn btn-ghost btn-sm btn-square" onClick={() => data.reload()} aria-label="Actualiser"><RefreshCw size={15} /></button>
        </>}>
        <div className="flex flex-wrap gap-1.5"><ToolChip name="Databasus" reach={view.tools.databasus} why={why.databasus} /><ToolChip name="Zerobyte" reach={view.tools.zerobyte} why={why.zerobyte} /><ToolChip name="Healthchecks" reach={view.tools.healthchecks} why={why.healthchecks} /></div>
      </PageHero>

      {view.jobs_error && <div role="alert" className="alert alert-soft alert-error py-2 text-sm"><XCircle size={16} />jobs.yaml inutilisable : {view.jobs_error}</div>}
      {down.length > 0 && (
        <div role="alert" className="alert alert-soft alert-warning py-2 text-sm"><TriangleAlert size={16} />
          <span>{down.map(([n, r]) => `${n} ${r === "injoignable" ? "injoignable" : "non configuré"}${why[n] ? ` (${why[n]})` : ""}`).join(" · ")} : les états correspondants sont affichés comme inconnus.</span>
        </div>
      )}
      {(view.avertissements?.length ?? 0) > 0 && (
        <div role="alert" className="alert alert-soft alert-warning py-2 text-xs"><TriangleAlert size={14} /><ul className="space-y-0.5">{view.avertissements!.map((w, i) => <li key={i}>{w}</li>)}</ul></div>
      )}
      {data.error && <div role="alert" className="alert alert-soft alert-warning py-2 text-sm"><TriangleAlert size={16} />Actualisation impossible ({data.error.message}) : données du dernier chargement réussi.</div>}

      {nsId ? (
        <NamespaceView key={nsId} view={view} id={nsId} sel={jobFromUrl?.namespace === nsId ? jobParam : null} onSel={setSel} />
      ) : (
        <>
          <div className="grid grid-cols-1 gap-4 xl:grid-cols-[minmax(0,1fr)_20rem] items-start">
            <GlobalStatus view={view} />
            <SyncPanel view={view} me={me} onOpen={() => setSyncing(true)} />
          </div>
          <section className="space-y-2" aria-label="Namespaces">
            <h2 className="text-sm font-semibold uppercase tracking-wide text-base-content/55">Namespaces · {view.namespaces.length}</h2>
            {view.namespaces.length === 0
              ? <div className="ui-vide py-10 text-center text-sm text-base-content/70">Aucun job de sauvegarde défini dans jobs.yaml.</div>
              : <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3">
                  {view.namespaces.map((n) => <NamespaceCard key={n.id} id={n.id} nom={n.nom} jobs={view.jobs.filter((j) => j.namespace === n.id)} orphans={orphans.filter((o) => o.namespace === n.id).length} />)}
                </div>}
          </section>
        </>
      )}

      {syncing && <SyncDialog onClose={() => setSyncing(false)} onDone={() => data.reload()} />}
    </div>
  );
}
