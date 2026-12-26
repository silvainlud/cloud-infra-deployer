// Pages « Traefik » et « Crons » : dernières synchronisations reçues par le proxy de déploiement (lecture seule). Les crons n'ont plus
// de route d'état : l'historique est la recherche de tâches `crons-synchronisation` (GET /api/tasks, résultat joint).
import { FilAriane, SECTION } from "../components/PageHero";
import { Clock } from "lucide-react";
import { Link } from "react-router-dom";
import { api } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";

interface CronElement { type: string; cle: string; slug: string; etat: string; detail?: string }
interface CronsOp { id: string; etat: string; dry_run: boolean; ressource: string; commit?: string; debut: string; fin?: string; erreur?: string; rapport?: { elements: CronElement[]; avertissements?: string[]; echecs: number } }
/** Résultat enregistré d'une tâche `crons-synchronisation` (sans URL de ping). */
interface CronsResult { etat?: string; dry_run?: boolean; ressource?: string; commit?: string; erreur?: string; rapport?: CronsOp["rapport"] }

const stateClass = (s: string) =>
  s === "reussi" || s === "cree" || s === "inchange" || s === "mis_a_jour" || s === "adopte" || s === "supprime" ? "badge-success"
  : s === "echec" ? "badge-error" : s === "en_cours" ? "badge-info" : "badge-ghost";
const Badge = ({ s }: { s: string }) => <span className={`badge ${stateClass(s)}`}>{s}</span>;

export { default as TraefikPage } from "./Traefik";

export function CronsPage() {
  const v = useAsync(async () => (await api.search<CronsResult>({ pipeline: "crons-synchronisation", avec: "resultat", limit: 50 })).taches.map((t): CronsOp => ({
    id: t.id, etat: t.status === "running" ? "en_cours" : t.resultat?.etat ?? (t.status === "succeeded" ? "reussi" : "echec"),
    dry_run: t.resultat?.dry_run ?? t.params?.dry_run !== false, ressource: t.resultat?.ressource ?? t.params?.plan?.ressource ?? "",
    commit: t.resultat?.commit ?? t.params?.commit, debut: t.started_at, fin: t.finished_at ?? undefined,
    erreur: t.resultat?.erreur || ((t.status === "failed" || t.status === "interrupted") && !t.resultat?.rapport ? t.summary ?? undefined : undefined), rapport: t.resultat?.rapport,
  })), [], (d) => (d?.some((o) => o.etat === "en_cours") ? 2000 : null));
  if (v.error) return <div className="alert alert-error">{v.error.message}</div>;
  if (!v.data) return <span className="loading loading-spinner" />;
  return (
    <div className="space-y-4">
      <FilAriane chemin={[{ label: SECTION.infrastructure }, { label: "Crons" }]} />
      <header className="ui-hero flex items-center gap-4"><div className="ui-hero-icone" aria-hidden><Clock size={28} strokeWidth={1.75} /></div><h1 className="text-2xl font-bold tracking-tight">Crons</h1></header>
      {(
        <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
          <table className="table">
            <thead><tr><th>Opération</th><th>Ressource</th><th>Mode</th><th>État</th><th>Commit</th><th>Début</th><th>Éléments</th></tr></thead>
            <tbody>
              {v.data.length === 0 && <tr><td colSpan={7} className="text-base-content/60">Aucune opération.</td></tr>}
              {v.data.map((o) => (
                <tr key={o.id} className="align-top">
                  <td className="font-mono text-sm"><Link className="link" to={`/runs/${o.id}`}>{o.id}</Link></td><td>{o.ressource}</td>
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
