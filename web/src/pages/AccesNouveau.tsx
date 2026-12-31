// Assistant « Nouveau groupe » en pages pleines (même barre d'étapes que les assistants Keycloak) :
// 1) périmètre, 2) droits (profil ou personnalisés) et type, 3) récapitulatif et création. Le nom `Deployer | <périmètre> - <type>` est
// recomposé en direct à chaque étape ; le serveur reste l'autorité (anti-escalade, unicité).
import { Check, ClipboardCheck, Eye, Globe2, KeyRound, Network, ShieldCheck, SlidersHorizontal, Wrench } from "lucide-react";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { accesApi } from "../accesApi";
import { useAsync } from "../hooks";
import EnteteAvecRetour from "../components/BoutonRetour";
import { PageHero } from "../components/PageHero";
import KeycloakEtapes from "./KeycloakEtapes";

type Mode = "lecteur" | "operateur" | "personnalise";
const ETAPES = [{ label: "Périmètre", icone: Network }, { label: "Droits", icone: KeyRound }, { label: "Récapitulatif", icone: ClipboardCheck }] as const;
const MODES: { id: Mode; titre: string; texte: string; icone: typeof Eye }[] = [
  { id: "lecteur", titre: "Lecteur", texte: "Consulter toutes les sections du périmètre, sans rien modifier.", icone: Eye },
  { id: "operateur", titre: "Opérateur", texte: "Lecteur, plus les actions courantes : applications, exécutions, sauvegardes, crons, images, clusters.", icone: Wrench },
  { id: "personnalise", titre: "Personnalisé", texte: "Choisir les droits un par un, section par section.", icone: SlidersHorizontal },
];

/** Carte à choix unique : bouton radio natif (clavier, lecteur d'écran) habillé en carte. */
function CarteMode({ m, coche, onChoisir }: { m: (typeof MODES)[number]; coche: boolean; onChoisir: () => void }) {
  const Icone = m.icone;
  return (
    <label className={`relative flex flex-col gap-2 rounded-box border p-4 cursor-pointer transition-colors focus-within:outline-2 outline-primary outline-offset-2 ${coche ? "border-primary bg-primary/10" : "border-base-300 bg-base-100 hover:bg-base-200/60"}`}>
      <input type="radio" name="mode-groupe" value={m.id} checked={coche} onChange={onChoisir} className="sr-only" />
      <span className="flex items-center gap-2"><Icone size={20} className={coche ? "text-primary" : "text-base-content/60"} aria-hidden /><span className="font-semibold">{m.titre}</span>
        <span className={`ml-auto grid place-items-center size-5 rounded-full border shrink-0 ${coche ? "bg-primary border-primary text-primary-content" : "border-base-300"}`} aria-hidden>{coche && <Check size={12} />}</span></span>
      <span className="text-sm text-base-content/70">{m.texte}</span>
    </label>
  );
}

