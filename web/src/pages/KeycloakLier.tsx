// Assistant « Lier un client » (pleine page, pas de modale) : 1 Client › 2 Ressource › 3 Vérifications › 4 Récapitulatif › Résultat.
// Rien n'est écrit (ni Keycloak, ni base, ni dépôt) : la tâche `keycloak-lien-brouillon` ajoute au brouillon l'entrée du client dans le keycloak.yaml de
// la stack ; le lien n'existe qu'une fois la pull request (barre « Valider le brouillon ») fusionnée dans cloud-infra. Les saisies sont gardées
// quand on revient en arrière. Cartes à choix unique (boutons radio natifs : flèches, Espace), recherche à chaque étape.
import KeycloakEtapes from "./KeycloakEtapes";
import { ArrowLeft, ArrowRight, Check, CircleAlert, Copy, FileCode, CircleCheck, CircleX, ClipboardCheck, Info, KeyRound, Link2, Lock, Network, PackageSearch, Search, ShieldCheck, TriangleAlert, Unlink } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { ApiError } from "../api";
import StackIcon from "../components/StackIcon";
import { keycloakApi, type InventaireKeycloak, type LienPrepare, type LigneClient } from "../keycloakApi";
import KeycloakApercuEntree from "./KeycloakApercuEntree";
import { IconeClient, typeClient } from "./KeycloakCartes";

const ETAPES = [
  { label: "Client", icone: KeyRound }, { label: "Ressource", icone: PackageSearch },
  { label: "Vérifications", icone: ShieldCheck }, { label: "Récapitulatif", icone: ClipboardCheck },
] as const;
const MAX = 60;

export interface CibleLien { realm: string; client_id: string }
interface Choix { realm: string; ligne: LigneClient }

function Recherche({ valeur, onChange, placeholder }: { valeur: string; onChange: (v: string) => void; placeholder: string }) {
  return (
    <label className="input input-bordered flex items-center gap-2 w-full sm:max-w-md">
      <Search size={15} className="text-base-content/50" />
      <input type="search" className="grow" placeholder={placeholder} aria-label={placeholder} value={valeur} onChange={(e) => onChange(e.target.value)} autoFocus data-testid="assistant-recherche" />
    </label>
  );
}

/** Carte à choix unique : un bouton radio natif (clavier, lecteur d'écran) habillé en carte. */
function CarteChoix({ nom, valeur, coche, onChoisir, children, testId }: { nom: string; valeur: string; coche: boolean; onChoisir: () => void; children: React.ReactNode; testId?: string }) {
  return (
    <label className={`relative flex items-center gap-3 rounded-box border p-3 cursor-pointer transition-colors focus-within:outline-2 outline-primary outline-offset-2 ${coche ? "border-primary bg-primary/10" : "border-base-300 bg-base-100 hover:bg-base-200/60"}`} data-testid={testId}>
      <input type="radio" name={nom} value={valeur} checked={coche} onChange={onChoisir} className="sr-only" />
      <div className="flex items-center gap-3 min-w-0 flex-1">{children}</div>
      <span className={`grid place-items-center size-5 rounded-full border shrink-0 ${coche ? "bg-primary border-primary text-primary-content" : "border-base-300"}`} aria-hidden>{coche && <Check size={12} />}</span>
    </label>
  );
}

function Verif({ niveau, children }: { niveau: "ok" | "warn" | "error" | "info"; children: React.ReactNode }) {
  const [Icone, ton] = { ok: [CircleCheck, "text-success"], warn: [TriangleAlert, "text-ambre"], error: [CircleX, "text-error"], info: [Info, "text-info"] }[niveau] as [typeof Info, string];
  return <li className="flex items-start gap-2 text-sm" data-niveau={niveau}><Icone size={16} className={`mt-0.5 shrink-0 ${ton}`} /><span>{children}</span></li>;
}

