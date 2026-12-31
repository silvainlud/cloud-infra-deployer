// Assistant « Nouveau groupe » en pages pleines (même barre d'étapes que les assistants Keycloak) :
// 1) périmètre, 2) droits (profil ou personnalisés) et type, 3) récapitulatif et création. Colonne de droite : le nom `Deployer | <périmètre> - <type>`
// recomposé en direct et l'aperçu des stacks couvertes. Barre d'actions collante en bas. Le serveur reste l'autorité (anti-escalade, unicité).
import { ArrowLeft, ArrowRight, Check, ClipboardCheck, Eye, Globe2, KeyRound, Network, ShieldCheck, SlidersHorizontal, Wrench } from "lucide-react";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { accesApi } from "../accesApi";
import { useAsync } from "../hooks";
import ApercuStacks from "../components/ApercuStacks";
import EnteteAvecRetour from "../components/BoutonRetour";
import DroitsParSection from "../components/DroitsParSection";
import { PageHero } from "../components/PageHero";
import KeycloakEtapes from "./KeycloakEtapes";

type Mode = "lecteur" | "operateur" | "personnalise";
const ETAPES = [{ label: "Périmètre", icone: Network }, { label: "Droits", icone: KeyRound }, { label: "Récapitulatif", icone: ClipboardCheck }] as const;
const MODES: { id: Mode; titre: string; texte: string; icone: typeof Eye }[] = [
  { id: "lecteur", titre: "Lecteur", texte: "Consulter toutes les sections du périmètre, sans rien modifier.", icone: Eye },
  { id: "operateur", titre: "Opérateur", texte: "Lecteur, plus les actions courantes : applications, exécutions, sauvegardes, crons, images, clusters.", icone: Wrench },
  { id: "personnalise", titre: "Personnalisé", texte: "Choisir les droits un par un, section par section.", icone: SlidersHorizontal },
];

/** Carte de choix : bouton radio natif (clavier, lecteur d'écran) habillé en grande carte, état sélectionné très lisible. */
function CarteMode({ m, coche, onChoisir }: { m: (typeof MODES)[number]; coche: boolean; onChoisir: () => void }) {
  const Icone = m.icone;
  return (
    <label className={`relative flex flex-col gap-3 rounded-box border-2 p-5 cursor-pointer transition-all focus-within:outline-2 outline-primary outline-offset-2 ${coche ? "border-primary bg-primary/10 shadow-lg shadow-primary/10" : "border-base-300 bg-base-100 hover:border-base-content/30 hover:bg-base-200/50"}`}>
      <input type="radio" name="mode-groupe" value={m.id} checked={coche} onChange={onChoisir} className="sr-only" />
      <span className="flex items-center gap-3">
        <span className={`grid place-items-center size-11 rounded-xl ${coche ? "bg-primary text-primary-content" : "bg-base-200 text-base-content/70"}`} aria-hidden><Icone size={22} /></span>
        <span className="text-lg font-semibold">{m.titre}</span>
        <span className={`ml-auto grid place-items-center size-6 rounded-full border-2 shrink-0 ${coche ? "bg-primary border-primary text-primary-content" : "border-base-300"}`} aria-hidden>{coche && <Check size={14} />}</span>
      </span>
      <span className="text-sm leading-relaxed text-base-content/70">{m.texte}</span>
    </label>
  );
}

/** Colonne d'aperçu : nom du groupe et stacks couvertes, visibles à chaque étape. */
function Apercu({ nom, perimetre, droits, onChoisir }: { nom: string; perimetre: string; droits: number; onChoisir: (p: string) => void }) {
  return (
    <aside className="space-y-4 lg:sticky lg:top-4 lg:self-start" aria-label="Aperçu du groupe">
      <section className="card bg-base-100 border border-base-300 overflow-hidden" data-testid="apercu-nom">
        <div className="bg-gradient-to-br from-primary/15 to-transparent p-4">
          <div className="flex items-center gap-3">
            <div className="grid place-items-center size-11 shrink-0 rounded-xl bg-base-100 ring-1 ring-base-300 text-primary" aria-hidden>{perimetre === "tous" ? <Globe2 size={22} /> : <ShieldCheck size={22} />}</div>
            <div className="min-w-0"><div className="text-xs text-base-content/60">Nom du groupe dans Keycloak</div><div className="font-semibold break-words" data-testid="nom-groupe">{nom}</div></div>
          </div>
        </div>
        <div className="flex gap-4 border-t border-base-300 px-4 py-2.5 text-xs text-base-content/60"><span>{droits} droit{droits > 1 ? "s" : ""}</span><span>créé sans membre</span></div>
      </section>
      <section className="card bg-base-100 border border-base-300"><div className="card-body gap-3 p-4">
        <h2 className="text-sm font-semibold">Stacks concernées</h2>
        <ApercuStacks perimetre={perimetre} compact onChoisir={onChoisir} />
      </div></section>
    </aside>
  );
}

