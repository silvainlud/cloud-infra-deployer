// Assistant « Nouveau groupe » en pages pleines : 1) nom et périmètre, 2) droits (profil ou personnalisés), 3) récapitulatif et création.
import { ShieldCheck } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { accesApi } from "../accesApi";
import { useAsync } from "../hooks";
import EnteteAvecRetour from "../components/BoutonRetour";
import { PageHero } from "../components/PageHero";

type Mode = "lecteur" | "operateur" | "personnalise";

export default function AccesNouveau() {
  const nav = useNavigate();
  const vue = useAsync(accesApi.vue, []);
  const [etape, setEtape] = useState(1);
  const [nom, setNom] = useState("");
  const [perimetre, setPerimetre] = useState("");
  const [mode, setMode] = useState<Mode>("lecteur");
  const [choix, setChoix] = useState<string[]>([]);
  const [envoi, setEnvoi] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const d = vue.data;
  const profil = d?.profils.find((p) => p.cle === mode);
  const droits = mode === "personnalise" ? choix : profil?.permissions ?? [];
  const type = nom.trim() || (mode === "lecteur" ? "Viewer" : mode === "operateur" ? "Operator" : "");
  const nomComplet = `Deployer | ${perimetre || "<périmètre>"} - ${type || "<type de droits>"}`;
  const typeOk = type.length > 0 && nomComplet.length <= 80;
  const perimetreOk = /^(tous|[A-Za-z0-9][A-Za-z0-9._-]{0,62})$/.test(perimetre);
  const creer = async () => {
    setEnvoi(true); setErreur(undefined);
    try {
      await accesApi.creer({ ...(nom.trim() ? { nom: nom.trim() } : {}), perimetre, ...(mode === "personnalise" ? { permissions: choix } : { profil: mode }) });
      nav("/acces");
    } catch (e) { setErreur((e as Error).message); setEnvoi(false); }
  };
  return (
    <div className="space-y-6">
      <EnteteAvecRetour retour={{ vers: "/acces", libelle: "Accès" }}>
        <PageHero icon={ShieldCheck} titre="Nouveau groupe" sousTitre={`Étape ${etape} sur 3`} />
      </EnteteAvecRetour>
      {erreur && <div role="alert" className="alert alert-error">{erreur}</div>}
      {etape === 1 && (
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-4">
          <label className="form-control gap-1"><span className="font-medium">Périmètre</span>
            <input className="input input-bordered" value={perimetre} onChange={(e) => setPerimetre(e.target.value.trim())} placeholder="losc" />
            <span className="text-xs text-base-content/60">Nom exact de la stack principale dans cloud-infra, ou « tous » (réservé à qui détient déjà ces droits sur tous les périmètres).</span></label>
          <div className="flex justify-end"><button className="btn btn-primary" disabled={!perimetreOk} onClick={() => setEtape(2)}>Continuer</button></div>
        </div></section>
      )}
      {etape === 2 && (
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-4">
          <div className="grid gap-3 sm:grid-cols-3">
            {(["lecteur", "operateur", "personnalise"] as Mode[]).map((m) => (
              <button key={m} type="button" aria-pressed={mode === m} onClick={() => setMode(m)}
                className={`card border ui-carte text-left p-4 ${mode === m ? "ui-selectionnee border-primary" : "border-base-300"}`}>
                <span className="font-semibold">{m === "lecteur" ? "Lecteur" : m === "operateur" ? "Opérateur" : "Personnalisé"}</span>
                <span className="text-xs text-base-content/60">{m === "lecteur" ? "Consultation de toutes les sections du périmètre." : m === "operateur" ? "Lecteur + actions courantes (applications, exécutions, sauvegardes, crons, images, clusters)." : "Choisir les droits un par un."}</span>
              </button>
            ))}
          </div>
          {mode === "personnalise" && d && (
            <fieldset className="grid gap-1 sm:grid-cols-2">
              <legend className="font-medium mb-1">Droits (les droits de lecture impliqués sont ajoutés)</legend>
              {d.catalogue.map((c) => (
                <label key={c.nom} className="label cursor-pointer justify-start gap-2">
                  <input type="checkbox" className="checkbox checkbox-sm" checked={choix.includes(c.nom)}
                    onChange={(e) => setChoix(e.target.checked ? [...choix, c.nom] : choix.filter((x) => x !== c.nom))} />
                  <span className="text-sm"><code>{c.nom}</code> <span className="text-base-content/60">{c.description}</span></span>
                </label>
              ))}
            </fieldset>
          )}
          <label className="form-control gap-1"><span className="font-medium">Type de droits{mode === "personnalise" ? "" : " (facultatif)"}</span>
            <input className="input input-bordered" value={nom} onChange={(e) => setNom(e.target.value)} maxLength={60}
              placeholder={mode === "lecteur" ? "Viewer" : mode === "operateur" ? "Operator" : "Sauvegardes"} />
            <span className="text-xs text-base-content/60">Nom du groupe : <code>{nomComplet}</code> (préfixe et périmètre imposés, nom unique).</span></label>
          <div className="flex justify-between"><button className="btn btn-ghost" onClick={() => setEtape(1)}>Précédent</button>
            <button className="btn btn-primary" disabled={!typeOk || (mode === "personnalise" && choix.length === 0)} onClick={() => setEtape(3)}>Continuer</button></div>
        </div></section>
      )}
      {etape === 3 && (
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-3">
          <h2 className="font-semibold text-lg">Récapitulatif</h2>
          <p><strong>{nomComplet}</strong> · périmètre <code>{perimetre}</code> · {mode === "personnalise" ? "droits personnalisés" : mode === "lecteur" ? "profil Lecteur" : "profil Opérateur"}</p>
          <div className="flex flex-wrap gap-1.5">{droits.map((p) => <span key={p} className="ui-pastille" data-ton="neutre">{p}</span>)}</div>
          <p className="text-xs text-base-content/60">Vous ne pouvez accorder que des droits que vous détenez sur ce périmètre ; le serveur le vérifie.</p>
          <div className="flex justify-between"><button className="btn btn-ghost" onClick={() => setEtape(2)} disabled={envoi}>Précédent</button>
            <button className="btn btn-primary" onClick={creer} disabled={envoi}>{envoi ? "Création…" : "Créer le groupe"}</button></div>
        </div></section>
      )}
    </div>
  );
}
