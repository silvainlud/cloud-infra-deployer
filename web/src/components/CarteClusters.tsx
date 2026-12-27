// Carte « Clusters » du tableau de bord : état de chaque cluster, opération en cours, alerte C4 (dernière opération en échec ou
// interrompue : le cluster peut être dans un état intermédiaire). Silencieuse si la fonctionnalité n'est pas montée.
import { AlertTriangle, Boxes, Loader2 } from "lucide-react";
import { Link } from "react-router-dom";
import { ETAT_GLOBAL, clustersApi } from "../clustersApi";
import { useAsync } from "../hooks";
import { PastilleUi } from "./PageHero";

export function CarteClusters() {
  const l = useAsync(clustersApi.liste, [], () => 30000);
  if (l.error || !l.data || l.data.clusters.length === 0) return null;
  return (
    <section className="card bg-base-100 border border-base-300 min-w-0 ui-carte ui-neutre" data-testid="carte-clusters">
      <div className="card-body p-4 gap-3">
        <h2 className="font-semibold flex items-center gap-2 text-base"><span className="text-base-content/60"><Boxes size={16} /></span>Clusters</h2>
        <div className="space-y-2">
          {l.data.clusters.map((c) => {
            const e = ETAT_GLOBAL[c.en_operation ? "enoperation" : !c.etat || c.etat.perime ? "inconnu" : c.etat.etat];
            return (
              <Link key={c.cluster} to={`/clusters/${encodeURIComponent(c.cluster)}`} className="block rounded-box border border-base-300 bg-base-200/50 px-3 py-2 hover:bg-base-200 transition-colors cursor-pointer">
                <div className="flex items-center justify-between gap-2"><span className="font-medium">{c.titre}</span><PastilleUi ton={e.ton}>{c.en_operation && <Loader2 size={12} className="animate-spin" />}{e.label}</PastilleUi></div>
                {c.etat?.alerte && <p className="text-xs text-warning flex items-center gap-1 mt-1"><AlertTriangle size={12} />{c.etat.alerte}</p>}
                {c.etat?.perime && <p className="text-xs text-warning">État à actualiser</p>}
                {c.lecture_en_echec && <p className="text-xs text-warning">Lecture automatique en échec</p>}
              </Link>
            );
          })}
        </div>
      </div>
    </section>
  );
}
