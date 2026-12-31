// Détail d'un groupe : droits (modifiables), membres (ajout par recherche, retrait), suppression avec confirmation.
// Toute modification affecte tous les membres : le nombre est annoncé avant confirmation ; le serveur refuse l'escalade et l'auto-modification.
import { ShieldCheck, Trash2, UserMinus, UserPlus } from "lucide-react";
import { useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { accesApi, type UtilisateurAcces } from "../accesApi";
import { useAsync } from "../hooks";
import EnteteAvecRetour from "../components/BoutonRetour";
import { EtatVide, PageHero, PastilleUi } from "../components/PageHero";

export default function AccesGroupe() {
  const { id = "" } = useParams();
  const nav = useNavigate();
  const vue = useAsync(accesApi.vue, []);
  const [message, setMessage] = useState<{ ton: "error" | "success"; texte: string }>();
  const [requete, setRequete] = useState("");
  const [trouves, setTrouves] = useState<UtilisateurAcces[]>([]);
  const [droits, setDroits] = useState<string[] | null>(null);
  const [suppr, setSuppr] = useState(false);
  const g = vue.data?.groupes.find((x) => x.id === id);

  const agir = async (f: () => Promise<unknown>, ok: string) => {
    setMessage(undefined);
    try { await f(); setMessage({ ton: "success", texte: ok }); await vue.reload(); } catch (e) { setMessage({ ton: "error", texte: (e as Error).message }); }
  };
  const chercher = async (q: string) => {
    setRequete(q);
    if (q.trim().length < 2) { setTrouves([]); return; }
    try { setTrouves((await accesApi.utilisateurs(q.trim())).utilisateurs); } catch (e) { setMessage({ ton: "error", texte: (e as Error).message }); }
  };

  return (
    <div className="space-y-6">
      <EnteteAvecRetour retour={{ vers: "/acces", libelle: "Accès" }}>
        <PageHero icon={ShieldCheck} titre={g?.nom ?? "Groupe"} sousTitre={g ? `Périmètre ${g.perimetre} · ${g.membres} membre${g.membres > 1 ? "s" : ""}` : undefined} />
      </EnteteAvecRetour>
      {vue.error && <div role="alert" className="alert alert-error">{vue.error.message}</div>}
      {message && <div role="alert" className={`alert ${message.ton === "error" ? "alert-error" : "alert-success"}`}>{message.texte}</div>}
      {vue.data && !g && <EtatVide icon={ShieldCheck} titre="Groupe introuvable">Il a peut-être été supprimé.</EtatVide>}
      {vue.data && g && (<>
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-3">
          <h2 className="font-semibold text-lg">Droits</h2>
          {droits === null ? (<>
            <div className="flex flex-wrap gap-1.5">{g.permissions.map((p) => <span key={p} className="ui-pastille" data-ton="neutre">{p}</span>)}</div>
            <div><button className="btn btn-sm" onClick={() => setDroits(g.permissions)}>Modifier les droits</button></div>
          </>) : (<>
            <fieldset className="grid gap-1 sm:grid-cols-2">
              {vue.data.catalogue.map((c) => (
                <label key={c.nom} className="label cursor-pointer justify-start gap-2">
                  <input type="checkbox" className="checkbox checkbox-sm" checked={droits.includes(c.nom)}
                    onChange={(e) => setDroits(e.target.checked ? [...droits, c.nom] : droits.filter((x) => x !== c.nom))} />
                  <span className="text-sm"><code>{c.nom}</code> <span className="text-base-content/60">{c.description}</span></span>
                </label>
              ))}
            </fieldset>
            <p className="text-sm text-warning">Cette modification touche {g.membres} membre{g.membres > 1 ? "s" : ""}.</p>
            <div className="flex gap-2">
              <button className="btn btn-primary btn-sm" disabled={droits.length === 0} onClick={() => agir(() => accesApi.modifier(g.id, { permissions: droits }), "Droits mis à jour.").then(() => setDroits(null))}>Enregistrer</button>
              <button className="btn btn-ghost btn-sm" onClick={() => setDroits(null)}>Annuler</button>
            </div>
          </>)}
        </div></section>

        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-3">
          <h2 className="font-semibold text-lg">Membres</h2>
          {g.sujets.length === 0 && <p className="text-sm text-base-content/60">Aucun membre.</p>}
          <ul className="flex flex-wrap gap-2">
            {g.sujets.map((s) => (
              <li key={s} className="inline-flex items-center gap-1.5">
                <PastilleUi>{s}</PastilleUi>
                <button className="btn btn-ghost btn-xs btn-square" aria-label={`Retirer ${s}`} onClick={() => agir(() => accesApi.retirerMembre(g.id, s), "Membre retiré.")}><UserMinus size={14} aria-hidden /></button>
              </li>
            ))}
          </ul>
          <label className="form-control gap-1"><span className="font-medium">Ajouter un membre</span>
            <input className="input input-bordered" placeholder="Rechercher un utilisateur (2 caractères au moins)" value={requete} onChange={(e) => chercher(e.target.value)} /></label>
          {trouves.length > 0 && (
            <ul className="flex flex-wrap gap-2">
              {trouves.filter((u) => !g.sujets.includes(u.subject)).map((u) => (
                <li key={u.subject}><button className="btn btn-sm gap-1.5" onClick={() => agir(() => accesApi.ajouterMembre(g.id, u.subject), `${u.name} ajouté.`)}><UserPlus size={14} aria-hidden />{u.name}</button></li>
              ))}
            </ul>
          )}
        </div></section>

        <section className="card bg-base-100 border border-error/40"><div className="card-body gap-3">
          <h2 className="font-semibold text-lg">Suppression</h2>
          {!suppr ? <div><button className="btn btn-sm btn-outline btn-error gap-1.5" onClick={() => setSuppr(true)}><Trash2 size={14} aria-hidden />Supprimer le groupe</button></div> : (<>
            <p className="text-sm">Supprimer <strong>{g.nom}</strong> retire ses droits à {g.membres} membre{g.membres > 1 ? "s" : ""}. Cette action est définitive.</p>
            <div className="flex gap-2">
              <button className="btn btn-error btn-sm" onClick={async () => { try { await accesApi.supprimer(g.id); nav("/acces"); } catch (e) { setMessage({ ton: "error", texte: (e as Error).message }); setSuppr(false); } }}>Confirmer la suppression</button>
              <button className="btn btn-ghost btn-sm" onClick={() => setSuppr(false)}>Annuler</button>
            </div>
          </>)}
        </div></section>
      </>)}
    </div>
  );
}
