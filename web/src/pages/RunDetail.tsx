import { Activity, CornerLeftUp, GitFork, ListTree, Lock, OctagonX, RotateCw, ScrollText, Workflow, X } from "lucide-react";
import { PageHero } from "../components/PageHero";
import { genreDe, PageErreur } from "../components/PageErreur";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { api } from "../api";
import { SeverityBadge, StatusBadge } from "../components/Badges";
import { Debloquer } from "../components/Debloquer";
import { EntreesRun } from "../components/Entrees";
import { fmtDate, fmtDuration, fmtTime } from "../format";
import { useAsync } from "../hooks";
import FlowCanvas from "../flow/FlowCanvas";
import { buildStepGraph, fmtMs, KID_PREFIX, StatusIcon, stepNodeTypes, STEP_TONE } from "../flow/stepGraph";
import { type StepView, stepViews } from "../flow/liveSteps";
import { ConsoleLogs } from "../components/ConsoleLogs";
import { ElementCards, hint, LinkChip, rowsOf, Tally } from "../report/Summary";
import type { Me, Run, RunSummary } from "../types";

type Tab = "supervision" | "synthese" | "flow" | "logs";

/** Panneau latéral d'une étape du flow : cause d'échec, éléments, traces de l'étape. */
function StepPanel({ step, run, onClose }: { step: StepView; run: Run; onClose: () => void }) {
  const els = step.elements ?? [];
  const traces = run.events.filter((e) => e.step === step.name);
  const h = step.status !== "ok" ? hint(step.detail) : null;
  return (
    <aside className="rounded-box border border-base-300 bg-base-100 p-4 space-y-3 overflow-y-auto max-h-[640px]" data-testid="panneau-etape">
      <div className="flex items-start gap-2">
        <StatusIcon s={step.status} />
        <div className="flex-1"><div className="font-semibold">{step.name}</div><div className="text-xs text-base-content/60">{STEP_TONE[step.status].label} · {fmtMs(step.duration_ms)}{step.started_at ? ` · ${fmtTime(step.started_at)}` : ""}</div></div>
        <button type="button" className="btn btn-ghost btn-xs btn-square" onClick={onClose} aria-label="Fermer"><X size={14} /></button>
      </div>
      {step.detail && <p className={`text-sm ${step.status === "failed" ? "text-error" : ""}`}>{step.detail}</p>}
      {h && <p className="text-xs text-base-content/70">Piste : {h}</p>}
      {els.length > 0 && (
        <div className="space-y-1.5">
          <div className="text-xs font-semibold uppercase text-base-content/60">Éléments ({els.length})</div>
          {els.map((e, i) => (
            <div key={i} className={`rounded border px-2 py-1 text-xs ${e.status === "failed" ? "border-error/60" : e.status === "warning" ? "border-warning/60" : "border-base-300"}`}>
              <div className="flex flex-wrap gap-1.5"><span className="badge badge-ghost badge-xs">{e.kind}</span><span className="font-mono break-all">{e.key}</span><span className="text-base-content/60">{e.action}</span></div>
              {e.detail && <div className={e.status === "failed" ? "text-error" : "text-base-content/70"}>{e.detail}</div>}
              {e.liens && <div className="mt-1 flex flex-wrap gap-1">{e.liens.map((l, k) => <LinkChip key={k} l={l} />)}</div>}
            </div>
          ))}
        </div>
      )}
      {traces.length > 0 && (
        <div>
          <div className="text-xs font-semibold uppercase text-base-content/60 mb-1">Traces de l'étape</div>
          <pre className="bg-neutral text-neutral-content rounded p-2 text-xs overflow-x-auto max-h-48">{traces.map((e, i) => <div key={i} className={levelCls[e.level]}>{fmtTime(e.at)} {e.message}</div>)}</pre>
        </div>
      )}
    </aside>
  );
}


const levelCls = { debug: "text-base-content/50", info: "", warn: "text-warning", error: "text-error" } as const;

