// Détail d'une ligne du plan dans une MODALE (seul usage de modale voulu dans le flux Plan) : <dialog> natif (focus piégé, Échap),
// aria-labelledby. Valeurs de configuration en lecture seule ; jamais de secret ni de valeur de variable.
import { Info, ShieldOff, X } from "lucide-react";
import { useEffect, useRef } from "react";
import type { LignePlan, LigneVariable } from "../keycloakApi";

const POURQUOI: Record<string, { titre: string; risque: string; reversible: string }> = {
  creer: { titre: "Création du client", risque: "Faible : un nouveau client est ajouté ; rien d'existant n'est modifié.", reversible: "Oui : le client créé par le deployer peut être supprimé (assistant de suppression, administrateur)." },
  mettre_a_jour: { titre: "Mise à jour du client", risque: "Moyen : les applications qui utilisent ce client voient son comportement changer (type de client, redirections).", reversible: "Oui : relancer un plan avec l'ancienne déclaration rétablit les valeurs. L'ancienne valeur est dans le journal d'audit." },
  adoption_requise: { titre: "Adoption requise", risque: "Moyen : le client existe déjà et sera pris en charge par le deployer.", reversible: "Partiellement : les marques deployer.managed / deployer.id se retirent à la main dans Keycloak." },
  supprimer_role: { titre: "Suppression d'un rôle de client", risque: "Élevé : retire le rôle de tous les sujets qui l'ont (la lecture des affectations n'est pas disponible, impossible de les compter) et casse les rôles composites qui l'incluent.", reversible: "Non : recréer le rôle ne rend pas les affectations perdues. Jamais appliquée par le plan ordinaire : administrateur, connexion récente, rôles retapés." },
  refuse: { titre: "Ligne refusée", risque: "Aucun : rien ne sera écrit.", reversible: "Sans objet." },
  conforme: { titre: "Déjà conforme", risque: "Aucun : rien à faire.", reversible: "Sans objet." },
};

function listeUri(v: string) { return v.split(",").map((x) => x.trim()).filter(Boolean); }

function Ecarts({ l }: { l: LignePlan }) {
  if (l.ecarts.length === 0) return <p className="text-sm text-base-content/60">Aucun champ ne change.</p>;
  return (
    <ul className="space-y-2">
      {l.ecarts.map((e) => {
        if (e.champ === "redirectUris") {
          const a = listeUri(e.actuel), v = listeUri(e.voulu);
          return (
            <li key={e.champ} className="rounded-box border border-base-300 p-2 text-xs font-mono space-y-0.5">
              <div className="text-base-content/60">redirectUris</div>
              {v.filter((x) => !a.includes(x)).map((x) => <div key={`+${x}`} className="text-success">+ {x}</div>)}
              {a.filter((x) => !v.includes(x)).map((x) => <div key={`-${x}`} className="text-error">− {x}</div>)}
              {a.filter((x) => v.includes(x)).map((x) => <div key={`=${x}`} className="text-base-content/60">  {x}</div>)}
            </li>
          );
        }
        return <li key={e.champ} className="rounded-box border border-base-300 p-2 text-xs font-mono"><span className="text-base-content/60">{e.champ}</span> : <span className="text-error">{e.actuel || "∅"}</span> → <span className="text-success">{e.voulu || "∅"}</span></li>;
      })}
    </ul>
  );
}

export default function KeycloakDetailLigne({ ligne, variables, onFermer }: { ligne: LignePlan; variables: LigneVariable[]; onFermer: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => { ref.current?.showModal(); }, []);
  const p = POURQUOI[ligne.action];
  const titreId = `detail-${ligne.realm}-${ligne.client_id}`;
  return (
    <dialog ref={ref} className="modal" aria-labelledby={titreId} onClose={onFermer} data-testid="detail-ligne">
      <div className="modal-box max-w-2xl space-y-4">
        <header className="flex items-start gap-2">
          <Info size={18} className="mt-0.5 text-info shrink-0" aria-hidden />
          <div className="flex-1 min-w-0">
            <h3 id={titreId} className="font-semibold leading-tight">{p.titre}</h3>
            <p className="font-mono text-xs text-base-content/60">{ligne.realm} / {ligne.client_id}</p>
          </div>
          <form method="dialog"><button className="btn btn-sm btn-ghost btn-square" aria-label="Fermer le détail"><X size={16} /></button></form>
        </header>
        <section className="space-y-1"><h4 className="text-sm font-medium">Pourquoi cette ligne</h4>
          <p className="text-sm text-base-content/80">Déclaration <code>{ligne.id}</code> du fichier <code>{ligne.fichier}</code>{ligne.ecarts.length > 0 ? <> ; {ligne.ecarts.length} écart(s) constaté(s) avec Keycloak.</> : "."}</p>
          {ligne.raison && <p className="text-sm flex items-start gap-1.5">{ligne.action === "refuse" && <ShieldOff size={14} className="mt-0.5 shrink-0 text-error" />}<span>{ligne.action === "refuse" ? "Règle qui refuse : " : ""}{ligne.raison}</span></p>}
        </section>
        {(ligne.action === "creer" || ligne.action === "mettre_a_jour") && (
          <section className="space-y-1"><h4 className="text-sm font-medium">Avant → après</h4>
            <Ecarts l={ligne} />
            {ligne.action === "creer" && <p className="text-xs font-mono text-base-content/70">attributs : deployer.managed = true · deployer.id = {ligne.id}</p>}
          </section>
        )}
        <section className="space-y-1"><h4 className="text-sm font-medium">Ce qui ne changera pas</h4>
          <ul className="list-disc pl-5 text-sm text-base-content/80 space-y-0.5">
            <li>Le secret du client n'est ni lu ni envoyé par cette ligne.</li>
            <li>Aucun autre client n'est touché.</li>
            <li>Les rôles et mappers ne sont pas comparés par ce plan : ils restent tels quels.</li>
          </ul>
        </section>
        <section className="space-y-1"><h4 className="text-sm font-medium">Risque et réversibilité</h4>
          <p className="text-sm text-base-content/80">{p.risque}</p><p className="text-sm text-base-content/80">{p.reversible}</p>
        </section>
        {variables.length > 0 && (
          <section className="space-y-1"><h4 className="text-sm font-medium">Variables Coolify concernées (noms seulement)</h4>
            <ul className="space-y-1">
              {variables.map((v) => <li key={`${v.ressource}:${v.variable}`} className="text-xs rounded-box border border-base-300 p-2"><span className="font-mono">{v.variable}</span> · {v.information}{v.confidentielle ? " (secret)" : ""} · {v.ressource}{v.coolify && <> — « {v.coolify.nom} » ({v.coolify.type}, équipe {v.coolify.equipe}, <span className="font-mono">{v.coolify.uuid}</span>)</>}</li>)}
            </ul>
          </section>
        )}
      </div>
      <form method="dialog" className="modal-backdrop"><button aria-label="Fermer">fermer</button></form>
    </dialog>
  );
}
