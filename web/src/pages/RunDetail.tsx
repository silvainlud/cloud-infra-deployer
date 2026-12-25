import { ArrowLeft } from "lucide-react";
import { Link, useParams } from "react-router-dom";
import { api } from "../api";
import { SeverityBadge, StatusBadge } from "../components/Badges";
import { fmtDate, fmtDuration, fmtTime } from "../format";
import { useAsync } from "../hooks";
import type { StepReport } from "../types";

const stepCls = { ok: "badge-success", warning: "badge-warning", failed: "badge-error" } as const;
const stepLabel = { ok: "réussi", warning: "avertissement", failed: "échec" } as const;

/** Une étape dépliable : statut, durée, nombre d'éléments, puis chaque élément (type, clé, action, cause). */
function StepCard({ step: s, startOpen }: { step: StepReport; startOpen: boolean }) {
  const els = s.elements ?? [];
  return (
    <details className="collapse collapse-arrow bg-base-100 border border-base-300" open={startOpen} data-testid="etape">
      <summary className="collapse-title min-h-0 py-2 flex flex-wrap items-center gap-2">
        <span className={`badge badge-sm ${stepCls[s.status]}`}>{stepLabel[s.status]}</span>
        <span className="font-medium">{s.name}</span>
        <span className="text-xs text-base-content/60">{s.duration_ms} ms{s.items ? ` · ${s.items} élément(s)` : ""}{s.started_at ? ` · ${fmtTime(s.started_at)}` : ""}</span>
        {s.detail && <span className="text-xs text-base-content/70 truncate">{s.detail}</span>}
      </summary>
      {els.length > 0 && (
        <div className="collapse-content overflow-x-auto">
          <table className="table table-xs">
            <thead><tr><th>Type</th><th>Clé</th><th>Namespace</th><th>Action</th><th>Détail</th></tr></thead>
            <tbody>
              {els.map((e, i) => (
                <tr key={i} className={e.status === "failed" ? "text-error" : e.status === "warning" ? "text-warning" : ""}>
                  <td>{e.kind}</td><td className="font-mono">{e.key}</td><td>{e.namespace ?? ""}</td><td>{e.action}</td><td>{e.detail ?? ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </details>
  );
}

const levelCls = { debug: "text-base-content/50", info: "", warn: "text-warning", error: "text-error" } as const;

export default function RunDetail() {
  const { id = "" } = useParams();
  const run = useAsync(() => api.run(id), [id], (v) => (v?.status === "running" ? 1000 : null));
  const r = run.data;
  if (run.error) return <div role="alert" className="alert alert-error">{run.error.message}</div>;
  if (!r) return <span className="loading loading-spinner" />;
  return (
    <div className="space-y-6">
      <Link to="/runs" className="btn btn-ghost btn-sm"><ArrowLeft size={16} /> Exécutions</Link>
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="text-2xl font-semibold font-mono">{r.id}</h1>
        <StatusBadge status={r.status} />
      </div>
      <div className="stats stats-vertical sm:stats-horizontal bg-base-100 border border-base-300 w-full">
        <div className="stat"><div className="stat-title">Pipeline</div><div className="stat-value text-lg">{r.pipeline}</div></div>
        <div className="stat"><div className="stat-title">Déclencheur</div><div className="stat-value text-lg">{r.trigger.actor}</div><div className="stat-desc">{r.trigger.kind}</div></div>
        <div className="stat"><div className="stat-title">Début</div><div className="stat-value text-lg">{fmtDate(r.started_at)}</div></div>
        <div className="stat"><div className="stat-title">Durée</div><div className="stat-value text-lg">{fmtDuration(r.started_at, r.finished_at)}</div></div>
      </div>

      {r.report && (
        <section className="space-y-4">
          <h2 className="text-xl font-semibold">Rapport</h2>
          <p>{r.report.summary}</p>
          <div className="space-y-2" data-testid="etapes">
            {r.report.steps.map((s, i) => (
              <StepCard key={`${i}-${s.name}`} step={s} startOpen={s.status !== "ok"} />
            ))}
          </div>
          {r.report.findings.length > 0 && (
            <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
              <table className="table table-sm">
                <thead><tr><th>Gravité</th><th>Code</th><th>Objet</th><th>Message</th></tr></thead>
                <tbody>
                  {r.report.findings.map((f, i) => (
                    <tr key={i}><td><SeverityBadge severity={f.severity} /></td><td className="font-mono text-xs">{f.code}</td><td>{f.subject}</td><td>{f.message}</td></tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </section>
      )}

      <section>
        <h2 className="text-xl font-semibold mb-2">Traces</h2>
        <pre className="bg-neutral text-neutral-content rounded-box p-4 text-xs overflow-x-auto max-h-[28rem]">
          {r.events.map((e, i) => (
            <div key={i} className={levelCls[e.level]}>
              <span className="opacity-60">{fmtTime(e.at)}</span> {e.level.toUpperCase().padEnd(5)} [{e.step}] {e.message}
            </div>
          ))}
          {r.status === "running" && <div className="opacity-60">… en cours</div>}
        </pre>
      </section>
    </div>
  );
}