/** Bandeau de supervision : où en est la tâche (étapes terminées, étape en cours, durée) ; ne s'affiche que tant qu'elle tourne. */
function Direct({ r, views, now }: { r: Run; views: StepView[]; now: number }) {
  const done = views.filter((s) => s.status !== "running");
  const current = views.filter((s) => s.status === "running");
  const bad = done.filter((s) => s.status !== "ok").length;
  return (
    <div className="ui-carte ui-statique ui-info border border-base-300 bg-base-100 px-4 py-3 flex flex-wrap items-center gap-x-5 gap-y-1" role="status" data-testid="bandeau-direct">
      <span className="flex items-center gap-2 font-semibold"><span className="ui-direct-point" />Supervision en direct</span>
      <span className="text-sm tabular-nums">{done.length} étape(s) terminée(s){bad > 0 ? <span className="text-warning"> · {bad} à examiner</span> : null}</span>
      <span className="text-sm flex items-center gap-1.5 min-w-0">
        {current.length > 0
          ? <><StatusIcon s="running" size={14} /><span className="truncate">En cours : {current.map((c) => c.name).join(", ")}</span></>
          : <span className="opacity-70">En attente de la prochaine étape…</span>}
      </span>
      <span className="ml-auto text-sm tabular-nums opacity-80">{fmtMs(now - new Date(r.started_at).getTime())}</span>
    </div>
  );
}

/** Tâches enfants d'une tâche : une ligne par enfant (état, type, résumé) avec un lien vers chacune. */
function Enfants({ liste }: { liste: RunSummary[] }) {
  if (!liste.length) return null;
  return (
    <section className="space-y-2" data-testid="liste-enfants">
      <h3 className="font-semibold flex items-center gap-2"><GitFork size={16} />Tâches enfants ({liste.length})</h3>
      <div className="rounded-box border border-base-300 bg-base-100 divide-y divide-base-300">
        {liste.map((c) => (
          <Link key={c.id} to={`/runs/${encodeURIComponent(c.id)}`} className="flex flex-wrap items-center gap-3 px-3 py-2 hover:bg-base-200" data-testid="enfant">
            <StatusBadge status={c.status} />
            <span className="font-medium text-sm">{c.pipeline}</span>
            <span className="font-mono text-xs text-base-content/60">{c.id}</span>
            <span className="text-xs text-base-content/70 min-w-0 truncate flex-1">{typeof c.params?.depot === "string" ? `${c.params.depot} · ` : ""}{c.summary}</span>
            <span className="text-xs text-base-content/50 tabular-nums">{fmtDuration(c.started_at, c.finished_at)}</span>
          </Link>
        ))}
      </div>
    </section>
  );
}

