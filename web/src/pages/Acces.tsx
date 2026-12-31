// Page « Accès » : une carte par groupe périmétré (Lecteur, Opérateur ou personnalisé). Pas de tableau ; le détail est dans /acces/<id>.
import { ChevronRight, Plus, ShieldCheck, Users } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { accesApi, type GroupeAcces } from "../accesApi";
import { useAsync } from "../hooks";
import { EtatVide, PageHero, PastilleUi } from "../components/PageHero";

export const LIBELLE_PROFIL = { lecteur: "Lecteur", operateur: "Opérateur" } as const;

function CarteGroupe({ g }: { g: GroupeAcces }) {
  const nav = useNavigate();
  const ouvrir = () => nav(`/acces/${encodeURIComponent(g.id)}`);
  return (
    <article role="button" tabIndex={0} aria-label={`Groupe ${g.nom}`} data-groupe={g.id}
      className="card bg-base-100 border border-base-300 ui-carte ui-entree cursor-pointer"
      onClick={ouvrir} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); ouvrir(); } }}>
      <div className="card-body gap-3 p-4">
        <div className="flex items-start justify-between gap-2">
          <h2 className="font-semibold text-lg min-w-0 truncate">{g.nom}</h2>
          <PastilleUi ton={g.profil ? "primary" : "neutre"}>{g.profil ? LIBELLE_PROFIL[g.profil] : "Personnalisé"}</PastilleUi>
        </div>
        <div className="flex flex-wrap gap-1.5">
          <span className="ui-pastille" data-ton={g.perimetre === "tous" ? "warn" : "info"}>{g.perimetre === "tous" ? "Tous les périmètres" : `Périmètre ${g.perimetre}`}</span>
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-base-content/60">
          <span className="inline-flex items-center gap-1"><Users size={12} aria-hidden />{g.membres} membre{g.membres > 1 ? "s" : ""}</span>
          <span>{g.permissions.length} droit{g.permissions.length > 1 ? "s" : ""}</span>
          <ChevronRight size={14} className="ml-auto" aria-hidden />
        </div>
      </div>
    </article>
  );
}

export default function Acces() {
  const vue = useAsync(accesApi.vue, []);
  const d = vue.data;
  const nav = useNavigate();
  return (
    <div className="space-y-6">
      <PageHero icon={ShieldCheck} titre="Accès" sousTitre="Groupes par périmètre (nom exact d'une stack principale) : qui peut lire ou agir, et où."
        actions={<button className="btn btn-primary btn-sm gap-1.5" onClick={() => nav("/acces/nouveau")}><Plus size={15} aria-hidden />Nouveau groupe</button>} />
      {vue.error && <div role="alert" className="alert alert-error">{vue.error.message}</div>}
      {vue.loading && !d && <div className="grid place-items-center py-10"><span className="loading loading-spinner loading-lg" /></div>}
      {d && d.groupes.length === 0 && (
        <EtatVide icon={ShieldCheck} titre="Aucun groupe géré">
          Créez un groupe Lecteur ou Opérateur pour une stack ; les personnes s'y ajoutent dans Keycloak. Les groupes universels `Deployer | Viewer`, `Deployer | Operator` et `Deployer | Administrator` (tous périmètres, droits globaux compris) sont créés par le deployer et se gèrent directement dans Keycloak.
        </EtatVide>
      )}
      {d && d.groupes.length > 0 && (
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">{d.groupes.map((g) => <CarteGroupe key={g.id} g={g} />)}</div>
      )}
    </div>
  );
}
