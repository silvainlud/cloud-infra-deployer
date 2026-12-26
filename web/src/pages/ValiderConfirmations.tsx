// Page de validation du brouillon « Confirmations » (pleine page, étape dans l'URL : ?etape=recap|diffs|verifs|creation|resultat).
// Ne parle que du brouillon des confirmations et de sa pull request ; aucune référence à l'autre brouillon.
import { ListChecks } from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { api } from "../api";
import { PageHero } from "../components/PageHero";
import { useAsync } from "../hooks";
import { ValidationWizard, etapeDepuisUrl, urlDeLEtape } from "../components/ValidationBrouillon";
import type { Me } from "../types";

export default function ValiderConfirmations({ me }: { me: Me }) {
  const nav = useNavigate();
  const [sp, setSp] = useSearchParams();
  const q = useAsync(api.confirmations, []);
  const t = useAsync(api.confirmationsSuivi, []);
  if ((q.loading && !q.data) || (t.loading && !t.data)) return <div className="space-y-3" aria-busy="true" data-testid="chargement-validation"><div className="skeleton h-10 w-full" /><div className="skeleton h-40 w-full" /></div>;
  if (!q.data || !t.data) return <div role="alert" className="alert alert-error">{(q.error ?? t.error)?.message ?? "Chargement impossible"}</div>;
  const elements = q.data.elements.filter((e) => e.etat !== "en_attente" && !e.proposee).map((e) => ({ id: e.id, titre: e.title, detail: `${e.etat === "confirme" ? "Confirmé" : "Infirmé"} · ${e.file}:${e.line}` }));
  return (
    <div className="ui-sections">
    <PageHero icon={ListChecks} titre="Valider le brouillon" sousTitre="Confirmations : récapitulatif, diffs, vérifications puis pull request." />
    <ValidationWizard titre="Confirmations" suivi={t.data} canEdit={me.role === "operator"} elements={elements}
      retirer={async (id) => { await api.decide(id, "attente"); await Promise.all([q.reload(), t.reload()]); }}
      creer={api.proposePr} apresCreation={() => Promise.all([q.reload(), t.reload()])}
      etape={etapeDepuisUrl(sp.get("etape"))} onEtape={(e, remplacer) => setSp({ etape: urlDeLEtape(e) }, { replace: !!remplacer })}
      onFermer={() => nav("/confirmations")} />
    </div>
  );
}