export default function AccesNouveau() {
  const nav = useNavigate();
  const vue = useAsync(accesApi.vue, []);
  const [etape, setEtape] = useState(0);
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
  const connus = useMemo(() => [...new Set((d?.groupes ?? []).map((g) => g.perimetre).filter((x) => x !== "tous"))].sort(), [d]);
  const suggestions = connus.filter((c) => c.toLowerCase().includes(perimetre.toLowerCase()) && c !== perimetre).slice(0, 8);
  const catalogue = d?.catalogue ?? [];
  const peutContinuer = etape === 0 ? perimetreOk : etape === 1 ? typeOk && (mode !== "personnalise" || choix.length > 0) : true;
  const creer = async () => {
    setEnvoi(true); setErreur(undefined);
    try {
      await accesApi.creer({ ...(nom.trim() ? { nom: nom.trim() } : {}), perimetre, ...(mode === "personnalise" ? { permissions: choix } : { profil: mode }) });
      nav("/acces");
    } catch (e) { setErreur((e as Error).message); setEnvoi(false); }
  };
  return (
    <div className="space-y-6 pb-24">
      <EnteteAvecRetour retour={{ vers: "/acces", libelle: "Accès" }}>
        <PageHero icon={ShieldCheck} titre="Nouveau groupe" sousTitre="Donnez des droits sur un périmètre. Les personnes s'ajoutent ensuite dans Keycloak." />
      </EnteteAvecRetour>
      <KeycloakEtapes etapes={ETAPES} courante={etape} libelle="Étapes de création du groupe" />
      {erreur && <div role="alert" className="alert alert-error">{erreur}</div>}
      <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_22rem]">
        <div className="space-y-6 min-w-0">
          {etape === 0 && (
            <section className="card bg-base-100 border border-base-300 ui-entree"><div className="card-body gap-5">
              <div><h2 className="text-lg font-semibold">Sur quel périmètre ?</h2><p className="text-sm text-base-content/60">Le périmètre est le nom exact d'une stack principale de cloud-infra.</p></div>
              <label className="form-control gap-1.5"><span className="font-medium">Nom de la stack</span>
                <input className="input input-bordered input-lg w-full" value={perimetre} onChange={(e) => setPerimetre(e.target.value.trim())} placeholder="losc" autoFocus aria-label="Périmètre" />
              </label>
              {suggestions.length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Périmètres déjà utilisés">
                  <span className="text-xs font-medium text-base-content/60">Déjà utilisés</span>
                  {suggestions.map((c) => <button key={c} type="button" className="btn btn-sm btn-soft" onClick={() => setPerimetre(c)}>{c}</button>)}
                </div>
              )}
              <div className="divider my-0 text-xs text-base-content/50">ou</div>
              <button type="button" aria-pressed={perimetre === "tous"} onClick={() => setPerimetre("tous")}
                className={`flex items-center gap-3 rounded-box border-2 p-4 text-left transition-all ${perimetre === "tous" ? "border-warning bg-warning/10" : "border-base-300 hover:border-base-content/30 hover:bg-base-200/50"}`}>
                <span className="grid place-items-center size-11 rounded-xl bg-base-200 text-warning shrink-0" aria-hidden><Globe2 size={22} /></span>
                <span><span className="block font-semibold">Tous les périmètres</span><span className="block text-sm text-base-content/70">Réservé à qui détient déjà ces droits partout.</span></span>
              </button>
              {perimetre === "tous" && <div role="note" className="alert alert-warning text-sm">Le groupe donnera ces droits sur toutes les stacks, y compris celles créées plus tard. À réserver à des personnes de confiance.</div>}
            </div></section>
          )}
          {etape === 1 && (<>
            <section className="space-y-3 ui-entree">
              <h2 className="text-lg font-semibold">Quel niveau de droits ?</h2>
              <div className="grid gap-3 md:grid-cols-3" role="radiogroup" aria-label="Type de droits">
                {MODES.map((m) => <CarteMode key={m.id} m={m} coche={mode === m.id} onChoisir={() => setMode(m.id)} />)}
              </div>
            </section>
            <section className="card bg-base-100 border border-base-300 ui-entree"><div className="card-body gap-4">
              <div className="flex items-baseline justify-between gap-2"><h2 className="font-semibold">{mode === "personnalise" ? "Droits du groupe" : `Droits du profil ${profil?.libelle ?? ""}`}</h2><span className="text-xs text-base-content/60">{droits.length} droit{droits.length > 1 ? "s" : ""}</span></div>
              {mode === "personnalise"
                ? <DroitsParSection catalogue={catalogue} choix={choix} onChange={setChoix} />
                : <DroitsParSection catalogue={catalogue} choix={droits} lecture />}
              {mode === "personnalise" && <p className="text-xs text-base-content/60">Une action coche aussi la lecture de sa section.</p>}
            </div></section>
            <section className="card bg-base-100 border border-base-300 ui-entree"><div className="card-body gap-2">
              <label className="form-control gap-1.5"><span className="font-medium">Type de droits{mode === "personnalise" ? "" : " (facultatif)"}</span>
                <input className="input input-bordered w-full sm:max-w-sm" value={nom} onChange={(e) => setNom(e.target.value)} maxLength={60}
                  placeholder={mode === "lecteur" ? "Viewer" : mode === "operateur" ? "Operator" : "Sauvegardes"} />
                <span className="text-xs text-base-content/60">Libellé après le périmètre ; unique pour ce périmètre.</span></label>
            </div></section>
          </>)}
          {etape === 2 && (
            <section className="card bg-base-100 border border-base-300 ui-entree"><div className="card-body gap-5">
              <div><h2 className="text-lg font-semibold">Vérifiez avant de créer</h2><p className="text-sm text-base-content/60">Le groupe est créé dans Keycloak sans membre ; vous pourrez y ajouter les personnes ensuite.</p></div>
              <dl className="grid gap-3 sm:grid-cols-3">
                {[["Périmètre", perimetre === "tous" ? "Tous les périmètres" : perimetre], ["Niveau", mode === "personnalise" ? "Personnalisé" : mode === "lecteur" ? "Lecteur" : "Opérateur"], ["Droits", `${droits.length}`]].map(([k, v]) => (
                  <div key={k} className="rounded-box bg-base-200/60 p-3"><dt className="text-xs text-base-content/60">{k}</dt><dd className="font-semibold">{v}</dd></div>
                ))}
              </dl>
              <DroitsParSection catalogue={catalogue} choix={droits} lecture />
              <p className="text-xs text-base-content/60">Vous ne pouvez accorder que des droits que vous détenez sur ce périmètre ; le serveur le vérifie.</p>
            </div></section>
          )}
        </div>
        <Apercu nom={nomComplet} perimetre={perimetre} droits={droits.length} onChoisir={setPerimetre} />
      </div>
      <div className="fixed inset-x-0 bottom-0 z-30 border-t border-base-300 bg-base-100/90 backdrop-blur" data-testid="barre-actions">
        <div className="mx-auto flex max-w-7xl items-center justify-between gap-3 px-4 py-3">
          <button className="btn btn-ghost gap-1.5" disabled={etape === 0 || envoi} onClick={() => setEtape(etape - 1)}><ArrowLeft size={16} aria-hidden />Précédent</button>
          <span className="hidden text-sm text-base-content/60 sm:block">Étape {etape + 1} sur {ETAPES.length}</span>
          {etape < 2
            ? <button className="btn btn-primary gap-1.5" disabled={!peutContinuer} onClick={() => setEtape(etape + 1)}>Continuer<ArrowRight size={16} aria-hidden /></button>
            : <button className="btn btn-primary gap-1.5" onClick={creer} disabled={envoi}>{envoi ? <span className="loading loading-spinner loading-sm" /> : <Check size={16} aria-hidden />}{envoi ? "Création…" : "Créer le groupe"}</button>}
        </div>
      </div>
    </div>
  );
}
