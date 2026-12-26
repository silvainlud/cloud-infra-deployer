// Bandeau global : un redémarrage de cluster est en cours (visible depuis toutes les pages). Interroge /api/clusters toutes les 15 s ;
// silencieux si la fonctionnalité n'est pas montée ou si la requête échoue.
import { Loader2 } from "lucide-react";
import { Link } from "react-router-dom";
import { clustersApi } from "../clustersApi";
import { fmtTime } from "../format";
import { useAsync } from "../hooks";

export function BandeauCluster() {
  const l = useAsync(clustersApi.liste, [], () => 15000);
  const en = l.data?.clusters.filter((c) => c.en_operation) ?? [];
  if (en.length === 0) return null;
  return (
    <div role="alert" className="alert alert-info rounded-none py-2 text-sm" data-testid="bandeau-cluster">
      <Loader2 size={16} className="animate-spin" />
      <span>{en.map((c, i) => (
        <span key={c.cluster}>{i > 0 && " ; "}Redémarrage de <Link className="link font-medium" to={`/clusters/${encodeURIComponent(c.cluster)}`}>{c.titre}</Link> en cours depuis {fmtTime(c.en_operation!.depuis)}</span>
      ))}</span>
    </div>
  );
}