/** Aperçu du nom complet, commun aux trois étapes. */
function ApercuNom({ nom, perimetre }: { nom: string; perimetre: string }) {
  return (
    <div className="flex flex-wrap items-center gap-3 rounded-box bg-base-200/60 p-4" data-testid="apercu-nom">
      <div className="grid place-items-center size-11 rounded-xl bg-base-100 ring-1 ring-base-300 text-primary" aria-hidden>{perimetre === "tous" ? <Globe2 size={22} /> : <ShieldCheck size={22} />}</div>
      <div className="min-w-0"><div className="text-xs text-base-content/60">Nom du groupe dans Keycloak</div><div className="font-semibold break-all" data-testid="nom-groupe">{nom}</div></div>
    </div>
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
  // Droits personnalisés rangés par section (préfixe du nom technique) pour une liste lisible.
  const sections = useMemo(() => {
    const m = new Map<string, { nom: string; description: string }[]>();
    (d?.catalogue ?? []).forEach((c) => { const s = c.nom.split(".")[0]; m.set(s, [...(m.get(s) ?? []), c]); });
    return [...m.entries()];
  }, [d]);
  // Suggestions : périmètres déjà utilisés par des groupes existants (aucune liste de stacks côté serveur pour cette page).
  const connus = useMemo(() => [...new Set((d?.groupes ?? []).map((g) => g.perimetre).filter((x) => x !== "tous"))].sort(), [d]);
  const suggestions = connus.filter((c) => c.toLowerCase().includes(perimetre.toLowerCase()) && c !== perimetre).slice(0, 8);
  const basculer = (noms: string[], coche: boolean) => setChoix((c) => (coche ? [...new Set([...c, ...noms])] : c.filter((x) => !noms.includes(x))));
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
        <PageHero icon={ShieldCheck} titre="Nouveau groupe" sousTitre="Donnez des droits sur un périmètre ; vous ajouterez les personnes ensuite." />
      </EnteteAvecRetour>
      <KeycloakEtapes etapes={ETAPES} courante={etape} libelle="Étapes de création du groupe" />
      {erreur && <div role="alert" className="alert alert-error">{erreur}</div>}
      {etape === 0 && (
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-4">
          <label className="form-control gap-1"><span className="font-medium">Périmètre</span>
            <input className="input input-bordered w-full sm:max-w-sm" value={perimetre} onChange={(e) => setPerimetre(e.target.value.trim())} placeholder="losc" autoFocus />
            <span className="text-xs text-base-content/60">Nom exact de la stack principale dans cloud-infra (ex. <code>losc</code>).</span></label>
          {suggestions.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Périmètres déjà utilisés">
              <span className="text-xs font-medium text-base-content/60">Déjà utilisés</span>
              {suggestions.map((c) => <button key={c} type="button" className="btn btn-xs btn-soft" onClick={() => setPerimetre(c)}>{c}</button>)}
            </div>
          )}
          <div className="flex flex-wrap items-center gap-2 text-sm"><span className="text-base-content/60">ou</span>
            <button type="button" className={`btn btn-sm ${perimetre === "tous" ? "btn-primary" : "btn-soft"}`} aria-pressed={perimetre === "tous"} onClick={() => setPerimetre("tous")}><Globe2 size={14} /> Tous les périmètres</button>
            <span className="text-xs text-base-content/60">Réservé à qui détient déjà ces droits partout.</span></div>
          {perimetre === "tous" && <div role="note" className="alert alert-warning text-sm">Le groupe donnera ces droits sur toutes les stacks, y compris celles créées plus tard. À réserver à des personnes de confiance.</div>}
          <ApercuNom nom={nomComplet} perimetre={perimetre} />
          <div className="flex justify-end"><button className="btn btn-primary" disabled={!perimetreOk} onClick={() => setEtape(1)}>Continuer</button></div>
        </div></section>
      )}
      {etape === 1 && (
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-5">
          <div className="grid gap-3 sm:grid-cols-3" role="radiogroup" aria-label="Type de droits">
            {MODES.map((m) => <CarteMode key={m.id} m={m} coche={mode === m.id} onChoisir={() => setMode(m.id)} />)}
          </div>
          {mode !== "personnalise" && profil && (
            <div><div className="text-xs font-medium text-base-content/60 mb-1.5">Droits du profil ({profil.permissions.length})</div>
              <div className="flex flex-wrap gap-1.5">{profil.permissions.map((p) => <span key={p} className="ui-pastille" data-ton="neutre">{p}</span>)}</div></div>
          )}
          {mode === "personnalise" && (
            <div className="grid gap-3 sm:grid-cols-2">
              {sections.map(([section, items]) => {
                const tout = items.every((c) => choix.includes(c.nom));
                return (
                  <fieldset key={section} className="rounded-box border border-base-300 p-3">
                    <legend className="px-1 text-sm font-semibold capitalize">{section}</legend>
                    <label className="label cursor-pointer justify-start gap-2 py-1 text-xs text-base-content/60"><input type="checkbox" className="checkbox checkbox-xs" checked={tout} onChange={(e) => basculer(items.map((c) => c.nom), e.target.checked)} />Tout cocher</label>
                    {items.map((c) => (
                      <label key={c.nom} className="label cursor-pointer items-start justify-start gap-2 py-1">
                        <input type="checkbox" className="checkbox checkbox-sm mt-0.5" checked={choix.includes(c.nom)} onChange={(e) => basculer([c.nom], e.target.checked)} />
                        <span className="text-sm"><code>{c.nom}</code><span className="block text-xs text-base-content/60">{c.description}</span></span>
                      </label>
                    ))}
                  </fieldset>
                );
              })}
              <p className="text-xs text-base-content/60 sm:col-span-2">Les droits de lecture impliqués par une action sont ajoutés automatiquement. {choix.length} droit(s) choisi(s).</p>
            </div>
          )}
          <label className="form-control gap-1"><span className="font-medium">Type de droits{mode === "personnalise" ? "" : " (facultatif)"}</span>
            <input className="input input-bordered w-full sm:max-w-sm" value={nom} onChange={(e) => setNom(e.target.value)} maxLength={60}
              placeholder={mode === "lecteur" ? "Viewer" : mode === "operateur" ? "Operator" : "Sauvegardes"} />
            <span className="text-xs text-base-content/60">Libellé après le périmètre ; unique pour ce périmètre.</span></label>
          <ApercuNom nom={nomComplet} perimetre={perimetre} />
          <div className="flex justify-between"><button className="btn btn-ghost" onClick={() => setEtape(0)}>Précédent</button>
            <button className="btn btn-primary" disabled={!typeOk || (mode === "personnalise" && choix.length === 0)} onClick={() => setEtape(2)}>Continuer</button></div>
        </div></section>
      )}
      {etape === 2 && (
        <section className="card bg-base-100 border border-base-300"><div className="card-body gap-4">
          <ApercuNom nom={nomComplet} perimetre={perimetre} />
          <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[10rem_1fr]">
            <dt className="text-base-content/60">Périmètre</dt><dd><code>{perimetre}</code></dd>
            <dt className="text-base-content/60">Droits</dt><dd>{mode === "personnalise" ? "Personnalisés" : mode === "lecteur" ? "Profil Lecteur" : "Profil Opérateur"} · {droits.length} droit(s)</dd>
          </dl>
          <div className="flex flex-wrap gap-1.5">{droits.map((p) => <span key={p} className="ui-pastille" data-ton="neutre">{p}</span>)}</div>
          <p className="text-xs text-base-content/60">Vous ne pouvez accorder que des droits que vous détenez sur ce périmètre ; le serveur le vérifie. Le groupe est créé sans membre.</p>
          <div className="flex justify-between"><button className="btn btn-ghost" onClick={() => setEtape(1)} disabled={envoi}>Précédent</button>
            <button className="btn btn-primary" onClick={creer} disabled={envoi}>{envoi ? "Création…" : "Créer le groupe"}</button></div>
        </div></section>
      )}
    </div>
  );
}
