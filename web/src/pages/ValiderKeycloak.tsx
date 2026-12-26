// Page de validation du brouillon « Liens Keycloak » (pleine page, étape dans l'URL : ?etape=recap|diffs|verifs|creation|resultat).
// Même assistant que Liens Coolify et Confirmations ; ne parle que du brouillon des liens Keycloak et de sa pull request.
import { useNavigate, useSearchParams } from "react-router-dom";
import { ValidationWizard, etapeDepuisUrl, urlDeLEtape } from "../components/ValidationBrouillon";
import { useAsync } from "../hooks";
import { keycloakApi } from "../keycloakApi";

export default function ValiderKeycloak() {
  const nav = useNavigate();
  const [sp, setSp] = useSearchParams();
  const statut = useAsync(keycloakApi.statut, []);
  const brouillon = useAsync(keycloakApi.brouillon, []);
  if ((statut.loading && !statut.data) || (brouillon.loading && !brouillon.data)) return <div className="space-y-3" aria-busy="true" data-testid="chargement-validation"><div className="skeleton h-10 w-full" /><div className="skeleton h-40 w-full" /></div>;
  if (!statut.data || !brouillon.data) return <div role="alert" className="alert alert-error">{(statut.error ?? brouillon.error)?.message ?? "Chargement impossible"}</div>;
  const peutLier = statut.data.role_keycloak === "operateur" || statut.data.role_keycloak === "admin";
  const b = brouillon.data;
  return (
    <ValidationWizard titre="Liens Keycloak" suivi={b.suivi} canEdit={peutLier}
      elements={b.fichiers.map((f) => ({ id: f.fichier, titre: f.fichier, detail: f.liens.join(", ") }))}
      retirer={async (id) => { await keycloakApi.retirerBrouillon(id); await brouillon.reload(); }}
      creer={keycloakApi.proposerPr} apresCreation={() => brouillon.reload()}
      etape={etapeDepuisUrl(sp.get("etape"))} onEtape={(e, remplacer) => setSp({ etape: urlDeLEtape(e) }, { replace: !!remplacer })}
      onFermer={() => nav("/keycloak")} />
  );
}
