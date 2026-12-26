// Assistant « Adopter » / « Supprimer » un client Keycloak (pleine page, pas de modale) : 1 Vérifier › 2 Confirmer › Résultat.
// Réservé à l'administrateur Keycloak, en mode écriture ; le serveur exige en plus une connexion récente (403
// `validation_supplementaire_requise` → bouton « Se reconnecter »). Rien n'est écrit avant le clic final.
import { ArrowLeft, Check, CircleCheck, ShieldCheck, TriangleAlert, UserCheck } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../api";
import { keycloakApi, type LigneClient } from "../keycloakApi";
import { IconeClient } from "./KeycloakCartes";
import KeycloakSuppression from "./KeycloakSuppression";

export type ActionAdmin = "adopter" | "supprimer";
export interface CibleAdmin { action: ActionAdmin; realm: string; ligne: LigneClient }

const TEXTES = {
  adopter: {
    titre: "Adopter ce client",
    icone: UserCheck,
    effet: [
      "Le deployer pose les marques deployer.managed et deployer.id sur le client existant.",
      "Il l'aligne sur sa déclaration du dépôt (type de client, redirections, compte de service).",
      "Le secret du client n'est ni lu ni modifié.",
    ],
    bouton: "Adopter le client",
  },
} as const;

/** Adoption : assistant simple. Suppression : assistant renforcé à part (impact, confirmation forte, délai). */
export default function KeycloakAdmin(props: { cible: CibleAdmin; onFermer: () => void; onFait: () => void }) {
  return props.cible.action === "supprimer" ? <KeycloakSuppression {...props} /> : <Adoption {...props} />;
}

function Adoption({ cible, onFermer, onFait }: { cible: CibleAdmin; onFermer: () => void; onFait: () => void }) {
  const { action, realm, ligne } = cible;
  const t = TEXTES.adopter;
  const id = ligne.client.client_id;
  const [encours, setEncours] = useState(false);
  const [erreur, setErreur] = useState<{ message: string; reauth: boolean }>();
  const [fait, setFait] = useState(false);
    const lancer = async () => {
    setEncours(true); setErreur(undefined);
    try {
      await keycloakApi.adopter(realm, id);
      setFait(true); onFait();
    } catch (e) {
      const a = e as ApiError;
      setErreur({ message: a.message, reauth: a.code === "validation_supplementaire_requise" });
    } finally { setEncours(false); }
  };
  const Icone = t.icone;
  return (
    <section className="max-w-2xl mx-auto space-y-5" data-testid={`admin-${action}`}>
      <button type="button" className="btn btn-ghost btn-sm gap-1.5" onClick={onFermer}><ArrowLeft size={14} />Retour au realm {realm}</button>
      <header className="flex items-center gap-3">
        <div className={`grid place-items-center size-12 rounded-xl ring-1 $bg-primary/10 text-primary ring-primary/20`} aria-hidden><Icone size={24} /></div>
        <div><h2 className="text-lg font-semibold leading-tight">{t.titre}</h2><p className="text-xs text-base-content/60">Réservé à l'administrateur Keycloak · mode écriture</p></div>
      </header>
      <div className="flex items-center gap-3 rounded-box border border-base-300 p-3">
        <div className="grid place-items-center size-11 rounded-xl bg-base-200 ring-1 ring-base-300" aria-hidden><IconeClient l={ligne} /></div>
        <div className="min-w-0"><div className="font-semibold truncate">{ligne.client.nom || id}</div><div className="font-mono text-xs text-base-content/60 truncate">{realm} / {id}</div></div>
      </div>
      {fait ? (
        <div role="status" className="alert alert-success" data-testid="admin-resultat"><CircleCheck size={18} /><span>Client adopté. Relancez la lecture pour voir le nouvel état.</span></div>
      ) : (
        <>
          <ul className="space-y-1.5 text-sm">
            {t.effet.map((x) => <li key={x} className="flex items-start gap-2"><ShieldCheck size={15} className="mt-0.5 shrink-0 text-base-content/50" />{x}</li>)}
          </ul>
          {erreur && (
            <div role="alert" className="alerte-ambre text-sm items-start" data-testid="admin-erreur">
              <TriangleAlert size={16} className="mt-0.5" /><span className="flex-1">{erreur.message}</span>
              {erreur.reauth && <a className="btn btn-sm" href={`/auth/login?reauth=1&next=${encodeURIComponent(window.location.pathname)}`} data-testid="se-reconnecter">Se reconnecter</a>}
            </div>
          )}
          <div className="flex gap-2">
            <button className={"btn btn-primary"} disabled={encours} onClick={() => void lancer()} data-testid="admin-valider">
              {encours ? <span className="loading loading-spinner loading-sm" /> : <Check size={16} />}{t.bouton}
            </button>
            <button className="btn btn-ghost" onClick={onFermer}>Annuler</button>
          </div>
        </>
      )}
    </section>
  );
}
