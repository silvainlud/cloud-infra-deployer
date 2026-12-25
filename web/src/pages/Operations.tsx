// Pages « Traefik » et « Crons » : dernières synchronisations reçues par le proxy de déploiement (lecture seule).
import { ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";

interface CronElement { type: string; cle: string; slug: string; etat: string; detail?: string }
interface CronsOp { id: string; etat: string; dry_run: boolean; ressource: string; commit?: string; debut: string; fin?: string; erreur?: string; rapport?: { elements: CronElement[]; avertissements?: string[]; echecs: number } }
interface CronsView { actif: boolean; operations: CronsOp[] }

const get = <T,>(path: string) =>
  fetch(path, { credentials: "same-origin", headers: { "X-Requested-With": "deployer" } }).then(async (r) => {
    if (!r.ok) throw new ApiError(r.status, (await r.json().catch(() => ({}))).message ?? `HTTP ${r.status}`);
    return r.json() as Promise<T>;
  });


const stateClass = (s: string) =>
  s === "reussi" || s === "cree" || s === "inchange" || s === "mis_a_jour" || s === "adopte" || s === "supprime" ? "badge-success"
  : s === "echec" ? "badge-error" : s === "en_cours" ? "badge-info" : "badge-ghost";
const Badge = ({ s }: { s: string }) => <span className={`badge ${stateClass(s)}`}>{s}</span>;

function Inactive({ what }: { what: string }) {
  return <div className="alert">{what}</div>;
}

export { default as TraefikPage } from "./Traefik";

export function CronsPage() {
  const v = useAsync(() => get<CronsView>("/api/crons"), [], (d) => (d?.operations.some((o) => o.etat === "en_cours") ? 2000 : null));
  if (v.error) return <div className="alert alert-error">{v.error.message}</div>;
  if (!v.data) return <span className="loading loading-spinner" />;
  return (
    <div className="space-y-4">
      <h1 className="text-2xl font-semibold">Crons</h1>
      {!v.data.actif ? <Inactive what="Aucune ressource n'a de bloc crons dans ressources.yaml." /> : (
        <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
          <table className="table">
            <thead><tr><th>Opération</th><th>Ressource</th><th>Mode</th><th>État</th><th>Commit</th><th>Début</th><th>Éléments</th></tr></thead>
            <tbody>
              {v.data.operations.length === 0 && <tr><td colSpan={7} className="text-base-content/60">Aucune opération.</td></tr>}
              {v.data.operations.map((o) => (
                <tr key={o.id} className="align-top">
                  <td className="font-mono text-sm">{o.id}</td><td>{o.ressource}</td>
                  <td>{o.dry_run ? <span className="badge badge-ghost">simulation</span> : <span className="badge badge-outline">application</span>}</td>
                  <td><Badge s={o.etat} />{o.erreur && <div className="text-error text-sm">{o.erreur}</div>}</td>
                  <td className="font-mono text-sm">{o.commit?.slice(0, 7)}</td><td>{fmtDate(o.debut)}</td>
                  <td className="space-y-1">
                    {o.rapport?.elements.map((e) => (
                      <div key={e.slug}><span className="font-mono text-sm mr-2">{e.cle}</span><Badge s={e.etat} />{e.detail && <span className="ml-2 text-sm text-base-content/70">{e.detail}</span>}</div>
                    ))}
                    {o.rapport?.avertissements?.map((a) => <div key={a} className="text-warning text-sm">⚠️ {a}</div>)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
