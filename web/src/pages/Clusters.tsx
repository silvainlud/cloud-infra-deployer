// Page « Clusters » : une carte par cluster redémarrable (état, membres, mode d'écriture). Lecture seule ; le détail est dans /clusters/<nom>.
import { Boxes, ChevronRight, Loader2, ShieldAlert } from "lucide-react";
import { Link, useNavigate } from "react-router-dom";
import { ETAT_GLOBAL, MODE_ECRITURE, clustersApi, type ResumeCluster } from "../clustersApi";
import { fmtTime } from "../format";
import { useAsync } from "../hooks";
import { EtatVide, PageHero, PastilleUi } from "../components/PageHero";

function CarteCluster({ c }: { c: ResumeCluster }) {
  const nav = useNavigate();
  const etat = ETAT_GLOBAL[c.en_operation ? "enoperation" : !c.etat || c.etat.perime ? "inconnu" : c.etat.etat];
  const ouvrir = () => nav(`/clusters/${encodeURIComponent(c.cluster)}`);
  return (
    <article role="button" tabIndex={0} aria-label={`Cluster ${c.titre}`} data-cluster={c.cluster}
      className={`card bg-base-100 border border-base-300 ui-carte ui-entree cursor-pointer ${etat.carte}`}
      onClick={ouvrir} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); ouvrir(); } }}>
      <div className="card-body gap-3 p-4">
        <div className="flex items-start justify-between gap-2">
          <h2 className="font-semibold text-lg min-w-0 truncate">{c.titre}</h2>
          <PastilleUi ton={etat.ton}>{etat.label}</PastilleUi>
        </div>
        <div className="flex flex-wrap gap-1.5">
          {c.membres.map((m) => <span key={m.id} className="ui-pastille" data-ton="neutre">{m.titre}</span>)}
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-base-content/60">
          <span>{MODE_ECRITURE[c.mode_ecriture]}</span>
          {c.etat && <span>lu à {fmtTime(c.etat.lu_a)}</span>}
          {c.etat?.perime && <span className="text-warning">État à actualiser</span>}
          {c.lecture_en_echec && <span className="text-warning">Lecture automatique en échec</span>}
          {c.en_operation && <span className="inline-flex items-center gap-1 text-info"><Loader2 size={12} className="animate-spin" />depuis {fmtTime(c.en_operation.depuis)}</span>}
          {c.etat?.alerte && <span className="inline-flex items-center gap-1 text-warning"><ShieldAlert size={12} />{c.etat.alerte}</span>}
          <ChevronRight size={14} className="ml-auto" aria-hidden />
        </div>
      </div>
    </article>
  );
}

export default function Clusters() {
  const liste = useAsync(clustersApi.liste, [], (v) => (v?.clusters.some((c) => c.en_operation) ? 5000 : 15000));
  const d = liste.data;
  return (
    <div className="space-y-6">
      <PageHero icon={Boxes} titre="Clusters" sousTitre="Redémarrage ordonné des services en cluster, membre par membre, sans coupure." />
      {liste.error && <div role="alert" className="alert alert-error">{liste.error.message}</div>}
      {liste.loading && !d && <div className="grid place-items-center py-10"><span className="loading loading-spinner loading-lg" /></div>}
      {d?.problemes.map((p) => <div key={p} role="alert" className="alert alert-warning text-sm">{p}</div>)}
      {d && d.clusters.length === 0 && (
        <EtatVide icon={Boxes} titre="Aucun cluster défini">
          Les définitions se trouvent dans <code>src/project/deployer/config/clusters/&lt;nom&gt;.yaml</code> du dépôt cloud-infra. Vérifiez-les avec <code>valider-clusters</code>.
        </EtatVide>
      )}
      {d && d.clusters.length > 0 && (
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
          {d.clusters.map((c) => <CarteCluster key={c.cluster} c={c} />)}
        </div>
      )}
      {d && <p className="text-xs text-base-content/60">Mode du service : {MODE_ECRITURE[d.mode]}. <Link className="link" to="/executions">Voir les exécutions</Link></p>}
    </div>
  );
}
