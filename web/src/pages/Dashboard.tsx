import { Play, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { api } from "../api";
import { StatusBadge } from "../components/Badges";
import { FicheEntrees } from "../components/Entrees";
import { fmtDate, fmtDuration } from "../format";
import { useAsync } from "../hooks";
import type { Me } from "../types";

export default function Dashboard({ me }: { me: Me }) {
  const nav = useNavigate();
  const pipelines = useAsync(api.pipelines, []);
  const runs = useAsync(api.runs, [], (v) => (Array.isArray(v) && v.some((r) => r.status === "running") ? 1000 : null));
  const [launching, setLaunching] = useState<string>();
  const [error, setError] = useState<string>();
  const canLaunch = me.role === "operator";

  const launch = async (id: string) => {
    setLaunching(id); setError(undefined);
    try { const { id: runId } = await api.launch(id); nav(`/runs/${runId}`); }
    catch (e) { setError((e as Error).message); }
    finally { setLaunching(undefined); }
  };

  return (
    <div className="space-y-8">
      <section>
        <h1 className="text-2xl font-semibold mb-4">Pipelines</h1>
        {/* Les pipelines à entrées obligatoires (ex. déploiement d'une application) se lancent depuis leur page dédiée. */}
        {error && <div role="alert" className="alert alert-error mb-4">{error}</div>}
        {pipelines.error && <div role="alert" data-testid="erreur-pipelines" className="alert alert-error mb-4">Pipelines indisponibles : {pipelines.error.message}</div>}
        <div className="grid gap-4 md:grid-cols-2">
          {pipelines.data?.filter((p) => !p.inputs?.some((i) => i.required)).map((p) => (
            <div key={p.id} className="card bg-base-100 border border-base-300">
              <div className="card-body">
                <h2 className="card-title">{p.title}{p.read_only && <span className="badge badge-outline badge-sm">lecture seule</span>}</h2>
                <p className="text-base-content/70">{p.description}</p>
                <FicheEntrees p={p} />
                <div className="card-actions justify-end">
                  <button className="btn btn-primary btn-sm" disabled={!canLaunch || !p.launchable || launching === p.id} onClick={() => launch(p.id)}
                    title={canLaunch ? "" : "Rôle opérateur requis"}>
                    <Play size={16} /> Lancer
                  </button>
                </div>
              </div>
            </div>
          ))}
        </div>
        {pipelines.data?.some((p) => p.inputs?.some((i) => i.required)) && (
          <div className="mt-6 space-y-3" data-testid="pipelines-a-entrees">
            <h2 className="text-lg font-semibold">Pipelines à entrées obligatoires</h2>
            <div className="grid gap-4 md:grid-cols-2">
              {pipelines.data.filter((p) => p.inputs?.some((i) => i.required)).map((p) => (
                <div key={p.id} className="card bg-base-100 border border-base-300"><div className="card-body">
                  <h3 className="card-title text-base">{p.title}<span className="badge badge-ghost badge-sm font-mono">{p.id}</span></h3>
                  <p className="text-base-content/70">{p.description}</p>
                  <FicheEntrees p={p} />
                </div></div>
              ))}
            </div>
          </div>
        )}
      </section>
      <section>
        <div className="flex items-center justify-between mb-4">
          <h1 className="text-2xl font-semibold">Dernières exécutions</h1>
          <button className="btn btn-ghost btn-sm" onClick={runs.reload}><RefreshCw size={16} /> Actualiser</button>
        </div>
        {runs.error && <div role="alert" data-testid="erreur-executions" className="alert alert-error mb-4">Exécutions indisponibles : {runs.error.message}</div>}
        <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
          <table className="table">
            <thead><tr><th>Exécution</th><th>Pipeline</th><th>État</th><th>Début</th><th>Durée</th><th>Résumé</th></tr></thead>
            <tbody>
              {runs.data?.slice(0, 50).map((r) => (
                <tr key={r.id} className="hover:bg-base-200">
                  <td><Link className="link link-primary font-mono text-sm" to={`/runs/${r.id}`}>{r.id}</Link></td>
                  <td>{r.pipeline}</td>
                  <td><StatusBadge status={r.status} /></td>
                  <td>{fmtDate(r.started_at)}</td>
                  <td>{fmtDuration(r.started_at, r.finished_at)}</td>
                  <td className="text-base-content/70">{r.summary}</td>
                </tr>
              ))}
              {runs.data?.length === 0 && <tr><td colSpan={6} className="text-center text-base-content/60 py-8">Aucune exécution pour l'instant.</td></tr>}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}
