// Page de validation du brouillon « Liens Coolify » (pleine page, étape dans l'URL : ?etape=recap|diffs|verifs|creation|resultat).
// Ne parle que du brouillon des liens Coolify et de sa pull request ; aucune référence à l'autre brouillon.
import { Link2 } from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { api } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import { ValidationWizard, etapeDepuisUrl, urlDeLEtape } from "../components/ValidationBrouillon";
import type { Me } from "../types";

export default function ValiderLiens({ me }: { me: Me }) {
  const nav = useNavigate();
  const [sp, setSp] = useSearchParams();
  const suivi = useAsync(api.liensSuivi, []);
  const local = useAsync(api.conformiteLocal, []);
  if ((suivi.loading && !suivi.data) || (local.loading && !local.data)) return <div className="space-y-3" aria-busy="true" data-testid="chargement-validation"><div className="skeleton h-10 w-full" /><div className="skeleton h-40 w-full" /></div>;
  if (!suivi.data || !local.data) return <div role="alert" className="alert alert-error">{(suivi.error ?? local.error)?.message ?? "Chargement impossible"}</div>;
  const elements = local.data.stacks.filter((x) => x.brouillon === "en_attente").map((x) => ({ id: x.stack, titre: x.stack, detail: x.proposition?.fichier }));
  return (
    <div className="ui-sections">
    <PageHero icon={Link2} titre="Valider le brouillon" sousTitre="Liens Coolify : récapitulatif, diffs, vérifications puis pull request." />
    <ValidationWizard titre="Liens Coolify" suivi={suivi.data} canEdit={me.role === "operator"} elements={elements}
      retirer={async (id) => { await api.conformiteBrouillon(id, "retirer"); await Promise.all([suivi.reload(), local.reload()]); }}
      creer={api.liensPr} apresCreation={() => Promise.all([suivi.reload(), local.reload()])}
      etape={etapeDepuisUrl(sp.get("etape"))} onEtape={(e, remplacer) => setSp({ etape: urlDeLEtape(e) }, { replace: !!remplacer })}
      onFermer={() => nav("/liens-coolify")} />
    </div>
  );
}