/** Brouillon périmé ou oublié qui bloque l'ajout : retrait en deux clics (confirmation simple, sans modale), puis nouvel essai possible. */
function RetraitBrouillon({ message, onRetire }: { message: string; onRetire: () => void }) {
  const fichier = /src\/\S+?keycloak\.yaml/.exec(message)?.[0];
  const [confirme, setConfirme] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  if (!fichier) return null;
  const retirer = async () => { setBusy(true); setErr(undefined); try { await keycloakApi.retirerBrouillon(fichier); onRetire(); } catch (e) { setErr((e as Error).message); setConfirme(false); } finally { setBusy(false); } };
  return (
    <div className="flex flex-wrap items-center gap-2 text-sm" data-testid="retrait-brouillon">
      {!confirme
        ? <button type="button" className="btn btn-sm btn-soft" onClick={() => setConfirme(true)}>Retirer le brouillon de ce fichier</button>
        : <><span>Tous les liens en attente de <code className="font-mono">{fichier}</code> seront abandonnés.</span><button type="button" className="btn btn-sm btn-error" disabled={busy} onClick={() => void retirer()} data-testid="confirmer-retrait-brouillon">{busy ? <span className="loading loading-spinner loading-xs" /> : null}Confirmer le retrait</button><button type="button" className="btn btn-sm btn-ghost" onClick={() => setConfirme(false)}>Annuler</button></>}
      {err && <span role="alert" className="text-error">{err}</span>}
    </div>
  );
}

