// Pages « Traefik » et « Crons » : dernières synchronisations reçues par le proxy de déploiement (lecture seule).
import { ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";

interface TargetResult { etat: string; erreur?: string; service_supprime?: boolean; [k: string]: unknown }
interface TraefikOp { id: string; type: string; etat: string; commit?: string; debut: string; fin?: string; cibles: Record<string, TargetResult> }
interface TraefikConfig { variables: Record<string, boolean>; equipe_coolify: string | null; manquant: string[]; complete: boolean; exemple_env: string }
interface TraefikRoute { stack: string; service: string | null; domaine: string | null; port: string | null; middlewares: string[] }
interface TraefikDepot {
  serveurs: { serveur: string; routes: TraefikRoute[] }[];
  synchronisation: { fichier: string; cibles: string[]; depots?: string[]; refs?: string[]; environnements?: string[]; workflows?: string[]; historique?: number } | null;
}
interface TraefikView {
  actif: boolean; source?: string; cibles?: string[]; verrou?: { verrou: boolean; id?: string; type?: string; bail?: string }; operations: TraefikOp[];
  configuration?: TraefikConfig; depot?: TraefikDepot;
}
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

/** État de la configuration : toujours explicite, avec ce qu'il reste à régler (noms de variables, jamais de valeurs). */
function TraefikConfigCard({ c, actif }: { c?: TraefikConfig; actif: boolean }) {
  if (!c) return null;
  return (
    <div className="bg-base-100 border border-base-300 rounded-box p-4 space-y-2" data-testid="traefik-config">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="font-semibold">Synchronisation Traefik</h2>
        {c.complete && actif ? <span className="badge badge-success">configurée</span> : <span className="badge badge-warning">non configurée</span>}
      </div>
      {c.complete ? (
        <p className="text-sm text-base-content/70">Variables réglées{c.equipe_coolify ? ` (équipe Coolify ${c.equipe_coolify})` : ""}. Les opérations reçues du proxy de déploiement apparaissent plus bas.</p>
      ) : (
        <>
          <p className="text-sm">Il manque : {c.manquant.map((m) => <code key={m} className="badge badge-outline mr-1 font-mono">{m}</code>)}</p>
          <p className="text-sm text-base-content/70">Exemple pour <code>.env.local</code> (valeurs à remplacer ; ne jamais commiter le jeton) :</p>
          <pre className="bg-neutral text-neutral-content rounded-box p-3 text-xs overflow-x-auto">{c.exemple_env}</pre>
        </>
      )}
    </div>
  );
}

/** Ce que le dépôt cloud-infra déclare, en lecture seule : routes par serveur et autorisations de traefik.yaml. */
function TraefikDepotCard({ d }: { d?: TraefikDepot }) {
  if (!d) return null;
  const sync = d.synchronisation;
  return (
    <div className="space-y-3" data-testid="traefik-depot">
      <h2 className="text-lg font-semibold">Déclaré dans cloud-infra (lecture seule)</h2>
      {d.serveurs.length === 0 && <div className="alert">Aucun <code>endpoint.md</code> trouvé dans le dépôt.</div>}
      {d.serveurs.map((s) => (
        <div key={s.serveur} className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
          <table className="table table-sm">
            <caption className="text-left px-4 py-2 font-medium">{s.serveur}</caption>
            <thead><tr><th>Stack</th><th>Service</th><th>Domaine</th><th>Port</th><th>Middlewares</th></tr></thead>
            <tbody>
              {s.routes.map((r, i) => (
                <tr key={i}><td className="font-mono">{r.stack}</td><td>{r.service ?? ""}</td><td>{r.domaine ?? <span className="text-base-content/50">aucun domaine déclaré</span>}</td><td>{r.port ?? ""}</td><td>{r.middlewares.join(", ")}</td></tr>
              ))}
            </tbody>
          </table>
        </div>
      ))}
      {sync && (
        <div className="bg-base-100 border border-base-300 rounded-box p-4 text-sm space-y-1">
          <div><span className="font-medium">Fichier</span> <code>{sync.fichier}</code></div>
          <div>Cibles : {sync.cibles.map((c) => <span key={c} className="badge badge-outline mr-1">{c}</span>)}</div>
          {sync.depots && <div>Dépôts autorisés : {sync.depots.join(", ")} · refs : {sync.refs?.join(", ")}</div>}
          {sync.workflows && <div>Workflows : {sync.workflows.join(", ")}</div>}
        </div>
      )}
    </div>
  );
}

export function TraefikPage() {
  const v = useAsync(() => get<TraefikView>("/api/traefik"), [], (d) => (d?.operations.some((o) => o.etat === "en_cours") ? 2000 : null));
  if (v.error) return <div className="alert alert-error">{v.error.message}</div>;
  if (!v.data) return <span className="loading loading-spinner" />;
  return (
    <div className="space-y-4">
      <h1 className="text-2xl font-semibold">Traefik</h1>
      <TraefikConfigCard c={v.data.configuration} actif={v.data.actif} />
      {!v.data.actif && !v.data.configuration && <Inactive what="Synchronisation Traefik non configurée (DEPLOY_TRAEFIK_FILE absent)." />}
      {v.data.actif && (
        <>
          <div className="bg-base-100 border border-base-300 rounded-box p-4 flex flex-wrap gap-4 items-center">
            <span>Cibles : {v.data.cibles?.length ? v.data.cibles.map((c) => <span key={c} className="badge badge-outline mr-1">{c}</span>) : <span className="text-base-content/60">aucune opération reçue pour l'instant</span>}</span>
            <span>Verrou : {v.data.verrou?.verrou ? <span className="badge badge-warning">{v.data.verrou.type} {v.data.verrou.id}</span> : <span className="badge badge-ghost">libre</span>}</span>
          </div>
          <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
            <table className="table">
              <thead><tr><th>Opération</th><th>Type</th><th>État</th><th>Commit</th><th>Début</th><th>Fin</th><th>Cibles</th></tr></thead>
              <tbody>
                {v.data.operations.length === 0 && <tr><td colSpan={7} className="text-base-content/60">Aucune synchronisation Traefik enregistrée : les opérations apparaissent ici quand le workflow du dépôt appelle le proxy.</td></tr>}
                {v.data.operations.map((o) => (
                  <tr key={o.id} className="align-top">
                    <td className="font-mono text-sm">{o.id}</td><td>{o.type}</td><td><Badge s={o.etat} /></td>
                    <td className="font-mono text-sm">{o.commit?.slice(0, 7)}</td><td>{fmtDate(o.debut)}</td><td>{o.fin ? fmtDate(o.fin) : ""}</td>
                    <td className="space-y-1">
                      {Object.entries(o.cibles).map(([c, r]) => (
                        <div key={c}><span className="font-mono text-sm mr-2">{c}</span><Badge s={r.etat} />{r.erreur && <span className="ml-2 text-error text-sm">{r.erreur}</span>}</div>
                      ))}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
      <TraefikDepotCard d={v.data.depot} />
    </div>
  );
}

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
