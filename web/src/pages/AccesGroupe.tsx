// Détail d'un groupe : en-tête (nom, périmètre, niveau), droits par section (modifiables), stacks couvertes (aperçu), membres en lecture seule
// (ils s'affectent dans Keycloak) et zone dangereuse (suppression avec confirmation). Toute modification de droits touche tous les membres :
// le nombre est annoncé avant l'enregistrement ; le serveur refuse l'escalade et l'auto-modification.
import { AlertTriangle, ExternalLink, Globe2, Pencil, ShieldCheck, Trash2, Users } from "lucide-react";
import { useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { accesApi } from "../accesApi";
import { useAsync } from "../hooks";
import ApercuStacks from "../components/ApercuStacks";
import EnteteAvecRetour from "../components/BoutonRetour";
import DroitsParSection from "../components/DroitsParSection";
import { EtatVide, PageHero, PastilleUi } from "../components/PageHero";
import { LIBELLE_PROFIL } from "./Acces";

export default function AccesGroupe() {
  const { id = "" } = useParams();
  const nav = useNavigate();
  const vue = useAsync(accesApi.vue, []);
  const [message, setMessage] = useState<{ ton: "error" | "success"; texte: string }>();
  const [droits, setDroits] = useState<string[] | null>(null);
  const [suppr, setSuppr] = useState(false);
  const g = vue.data?.groupes.find((x) => x.id === id);
  const pluriel = (n: number) => `${n} membre${n > 1 ? "s" : ""}`;

  const enregistrer = async () => {
    if (!g || !droits) return;
    setMessage(undefined);
    try { await accesApi.modifier(g.id, { permissions: droits }); setMessage({ ton: "success", texte: "Droits mis à jour." }); setDroits(null); await vue.reload(); }
    catch (e) { setMessage({ ton: "error", texte: (e as Error).message }); }
  };
  const lien = g && vue.data?.console_groupes ? `${vue.data.console_groupes}/${encodeURIComponent(g.id)}` : null;

  return (
    <div className="space-y-6 pb-8">
      <EnteteAvecRetour retour={{ vers: "/acces", libelle: "Accès" }}>
        <PageHero icon={g?.perimetre === "tous" ? Globe2 : ShieldCheck} titre={g?.nom ?? "Groupe"}
          sousTitre={g ? `${g.perimetre === "tous" ? "Tous les périmètres" : `Périmètre ${g.perimetre}`} · ${pluriel(g.membres)}` : undefined}>
          {g && <div className="flex flex-wrap gap-1.5"><PastilleUi ton={g.profil ? "primary" : "neutre"}>{g.profil ? LIBELLE_PROFIL[g.profil] : "Personnalisé"}</PastilleUi></div>}
        </PageHero>
      </EnteteAvecRetour>
      {vue.error && <div role="alert" className="alert alert-error">{vue.error.message}</div>}
      {message && <div role="alert" className={`alert ${message.ton === "error" ? "alert-error" : "alert-success"}`}>{message.texte}</div>}
      {vue.loading && !vue.data && <div className="grid place-items-center py-10"><span className="loading loading-spinner loading-lg" /></div>}
      {vue.data && !g && <EtatVide icon={ShieldCheck} titre="Groupe introuvable">Il a peut-être été supprimé.</EtatVide>}
      {vue.data && g && (
        <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_22rem]">
          <div className="space-y-6 min-w-0">
            <section className="card bg-base-100 border border-base-300"><div className="card-body gap-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div><h2 className="text-lg font-semibold">Droits</h2><p className="text-sm text-base-content/60">{(droits ?? g.permissions).length} droit{(droits ?? g.permissions).length > 1 ? "s" : ""} sur le périmètre.</p></div>
                {droits === null && <button className="btn btn-sm gap-1.5" onClick={() => setDroits(g.permissions)}><Pencil size={14} aria-hidden />Modifier les droits</button>}
              </div>
              {droits === null
                ? <DroitsParSection catalogue={vue.data.catalogue} choix={g.permissions} lecture />
                : (<>
                  <DroitsParSection catalogue={vue.data.catalogue} choix={droits} onChange={setDroits} />
                  <div role="note" className="alert alert-warning text-sm"><AlertTriangle size={16} aria-hidden />Cette modification touche {pluriel(g.membres)}.</div>
                  <div className="flex gap-2">
                    <button className="btn btn-primary btn-sm" disabled={droits.length === 0} onClick={enregistrer}>Enregistrer</button>
                    <button className="btn btn-ghost btn-sm" onClick={() => setDroits(null)}>Annuler</button>
                  </div>
                </>)}
            </div></section>

            <section className="card bg-base-100 border border-base-300"><div className="card-body gap-3">
              <h2 className="text-lg font-semibold">Membres</h2>
              <div className="flex flex-wrap items-center gap-3 rounded-box bg-base-200/60 p-4">
                <span className="grid place-items-center size-11 rounded-xl bg-base-100 ring-1 ring-base-300 text-primary" aria-hidden><Users size={22} /></span>
                <div className="min-w-0 flex-1"><div className="font-semibold">{pluriel(g.membres)}</div><div className="text-sm text-base-content/70">Les membres se gèrent dans Keycloak.</div></div>
                {lien && <a className="btn btn-sm btn-primary btn-soft gap-1.5" href={lien} target="_blank" rel="noreferrer noopener">Ouvrir dans Keycloak<ExternalLink size={14} aria-hidden /></a>}
              </div>
            </div></section>

            <section className="card bg-base-100 border border-error/40"><div className="card-body gap-3">
              <h2 className="text-lg font-semibold text-error">Zone dangereuse</h2>
              {!suppr
                ? <div className="flex flex-wrap items-center justify-between gap-3"><p className="text-sm text-base-content/70">Supprimer le groupe retire ses droits à tous ses membres.</p>
                    <button className="btn btn-sm btn-outline btn-error gap-1.5" onClick={() => setSuppr(true)}><Trash2 size={14} aria-hidden />Supprimer le groupe</button></div>
                : (<>
                  <div role="alert" className="alert alert-error alert-soft text-sm"><AlertTriangle size={16} aria-hidden /><span>Supprimer <strong>{g.nom}</strong> retire ses droits à {pluriel(g.membres)}. Cette action est définitive.</span></div>
                  <div className="flex gap-2">
                    <button className="btn btn-error btn-sm" onClick={async () => { try { await accesApi.supprimer(g.id); nav("/acces"); } catch (e) { setMessage({ ton: "error", texte: (e as Error).message }); setSuppr(false); } }}>Confirmer la suppression</button>
                    <button className="btn btn-ghost btn-sm" onClick={() => setSuppr(false)}>Annuler</button>
                  </div>
                </>)}
            </div></section>
          </div>
          <aside className="space-y-4 lg:sticky lg:top-4 lg:self-start" aria-label="Stacks concernées">
            <section className="card bg-base-100 border border-base-300"><div className="card-body gap-3 p-4">
              <h2 className="text-sm font-semibold">Stacks concernées</h2>
              <ApercuStacks perimetre={g.perimetre} compact />
              <p className="text-xs text-base-content/50">Aperçu réservé à la gestion des accès : il peut montrer des stacks hors de vos propres droits.</p>
            </div></section>
          </aside>
        </div>
      )}
    </div>
  );
}