export default function KeycloakLier({ inventaire, ressources, realm, initial, peutLier, mode, onFermer, onAjoute }: {
  inventaire: InventaireKeycloak; ressources: string[]; realm?: string; initial?: CibleLien; peutLier: boolean; mode: string; onFermer: () => void; onAjoute: (message?: string) => void;
}) {
  const candidats: Choix[] = useMemo(() => inventaire.realms.filter((r) => !r.erreur && (!realm || r.realm === realm)).flatMap((r) => r.clients.filter((l) => l.classe.classe === "non_lie" && !l.ressource).map((l) => ({ realm: r.realm, ligne: l }))), [inventaire, realm]);
  const [etape, setEtape] = useState(initial ? 1 : 0);
  const [clef, setClef] = useState(initial ? `${initial.realm}/${initial.client_id}` : "");
  const [ressource, setRessource] = useState("");
  const [libre, setLibre] = useState("");
  const [q1, setQ1] = useState("");
  const [q2, setQ2] = useState("");
  const [envoi, setEnvoi] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const [codeErreur, setCodeErreur] = useState<string>();
  const [fait, setFait] = useState<LienPrepare>();
  const [copie, setCopie] = useState<string>();
  const [apercu, setApercu] = useState<{ lien?: LienPrepare; erreur?: string; chargement: boolean }>({ chargement: false });
  const choix = candidats.find((c) => `${c.realm}/${c.ligne.client.client_id}` === clef);
  const cible = (ressource || libre.trim());
  const liees = useMemo(() => inventaire.realms.flatMap((r) => r.clients.filter((l) => l.ressource && l.client.client_id !== choix?.ligne.client.client_id).map((l) => ({ realm: r.realm, client: l.client.client_id, ressource: l.ressource as string }))), [inventaire, choix]);

  const filtrer = (q: string, s: string) => !q.trim() || s.toLowerCase().includes(q.trim().toLowerCase());
  const clients = candidats.filter((c) => filtrer(q1, `${c.ligne.client.client_id} ${c.ligne.client.nom ?? ""} ${c.realm}`));
  const stacks = useMemo(() => ressources.filter((r) => r.includes("/")), [ressources]);
  const listeRes = stacks.filter((r) => filtrer(q2, r)).slice(0, MAX);
  const parServeur = new Map<string, string[]>();
  for (const r of listeRes) parServeur.set(r.split("/")[0], [...(parServeur.get(r.split("/")[0]) ?? []), r]);

  // Vérifications de l'étape 3 : ce que l'on sait de l'inventaire ; le serveur reste l'autorité (il valide de nouveau à l'envoi).
  const verifs: { niveau: "ok" | "warn" | "error" | "info"; texte: React.ReactNode }[] = [];
  if (choix) {
    verifs.push(choix.ligne.classe.classe === "non_lie" ? { niveau: "ok", texte: <>Le client <code>{choix.ligne.client.client_id}</code> n'est pas un client système : il peut être lié.</> } : { niveau: "error", texte: "Ce client est protégé : il ne peut pas être lié." });
    verifs.push(peutLier ? { niveau: "ok", texte: "Droit opérateur Keycloak : vous pouvez ajouter le lien." } : { niveau: "error", texte: "Le droit opérateur Keycloak est requis pour ajouter un lien." });
    if (cible) {
      const autres = liees.filter((x) => x.ressource === cible);
      verifs.push(stacks.length === 0 || stacks.includes(cible) ? { niveau: "ok", texte: <>La ressource <code>{cible}</code> existe au catalogue.</> } : { niveau: "warn", texte: <><code>{cible}</code> n'est pas dans le catalogue chargé : le serveur la vérifiera.</> });
      if (autres.length) verifs.push({ niveau: "info", texte: <>Cette ressource a déjà {autres.length} autre{autres.length > 1 ? "s" : ""} client{autres.length > 1 ? "s" : ""} lié{autres.length > 1 ? "s" : ""} : {autres.map((x) => x.client).join(", ")}.</> });
    }
    if (cible) verifs.push({ niveau: "info", texte: <>Le lien sera une entrée <code>mode: observe</code> dans <code className="break-all">src/{cible}/keycloak.yaml</code> du dépôt cloud-infra.</> });
    verifs.push({ niveau: "info", texte: <>{mode === "ecriture" ? "Mode écriture : cet assistant ne modifie pourtant rien." : "Mode lecture."} Aucune écriture dans Keycloak ni dans le dépôt : le lien est ajouté au brouillon, la pull request le proposera.</> });
  }
  const bloque = verifs.some((v) => v.niveau === "error");
  useEffect(() => {
    if (etape !== 3 || !choix || !cible) return;
    let vivant = true;
    setApercu({ chargement: true });
    keycloakApi.apercuLien(choix.realm, choix.ligne.client.client_id, cible).then((lien) => vivant && setApercu({ lien, chargement: false })).catch((e: Error) => vivant && setApercu({ erreur: e.message, chargement: false }));
    return () => { vivant = false; };
  }, [etape, clef, cible]); // eslint-disable-line react-hooks/exhaustive-deps

  const peutSuivre = etape === 0 ? !!choix : etape === 1 ? !!cible : etape === 2 ? !bloque : false;

  const valider = async () => {
    if (!choix || !cible) return;
    setEnvoi(true); setErreur(undefined);
    try { setFait(await keycloakApi.ajouterAuBrouillon(choix.realm, choix.ligne.client.client_id, cible)); onAjoute(`« ${choix.ligne.client.client_id} » ajouté au brouillon.`); }
    catch (e) { setErreur(e instanceof ApiError ? e.message : (e as Error).message); setCodeErreur(e instanceof ApiError ? e.code : undefined); }
    finally { setEnvoi(false); }
  };
  const copier = async (nom: string, texte: string) => { try { await navigator.clipboard.writeText(texte); setCopie(nom); setTimeout(() => setCopie(undefined), 2000); } catch { setErreur("Copie impossible : sélectionne le texte et copie-le à la main."); } };
  const recommencer = () => { setFait(undefined); setClef(""); setRessource(""); setLibre(""); setQ1(""); setQ2(""); setEtape(0); };

  return (
    <section className="space-y-5" aria-labelledby="titre-assistant" data-testid="assistant-lien">
      <header className="flex flex-wrap items-center gap-3">
        <button className="btn btn-ghost btn-sm gap-1" onClick={onFermer} data-testid="assistant-retour"><ArrowLeft size={15} /> Clients</button>
        <h1 id="titre-assistant" className="text-xl font-semibold flex items-center gap-2"><Link2 size={20} className="text-primary" /> Lier un client à une ressource</h1>
      </header>

      {!fait && (
        <nav aria-label="Progression" className="space-y-2">
          <KeycloakEtapes etapes={ETAPES} courante={etape} libelle="Étapes de la liaison" />
          <progress className="progress progress-primary w-full h-1" value={etape + 1} max={ETAPES.length} aria-label={`Étape ${etape + 1} sur ${ETAPES.length}`} />
        </nav>
      )}

      <div className="rounded-box border border-base-300 bg-base-100 p-4 sm:p-6 space-y-4 min-h-72">
        {fait ? (
          <div className="space-y-4" role="status" data-testid="assistant-resultat">
            <div className="text-center space-y-2">
              <div className="mx-auto grid place-items-center size-14 rounded-full bg-success/15 text-success"><CircleCheck size={30} /></div>
              <h2 className="text-lg font-semibold">Ajouté au brouillon</h2>
              <p className="text-sm text-base-content/70 flex flex-wrap items-center justify-center gap-2">
                <span className="font-mono">{fait.client_id}</span><ArrowRight size={14} />
                <Link className="link link-primary inline-flex items-center gap-1.5" to={`/diagramme?focus=${encodeURIComponent(fait.ressource)}`} data-testid="resultat-ressource"><StackIcon stack={fait.ressource} server={fait.ressource.split("/")[0]} size={16} /><span className="font-mono">{fait.ressource}</span><Network size={13} /></Link>
              </p>
              <p className="text-xs text-base-content/60">Rien n'a été écrit dans Keycloak ni dans le dépôt. Validez le brouillon (barre en bas de page) pour proposer la pull request ; le lien existera une fois celle-ci fusionnée.</p>
            </div>
            <div className="rounded-box border border-base-300 p-3 space-y-2 text-sm">
              <div className="flex flex-wrap items-center gap-2">
                <FileCode size={15} className="text-primary" /><span className="font-mono break-all" data-testid="resultat-fichier">{fait.fichier}</span>
                <span className={`badge badge-sm ${fait.nouveau ? "badge-success badge-soft" : "badge-info badge-soft"}`}>{fait.nouveau ? "fichier à créer" : "entrée à ajouter"}</span>
              </div>
              <KeycloakApercuEntree lien={fait} />
              <pre className="rounded-box bg-base-200 p-3 text-xs overflow-x-auto" data-testid="resultat-diff">{fait.diff.split("\n").map((l, i) => <div key={i} className={l.startsWith("+") && !l.startsWith("+++") ? "text-success" : l.startsWith("-") && !l.startsWith("---") ? "text-error" : "text-base-content/70"}>{l || " "}</div>)}</pre>
              <div className="flex flex-wrap gap-2">
                <button className="btn btn-sm btn-primary" onClick={() => void copier("entree", fait.entree)} data-testid="copier-entree"><Copy size={14} />{copie === "entree" ? "Copié" : "Copier l'entrée"}</button>
                <button className="btn btn-sm btn-soft" onClick={() => void copier("fichier", fait.contenu)} data-testid="copier-fichier"><Copy size={14} />{copie === "fichier" ? "Copié" : "Copier le fichier complet"}</button>
              </div>
            </div>
            {erreur && <div role="alert" className="alert alert-error text-sm"><CircleX size={16} />{erreur}</div>}
            <div className="flex flex-wrap justify-center gap-2 pt-1">
              <button className="btn btn-primary btn-sm" onClick={onFermer} data-testid="assistant-terminer">Retour aux clients</button>
              <button className="btn btn-ghost btn-sm" onClick={recommencer}>Lier un autre client</button>
            </div>
          </div>
        ) : etape === 0 ? (
          <div className="space-y-3" data-testid="etape-client">
            <h2 className="font-medium">Quel client lier ?</h2>
            <p className="text-sm text-base-content/60">{realm ? <>Clients non liés du realm <code>{realm}</code>.</> : "Seuls les clients non liés des realms lus sont proposés."} Les clients système ne le sont jamais.</p>
            <Recherche valeur={q1} onChange={setQ1} placeholder="Rechercher un client" />
            {candidats.length === 0
              ? <p className="alert text-sm"><Unlink size={16} />Aucun client non lié : lance « Lire Keycloak » ou déclare un client dans un keycloak.yaml.</p>
              : <div className="grid gap-2 sm:grid-cols-2 max-h-[28rem] overflow-y-auto p-1 -m-1" role="radiogroup" aria-label="Client à lier">
                  {clients.map((c) => (
                    <CarteChoix key={`${c.realm}/${c.ligne.client.client_id}`} nom="client" valeur={`${c.realm}/${c.ligne.client.client_id}`} coche={clef === `${c.realm}/${c.ligne.client.client_id}`} onChoisir={() => setClef(`${c.realm}/${c.ligne.client.client_id}`)} testId={`choix-client-${c.ligne.client.client_id}`}>
                      <div className="grid place-items-center size-10 shrink-0 rounded-xl bg-base-200 ring-1 ring-base-300" aria-hidden><IconeClient l={c.ligne} /></div>
                      <div className="min-w-0"><div className="font-medium truncate">{c.ligne.client.nom || c.ligne.client.client_id}</div><div className="font-mono text-xs text-base-content/60 truncate">{c.ligne.client.client_id} · {c.realm}</div></div>
                    </CarteChoix>
                  ))}
                  {clients.length === 0 && <p className="text-sm text-base-content/60 sm:col-span-2">Aucun client ne correspond à la recherche.</p>}
                </div>}
            {choix && <p className="text-xs text-base-content/60 flex flex-wrap gap-x-3 gap-y-1"><span>{typeClient(choix.ligne)}</span><span>{choix.ligne.client.actif ? "actif" : "désactivé"}</span><span>{choix.ligne.client.redirections.length} redirection(s)</span></p>}
          </div>
        ) : etape === 1 ? (
          <div className="space-y-3" data-testid="etape-ressource">
            <h2 className="font-medium">À quelle ressource ?</h2>
            <p className="text-sm text-base-content/60">Stack du catalogue qui utilise ce client pour se connecter.</p>
            <Recherche valeur={q2} onChange={setQ2} placeholder="Rechercher une ressource" />
            <div className="space-y-4 max-h-[28rem] overflow-y-auto p-1 -m-1" role="radiogroup" aria-label="Ressource">
              {[...parServeur.entries()].map(([serveur, rs]) => (
                <div key={serveur} className="space-y-2">
                  <h3 className="text-xs uppercase tracking-wide text-base-content/50">{serveur}</h3>
                  <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
                    {rs.map((r) => (
                      <CarteChoix key={r} nom="ressource" valeur={r} coche={ressource === r} onChoisir={() => { setRessource(r); setLibre(""); }} testId={`choix-ressource-${r}`}>
                        <div className="grid place-items-center size-10 shrink-0 rounded-xl bg-base-200 ring-1 ring-base-300" aria-hidden><StackIcon stack={r} server={serveur} size={22} /></div>
                        <div className="min-w-0"><div className="font-medium truncate">{r.split("/").slice(1).join("/")}</div><div className="font-mono text-xs text-base-content/60 truncate">{r}</div></div>
                      </CarteChoix>
                    ))}
                  </div>
                </div>
              ))}
              {parServeur.size === 0 && <p className="text-sm text-base-content/60">{stacks.length ? "Aucune ressource ne correspond." : "Catalogue indisponible : saisis la ressource ci-dessous."}</p>}
            </div>
            <label className="block text-sm"><span className="block text-base-content/70">Autre ressource (saisie libre, vérifiée par le serveur)</span>
              <input className="input input-bordered w-full sm:max-w-md mt-1 font-mono" placeholder="ex. project/bield" value={libre} onChange={(e) => { setLibre(e.target.value); if (e.target.value) setRessource(""); }} data-testid="ressource-libre" />
            </label>
          </div>
        ) : etape === 2 ? (
          <div className="space-y-3" data-testid="etape-verifications">
            <h2 className="font-medium">Vérifications</h2>
            <ul className="space-y-2">{verifs.map((v, i) => <Verif key={i} niveau={v.niveau}>{v.texte}</Verif>)}</ul>
            {bloque && <div role="alert" className="alert alert-error alert-soft text-sm"><CircleAlert size={16} />Une vérification bloque la liaison : reviens en arrière pour corriger.</div>}
          </div>
        ) : choix && (
          <div className="space-y-4" data-testid="etape-recap">
            <h2 className="font-medium">Récapitulatif</h2>
            <div className="flex flex-wrap items-center justify-center gap-4 rounded-box bg-base-200/60 p-5">
              <div className="flex items-center gap-3"><div className="grid place-items-center size-12 rounded-xl bg-base-100 ring-1 ring-base-300" aria-hidden><IconeClient l={choix.ligne} taille={26} /></div><div><div className="font-semibold">{choix.ligne.client.nom || choix.ligne.client.client_id}</div><div className="font-mono text-xs text-base-content/60">{choix.ligne.client.client_id} · {choix.realm}</div></div></div>
              <Link2 className="text-primary" size={22} aria-label="sera lié à" />
              <div className="flex items-center gap-3"><div className="grid place-items-center size-12 rounded-xl bg-base-100 ring-1 ring-base-300" aria-hidden><StackIcon stack={cible} server={cible.split("/")[0]} size={26} /></div><div><div className="font-semibold">{cible.split("/").slice(1).join("/") || cible}</div><div className="font-mono text-xs text-base-content/60">{cible}</div></div></div>
            </div>
            <div className="grid gap-3 sm:grid-cols-2 text-sm">
              <div className="rounded-box border border-success/30 bg-success/5 p-3 space-y-1"><p className="font-medium text-success flex items-center gap-1.5"><Check size={14} />Sera fait</p><p>Le lien est ajouté au brouillon (entrée du <code>keycloak.yaml</code> de la stack), à proposer avec les autres en une pull request cloud-infra. Il n'existe qu'une fois celle-ci fusionnée.</p></div>
              <div className="rounded-box border border-base-300 p-3 space-y-1"><p className="font-medium flex items-center gap-1.5"><Lock size={14} />Ne sera pas fait</p><p>Aucune écriture dans Keycloak (client, attributs, secrets) ni dans le dépôt tant que la pull request n'est pas fusionnée.</p></div>
            </div>
            {apercu.chargement && <p className="text-sm text-base-content/70 flex items-center gap-2"><span className="loading loading-spinner loading-sm" />Lecture complète du client dans Keycloak pour constituer l'entrée…</p>}
            {apercu.erreur && <div role="alert" className="alert alert-error text-sm"><CircleX size={16} />{apercu.erreur}</div>}
            {apercu.lien && <KeycloakApercuEntree lien={apercu.lien} />}
            {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="erreur-lien"><CircleX size={16} />{erreur}</div>}
            {erreur && codeErreur === "deja_au_brouillon" && <RetraitBrouillon message={erreur} onRetire={() => { setErreur(undefined); setCodeErreur(undefined); onAjoute("Brouillon du fichier retiré."); }} />}
          </div>
        )}
      </div>

      {!fait && (
        <footer className="flex items-center justify-between gap-2">
          <button className="btn btn-ghost" onClick={() => (etape === 0 ? onFermer() : setEtape(etape - 1))} disabled={envoi} data-testid="assistant-precedent"><ArrowLeft size={15} />{etape === 0 ? "Annuler" : "Précédent"}</button>
          {etape < 3
            ? <button className="btn btn-primary" onClick={() => setEtape(etape + 1)} disabled={!peutSuivre} data-testid="assistant-suivant">Suivant <ArrowRight size={15} /></button>
            : <button className="btn btn-primary" onClick={() => void valider()} disabled={envoi || !cible || bloque} data-testid="confirmer-lien">{envoi ? <span className="loading loading-spinner loading-sm" /> : <Link2 size={15} />} Ajouter au brouillon</button>}
        </footer>
      )}
    </section>
  );
}
