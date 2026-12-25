import { Link } from "react-router-dom";
import { api } from "../api";
import { StatusBadge } from "../components/Badges";
import { fmtDate, fmtDuration } from "../format";
import { useAsync } from "../hooks";

export default function Runs() {
  const runs = useAsync(api.runs, [], (v) => (v?.some((r) => r.status === "running") ? 1000 : null));
  return (
    <div>
      <h1 className="text-2xl font-semibold mb-4">Exécutions</h1>
      <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
        <table className="table">
          <thead><tr><th>Exécution</th><th>Pipeline</th><th>Déclencheur</th><th>État</th><th>Début</th><th>Durée</th><th>Résumé</th></tr></thead>
          <tbody>
            {runs.data?.map((r) => (
              <tr key={r.id} className="hover:bg-base-200">
                <td><Link className="link link-primary font-mono text-sm" to={`/runs/${r.id}`}>{r.id}</Link></td>
                <td>{r.pipeline}</td>
                <td>{r.trigger.kind} · {r.trigger.actor}</td>
                <td><StatusBadge status={r.status} /></td>
                <td>{fmtDate(r.started_at)}</td>
                <td>{fmtDuration(r.started_at, r.finished_at)}</td>
                <td className="text-base-content/70">{r.summary}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