function ReportTabs({ r, views, tab, setTab, picked, setPicked, now, enfants }: { r: Run; views: StepView[]; tab: Tab; setTab: (t: Tab) => void; picked: string | null; setPicked: (n: string | null) => void; now: number; enfants: RunSummary[] }) {
  const navigate = useNavigate();
  const report = r.report ?? { summary: "", steps: [], findings: [] };
  const running = r.status === "running";
  const pickedIdx = picked === null ? -1 : views.findIndex((s) => s.name === picked);
  const g = useMemo(() => buildStepGraph(views, pickedIdx >= 0 ? pickedIdx : null, enfants), [views, pickedIdx, enfants]);
  const rows = useMemo(() => rowsOf(report.steps), [report.steps]);
  const step = pickedIdx >= 0 ? views[pickedIdx] : null;
  const toggle = (name: string | null) => setPicked(name === picked ? null : name);
  const onNode = (id: string) => { if (id.startsWith(KID_PREFIX)) { navigate(`/runs/${encodeURIComponent(id.slice(KID_PREFIX.length))}`); return; } const m = /^s(\d+)$/.exec(id); if (m && views[Number(m[1])]) toggle(views[Number(m[1])].name); };
  const fitKey = g.nodes.length;
  const tabs: [Tab, string, typeof ListTree][] = [["supervision", "Supervision", Activity], ["synthese", "Synthèse", ListTree], ["flow", "Flow", Workflow], ["logs", "Logs", ScrollText]];
  return (
    <section className="space-y-4">
      {running && <Direct r={r} views={views} now={now} />}
      {report.summary && report.summary !== "en cours" && <p>{report.summary}</p>}
      <div role="tablist" className="tabs tabs-border">
        {tabs.map(([k, l, I]) => <button key={k} role="tab" type="button" className={`tab gap-1.5 ${tab === k ? "tab-active" : ""}`} onClick={() => setTab(k)} data-testid={`onglet-${k}`}><I size={14} />{l}</button>)}
      </div>
      {tab === "supervision" && (
        <div className="grid gap-4 xl:grid-cols-[minmax(0,5fr)_minmax(0,7fr)]" data-testid="supervision">
          <div className="space-y-4 min-w-0">
            {views.length === 0
              ? <div className="ui-vide px-6 py-10 text-center text-sm text-base-content/70">{running ? "La première étape n'a pas encore démarré." : "Aucune étape enregistrée."}</div>
              : <FlowCanvas nodes={g.nodes} edges={g.edges} nodeTypes={stepNodeTypes} minimap={false} height={Math.min(g.height, 520)} fitKey={fitKey} onNodeClick={onNode} onPaneClick={() => setPicked(null)} />}
            {step && <StepPanel step={step} run={r} onClose={() => setPicked(null)} />}
          </div>
          <ConsoleLogs events={r.events} steps={views} active={picked} onPick={setPicked} running={running} hauteur="32rem" />
        </div>
      )}
      {tab === "synthese" && (
        <div className="space-y-5" data-testid="synthese">
          <Tally run={r} />
          <Enfants liste={enfants} />
          <ElementCards rows={rows} />
          {report.findings.length > 0 && (
            <div className="space-y-2">
              <h3 className="font-semibold">Constats</h3>
              <div className="grid gap-2 md:grid-cols-2">
                {report.findings.map((f, i) => (
                  <div key={i} className="rounded-box border border-base-300 bg-base-100 px-3 py-2"><div className="flex items-center gap-2"><SeverityBadge severity={f.severity} /><span className="font-mono text-xs">{f.code}</span></div><div className="text-sm mt-1"><span className="font-mono">{f.subject}</span> : {f.message}</div></div>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
      {tab === "flow" && (
        <div className={`grid gap-4 ${step ? "lg:grid-cols-[1fr_22rem]" : ""}`}>
          <FlowCanvas nodes={g.nodes} edges={g.edges} nodeTypes={stepNodeTypes} minimap={false} height={g.height} fitKey={fitKey} onNodeClick={onNode} onPaneClick={() => setPicked(null)} />
          {step && <StepPanel step={step} run={r} onClose={() => setPicked(null)} />}
        </div>
      )}
      {tab === "logs" && <ConsoleLogs events={r.events} steps={views} active={picked} onPick={setPicked} running={running} hauteur="40rem" />}
    </section>
  );
}

/** Types de tâche qui prennent le verrou d'une ressource (un seul déploiement actif par ressource). */
const DEPLOY_TASKS = ["deploiement"];

/** Ce que la tâche dit d'elle-même quand elle ne suit pas le cours normal : interruption (cause), attente de reprise, verrou tenu. */
function Notices({ r, me }: { r: Run; me: Me }) {
  const cause = r.events.filter((e) => e.step === "reprise").at(-1)?.message ?? r.report?.summary;
  const alias = typeof r.params?.ressource === "string" ? (r.params.ressource as string) : null;
  return (
    <>
      {r.status === "interrupted" && (
        <div role="alert" className="alert alert-warning" data-testid="avis-interrompue">
          <OctagonX size={18} /><div><div className="font-semibold">Tâche interrompue</div><div className="text-sm">{cause}</div></div>
        </div>
      )}
      {r.status === "running" && r.resume && (
        <div role="status" className="alert alert-info" data-testid="avis-reprise">
          <RotateCw size={18} />
          <div>
            <div className="font-semibold">Redéploiement du deployer en cours : reprise au redémarrage</div>
            <div className="text-sm">
              Cette tâche a déclenché le déploiement de {r.resume.resource} (version attendue <code>{r.resume.expected_version}</code>) : le service s'arrête pour être remplacé.
              Au démarrage de la nouvelle version, la tâche est reprise, la version et <code>/healthz</code> sont vérifiés, puis elle se termine (délai : {fmtDate(r.resume.deadline)}).
            </div>
          </div>
        </div>
      )}
      {r.status === "running" && !r.resume && alias && DEPLOY_TASKS.includes(r.pipeline) && (
        <div role="status" className="alert" data-testid="avis-verrou">
          <Lock size={18} />
          <div className="flex-1"><div className="font-semibold">Cette tâche tient le verrou de {alias}</div><div className="text-sm">Aucun autre déploiement de cette ressource ne peut démarrer tant qu'elle tourne. Si elle est restée bloquée, elle peut être débloquée.</div></div>
          <Debloquer alias={alias} canUnlock={me.role === "operator"} holder={`la tâche ${r.id}`} />
        </div>
      )}
    </>
  );
}

export default function RunDetail({ me }: { me: Me }) {
  const [tab, setTab] = useState<Tab | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const initial = useRef<Tab | null>(null);
  const { id = "" } = useParams();
  const run = useAsync(() => api.run(id), [id], (v) => (v?.status === "running" ? 1000 : null));
  const r = run.data;
  const pipelines = useAsync(api.pipelines, []);
  // Tâches enfants (lancées par celle-ci) et tâche parente (si celle-ci est un enfant) : relues tant que l'une d'elles tourne.
  const enfantsRes = useAsync(() => api.search({ parent: id, limit: 200, tri: "debut", ordre: "asc" }), [id], (v) => (r?.status === "running" || v?.taches.some((t) => t.status === "running") ? 2000 : null));
  const enfants = useMemo(() => enfantsRes.data?.taches ?? [], [enfantsRes.data]);
  const parent = useAsync(() => (r?.parent_id ? api.run(r.parent_id) : Promise.resolve(null)), [r?.parent_id]);
  // Une tâche qui tourne s'ouvre sur la supervision (flow + logs côte à côte), une tâche finie sur la synthèse ; ensuite l'onglet choisi est conservé.
  if (r && initial.current === null) initial.current = r.status === "running" ? "supervision" : "synthese";
  const [now, setNow] = useState(() => Date.now());
  const running = r?.status === "running";
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);
  const views = useMemo(() => (r ? stepViews(r, running ? now : 0) : []), [r, running, now]);
  if (run.error) {
    const genre = genreDe(run.error);
    return (
      <PageErreur genre={genre} testId="run-introuvable" detail={`${id} : ${run.error.message}`} onReessayer={genre === "introuvable" ? undefined : run.reload}
        {...(genre === "introuvable" && { titre: "Exécution introuvable", message: "Aucune exécution ne porte cet identifiant. Elle a peut-être été purgée, ou le lien est incomplet." })}>
        <Link className="btn btn-sm" to="/executions"><ListTree size={14} /> Voir les exécutions</Link>
      </PageErreur>
    );
  }
  if (!r) return <span className="loading loading-spinner" />;
  return (
    <div className="space-y-6">
      <PageHero icon={Workflow} titre={<span className="font-mono">{r.id}</span>}
        sousTitre={r.parent_id ? <Link className="link link-primary inline-flex items-center gap-1" to={`/runs/${encodeURIComponent(r.parent_id)}`} data-testid="lien-parent"><CornerLeftUp size={13} />Tâche enfant de {parent.data ? `${parent.data.pipeline} · ` : ""}<span className="font-mono">{r.parent_id}</span></Link> : undefined}>
        <StatusBadge status={r.status} reprise={!!r.resume} />
      </PageHero>
      <Notices r={r} me={me} />
      {r.pipeline === "cluster-redemarrage" && (r.status === "failed" || r.status === "interrupted") && r.params?.apercu !== true && typeof r.params?.cluster === "string" && (
        <div role="status" className="alert alert-warning" data-testid="reprendre-cluster">
          <RotateCw size={18} /><span className="flex-1 text-sm">Le cluster peut être dans un état intermédiaire : la reprise saute les membres déjà terminés et rejoue les vérifications sur l'état réel.</span>
          <Link className="btn btn-sm cursor-pointer" to={`/clusters/${encodeURIComponent(r.params.cluster)}/redemarrage?reprise=${encodeURIComponent(r.id)}${Array.isArray(r.params.groupes_optionnels) && r.params.groupes_optionnels.length > 0 ? `&groupes=${encodeURIComponent(r.params.groupes_optionnels.join(","))}` : ""}${Array.isArray(r.params.membres) && r.params.membres.length > 0 ? `&membres=${encodeURIComponent(r.params.membres.join(","))}` : ""}`}>Reprendre</Link>
        </div>
      )}
      <div className="stats stats-vertical sm:stats-horizontal bg-base-100 border border-base-300 w-full">
        <div className="stat"><div className="stat-title">Pipeline</div><div className="stat-value text-lg">{r.pipeline}</div></div>
        <div className="stat"><div className="stat-title">Déclencheur</div><div className="stat-value text-lg">{r.trigger.actor}</div><div className="stat-desc">{r.trigger.kind}</div></div>
        <div className="stat"><div className="stat-title">Début</div><div className="stat-value text-lg">{fmtDate(r.started_at)}</div></div>
        <div className="stat"><div className="stat-title">Durée</div><div className="stat-value text-lg tabular-nums">{fmtDuration(r.started_at, r.finished_at)}</div></div>
      </div>

      <ReportTabs r={r} views={views} tab={tab ?? initial.current ?? "synthese"} setTab={setTab} picked={picked} setPicked={setPicked} now={now} enfants={enfants} />

      <EntreesRun run={r} spec={pipelines.data?.find((p) => p.id === r.pipeline)} />
    </div>
  );
}
