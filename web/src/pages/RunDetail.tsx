import { ListTree, Lock, OctagonX, RotateCw, ScrollText, Workflow, X } from "lucide-react";
import { PageHero } from "../components/PageHero";
import { useMemo, useState } from "react";
import { Link, useParams } from "react-router-dom";
import { api } from "../api";
import { SeverityBadge, StatusBadge } from "../components/Badges";
import { Debloquer } from "../components/Debloquer";
import { EntreesRun } from "../components/Entrees";
import { fmtDate, fmtDuration, fmtTime } from "../format";
import { useAsync } from "../hooks";
import FlowCanvas from "../flow/FlowCanvas";
import { buildStepGraph, StatusIcon, stepNodeTypes, STEP_TONE } from "../flow/stepGraph";
import { ElementCards, hint, LinkChip, rowsOf, Tally } from "../report/Summary";
import type { Me, Run, StepReport } from "../types";

type Tab = "synthese" | "flow" | "logs";

/** Panneau latéral d'une étape du flow : cause d'échec, éléments, traces de l'étape. */
function StepPanel({ step, run, onClose }: { step: StepReport; run: Run; onClose: () => void }) {
  const els = step.elements ?? [];
  const traces = run.events.filter((e) => e.step === step.name);
  const h = step.status !== "ok" ? hint(step.detail) : null;
  return (
    <aside className="rounded-box border border-base-300 bg-base-100 p-4 space-y-3 overflow-y-auto max-h-[640px]" data-testid="panneau-etape">
      <div className="flex items-start gap-2">
        <StatusIcon s={step.status} />
        <div className="flex-1"><div className="font-semibold">{step.name}</div><div className="text-xs text-base-content/60">{STEP_TONE[step.status].label} · {step.duration_ms} ms{step.started_at ? ` · ${fmtTime(step.started_at)}` : ""}</div></div>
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

function Logs({ r }: { r: Run }) {
  return (
    <pre className="bg-neutral text-neutral-content rounded-box p-4 text-xs overflow-x-auto max-h-[36rem]" data-testid="logs">
      {r.events.map((e, i) => (
        <div key={i} className={levelCls[e.level]}>
          <span className="opacity-60">{fmtTime(e.at)}</span> {e.level.toUpperCase().padEnd(5)} [{e.step}] {e.message}
        </div>
      ))}
      {r.status === "running" && <div className="opacity-60">… en cours</div>}
    </pre>
  );
}

function ReportTabs({ r, tab, setTab, picked, setPicked }: { r: Run; tab: Tab; setTab: (t: Tab) => void; picked: number | null; setPicked: (i: number | null) => void }) {
  const report = r.report!;
  const g = useMemo(() => buildStepGraph(report.steps, picked), [report.steps, picked]);
  const rows = useMemo(() => rowsOf(report.steps), [report.steps]);
  const step = picked !== null ? report.steps[picked] : null;
  const tabs: [Tab, string, typeof ListTree][] = [["synthese", "Synthèse", ListTree], ["flow", "Flow", Workflow], ["logs", "Logs", ScrollText]];
  return (
    <section className="space-y-4">
      <p>{report.summary}</p>
      <div role="tablist" className="tabs tabs-border">
        {tabs.map(([k, l, I]) => <button key={k} role="tab" type="button" className={`tab gap-1.5 ${tab === k ? "tab-active" : ""}`} onClick={() => setTab(k)} data-testid={`onglet-${k}`}><I size={14} />{l}</button>)}
      </div>
      {tab === "synthese" && (
        <div className="space-y-5" data-testid="synthese">
          <Tally run={r} />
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
          <FlowCanvas nodes={g.nodes} edges={g.edges} nodeTypes={stepNodeTypes} minimap={false} height={g.height} onNodeClick={(id) => { const m = /^s(\d+)$/.exec(id); if (m) setPicked(Number(m[1])); }} onPaneClick={() => setPicked(null)} />
          {step && <StepPanel step={step} run={r} onClose={() => setPicked(null)} />}
        </div>
      )}
      {tab === "logs" && <Logs r={r} />}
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
  const [tab, setTab] = useState<Tab>("synthese");
  const [picked, setPicked] = useState<number | null>(null);
  const { id = "" } = useParams();
  const run = useAsync(() => api.run(id), [id], (v) => (v?.status === "running" ? 1000 : null));
  const r = run.data;
  const pipelines = useAsync(api.pipelines, []);
  if (run.error) return <div role="alert" className="alert alert-error">{run.error.message}</div>;
  if (!r) return <span className="loading loading-spinner" />;
  return (
    <div className="space-y-6">
      <PageHero icon={Workflow} titre={<span className="font-mono">{r.id}</span>}><StatusBadge status={r.status} reprise={!!r.resume} /></PageHero>
      <Notices r={r} me={me} />
      {r.pipeline === "cluster-redemarrage" && (r.status === "failed" || r.status === "interrupted") && r.params?.apercu !== true && typeof r.params?.cluster === "string" && (
        <div role="status" className="alert alert-warning" data-testid="reprendre-cluster">
          <RotateCw size={18} /><span className="flex-1 text-sm">Le cluster peut être dans un état intermédiaire : la reprise saute les membres déjà terminés et rejoue les vérifications sur l'état réel.</span>
          <Link className="btn btn-sm cursor-pointer" to={`/clusters/${encodeURIComponent(r.params.cluster)}/redemarrage?mode=${r.params.mode === "redeployer" ? "redeployer" : "redemarrer"}&reprise=${encodeURIComponent(r.id)}`}>Reprendre</Link>
        </div>
      )}
      <div className="stats stats-vertical sm:stats-horizontal bg-base-100 border border-base-300 w-full">
        <div className="stat"><div className="stat-title">Pipeline</div><div className="stat-value text-lg">{r.pipeline}</div></div>
        <div className="stat"><div className="stat-title">Déclencheur</div><div className="stat-value text-lg">{r.trigger.actor}</div><div className="stat-desc">{r.trigger.kind}</div></div>
        <div className="stat"><div className="stat-title">Début</div><div className="stat-value text-lg">{fmtDate(r.started_at)}</div></div>
        <div className="stat"><div className="stat-title">Durée</div><div className="stat-value text-lg">{fmtDuration(r.started_at, r.finished_at)}</div></div>
      </div>

      <EntreesRun run={r} spec={pipelines.data?.find((p) => p.id === r.pipeline)} />

      {r.report && <ReportTabs r={r} tab={tab} setTab={setTab} picked={picked} setPicked={setPicked} />}
    </div>
  );
}
