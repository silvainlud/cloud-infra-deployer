// Page Keycloak (étapes 1 et 2) : clients de chaque realm couvert, présentés en cartes (jamais en tableau), classés
// À examiner / Non liés / Liés / Système. Lecture seule côté Keycloak : « Lire Keycloak » lance la tâche `keycloak-lecture`,
// « Lier » la tâche `keycloak-lien` (base du deployer seulement). Les cartes Système n'ont aucune action.
// Aucun secret n'existe dans les données reçues.
import { ArrowLeft, Boxes, ChevronRight, CircleCheck, CircleX, KeyRound, Link2, Lock, RefreshCw, RefreshCcw, Search, ShieldAlert, ShieldCheck, TriangleAlert, Undo2, Unlink, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { NodeIcon } from "../diagram/icons";
import { keycloakApi, type InventaireRealm, type LigneClient, type LigneVariable, type StatutKeycloak } from "../keycloakApi";
import { FilArianeHero } from "../components/FilAriane";
import DrawerClient from "./KeycloakDrawer";
import { EtatVariablesCtx, type EtatVariables } from "./KeycloakCartes";
import { CarteClient, CarteRessource, EtatVide, type ActionAdminCarte, SqueletteCartes, type Famille } from "./KeycloakCartes";
import { BarreBrouillon } from "../components/ValidationBrouillon";
import DroitAucun from "./KeycloakDroit";
import KeycloakPlan from "./KeycloakPlan";
import KeycloakPlanWizard from "./KeycloakPlanWizard";
import KeycloakPlanValidation from "./KeycloakPlanValidation";
import KeycloakLier, { type CibleLien } from "./KeycloakLier";
import KeycloakAdmin, { type CibleAdmin } from "./KeycloakAdmin";
import KeycloakResync, { type CibleResync } from "./KeycloakResync";
import { ErreurChargement } from "../components/PageErreur";

type Filtre = "tout" | "geres" | "non_lies" | "a_examiner" | "systeme";

/** Un client non lié mais déclaré `mode: observe` dans le dépôt est « lié » (carte et filtre « Liés »). */
const famille = (l: LigneClient): Famille => (l.classe.classe === "non_lie" && l.ressource ? "gere" : l.classe.classe);
const GRILLE_DENSE = "grid gap-3 md:grid-cols-2 2xl:grid-cols-3 items-start";

function Section({ id, icone: Icone, titre, n, ton = "", children }: { id: string; icone: typeof Boxes; titre: string; n: number; ton?: string; children: ReactNode }) {
  return (
    <section className="space-y-2" data-testid={id}>
      <h3 className={`flex items-center gap-2 text-sm font-medium ${ton}`}><Icone size={15} />{titre}<span className="badge badge-sm badge-ghost">{n}</span></h3>
      {children}
    </section>
  );
}

/** Cause lisible d'un accès refusé : le serveur envoie déjà le diagnostic ; on ajoute l'action à faire quand on la reconnaît. */
function indice(erreur: string): string | null {
  if (/kc-admin-api|audience/i.test(erreur)) return "Ajouter le client scope « kc-admin-api » en Default au client d'accès du realm (Keycloak 26.8.2 et suivants).";
  if (/view-clients|droits insuffisants/i.test(erreur)) return "Assigner le rôle realm-management « view-clients » au compte de service du client d'accès.";
  if (/refusé \(40[01]\)|a été refusé/i.test(erreur)) return "Vérifier le secret et l'identifiant du client d'accès (variables KEYCLOAK_ACCES_<REALM>_…).";
  if (/absente? ou vide|non configuré/i.test(erreur)) return "Renseigner la variable d'environnement indiquée, puis relancer le service.";
  return null;
}

function AccesKeycloak({ r }: { r: InventaireRealm }) {
  if (!r.erreur) return <span className="badge badge-sm badge-success badge-soft gap-1" data-testid="acces-ok"><CircleCheck size={12} />accès OK</span>;
  return <span className="badge badge-sm badge-error badge-soft gap-1" data-testid="acces-refuse"><CircleX size={12} />accès refusé</span>;
}

function Compteur({ icone: Icone, n, label, ton }: { icone: typeof Boxes; n: number; label: string; ton: string }) {
  return <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs bg-base-200 ${n ? ton : "text-base-content/40"}`} title={label}><Icone size={13} /><strong>{n}</strong><span className="hidden sm:inline">{label}</span></span>;
}

/** Premier niveau : un realm = une grande carte (compteurs, état de l'accès) ; un clic ouvre la liste de ses clients. */
function CarteRealm({ r, onOuvrir }: { r: InventaireRealm; onOuvrir: () => void }) {
  const n = (f: Famille) => r.clients.filter((l) => famille(l) === f).length;
  return (
    <button type="button" onClick={onOuvrir} className={`keycloak-carte keycloak-entree ${r.erreur ? "keycloak-erreur" : n("a_examiner") > 0 ? "keycloak-examiner" : n("non_lie") > 0 ? "keycloak-nonlie" : "keycloak-ok"} group text-left border border-base-300 bg-gradient-to-br from-base-100 to-base-200/60 p-5 space-y-4 transition-all hover:shadow-lg hover:-translate-y-1 hover:border-primary/40 focus-visible:outline-2 outline-primary outline-offset-2`} data-testid={`carte-realm-${r.realm}`} aria-label={`Ouvrir le realm ${r.realm}`}>
      <div className="flex items-center gap-3">
        <div className="grid place-items-center size-14 rounded-2xl bg-primary/15 text-primary ring-1 ring-primary/30" aria-hidden><KeyRound size={28} /></div>
        <div className="min-w-0 flex-1"><h2 className="text-lg font-semibold leading-tight truncate">{r.realm}</h2><p className="text-xs text-base-content/60">{r.erreur ? "inventaire indisponible" : `${r.clients.length} client${r.clients.length > 1 ? "s" : ""}`}</p></div>
        <ChevronRight size={18} className="text-base-content/40 transition-transform group-hover:translate-x-0.5" aria-hidden />
      </div>
      {r.erreur
        ? <p className="flex items-start gap-2 text-sm text-error"><TriangleAlert size={15} className="mt-0.5 shrink-0" />Accès refusé : ouvrir pour voir la cause.</p>
        : <div className="flex flex-wrap gap-2"><Compteur icone={ShieldCheck} n={n("gere")} label="liés" ton="text-success" /><Compteur icone={Unlink} n={n("non_lie")} label="non liés" ton="text-info" />{n("a_examiner") > 0 && <Compteur icone={ShieldAlert} n={n("a_examiner")} label="à examiner" ton="text-ambre" />}<Compteur icone={Lock} n={n("systeme")} label="système" ton="text-base-content/70" /></div>}
      <AccesKeycloak r={r} />
    </button>
  );
}

/** Indicateur de dérive (page des realms) : « N écarts avec le dépôt ». Silencieux si indisponible (mode off, dépôt invalide). */
function Derive() {
  const d = useAsync(() => keycloakApi.derive().catch(() => null), []);
  if (!d.data) return null;
  if (d.data.ecarts === 0) return <p className="text-sm text-success flex items-center gap-1.5" data-testid="derive-ok"><ShieldCheck size={15} />Keycloak est conforme au dépôt.</p>;
  const par = new Map<string, number>();
  for (const l of d.data.lignes) par.set(l.realm, (par.get(l.realm) ?? 0) + 1);
  return (
    <div role="status" className="alerte-ambre text-sm items-start" data-testid="derive">
      <TriangleAlert size={16} className="mt-0.5" />
      <div className="flex-1">
        <strong>{d.data.ecarts} écart{d.data.ecarts > 1 ? "s" : ""} avec le dépôt</strong>
        <span className="text-base-content/70"> — {[...par].map(([r, n]) => `${r} : ${n}`).join(" · ")}. Calculez le plan ci-dessous pour le détail.</span>
      </div>
    </div>
  );
}

function Realm({ r, filtre, requete, peutLier, onLier, onResync, mode, estAdmin, droit, geree, onAdmin }: { r: InventaireRealm; filtre: Filtre; requete: string; peutLier: boolean; onLier: (c: CibleLien) => void; onResync: (cibles: CibleResync[], titre: string) => void; mode: string; estAdmin: boolean; droit: string; geree: (realm: string, client_id: string) => boolean; onAdmin: (c: CibleAdmin) => void }) {
  // État des variables injectées : indisponible (injection non configurée, mode off) = rien d'affiché, sans bruit.
  // Une réponse 4xx (non configurée, mode off) = rien d'affiché ; une panne (5xx, réseau) = erreur visible avec « Revérifier ».
  const vars = useAsync(() => keycloakApi.variables().catch((e) => { if (e instanceof ApiError && e.status < 500) return [] as LigneVariable[]; throw e; }), [r.realm]);
  const [reverif, setReverif] = useState(false);
  const reverifier = async () => { setReverif(true); try { await vars.reload(); } finally { setReverif(false); } };
  const etatVars: EtatVariables = vars.loading && !vars.data ? "chargement" : vars.error && !vars.data ? "erreur" : reverif ? "rafraichissement" : "pret";
  const duRealm = (vars.data ?? []).filter((v) => v.realm === r.realm);
  const aReprendre = duRealm.filter((v) => v.etat === "absent" || v.etat === "divergent").length;
  const [reprise, setReprise] = useState<string>();
  const reprendre = async () => {
    setReprise("en cours…");
    try { const x = await keycloakApi.injecter(); setReprise(`${x.ecrites.length} variable(s) écrite(s)`); } catch (e) { setReprise((e as Error).message); }
    void vars.reload();
  };
  const q = requete.trim().toLowerCase();
  const visibles = r.clients.filter((l) => !q || [l.client.client_id, l.client.nom ?? "", l.ressource ?? "", l.classe.classe === "gere" ? (l.classe.ressource ?? "") : ""].some((s) => s.toLowerCase().includes(q)));
  const tous = (f: Famille) => r.clients.filter((l) => famille(l) === f).length;
  const filtreDe: Record<Famille, Filtre> = { gere: "geres", non_lie: "non_lies", a_examiner: "a_examiner", systeme: "systeme" };
  // Le filtre et la recherche s'appliquent aux CLIENTS ; une ressource sans client visible disparaît.
  const affiches = visibles.filter((l) => filtre === "tout" || filtreDe[famille(l)] === filtre);
  const systeme = affiches.filter((l) => famille(l) === "systeme");
  const ressourceDe = (l: LigneClient) => l.ressource ?? (l.classe.classe === "gere" ? l.classe.ressource : null);
  const parRessource = new Map<string, LigneClient[]>();
  const sansRessource: LigneClient[] = [];
  for (const l of affiches.filter((x) => famille(x) !== "systeme")) {
    const k = ressourceDe(l);
    if (k) parRessource.set(k, [...(parRessource.get(k) ?? []), l]); else sansRessource.push(l);
  }
  const ressourcesTriees = [...parRessource.entries()].sort(([x], [y]) => x.localeCompare(y));
  // Adopter : client non lié ayant une déclaration gérée. Supprimer : client marqué par le deployer et absent de tout keycloak.yaml.
  const actionAdmin = (l: LigneClient): ActionAdminCarte | undefined => {
    const adoptable = l.classe.classe === "non_lie" && geree(r.realm, l.client.client_id);
    const orphelin = l.classe.classe === "a_examiner" && l.classe.raison.includes("absent de tout keycloak.yaml");
    // Client libre : non lié (aucune ressource), non déclaré, non système : supprimable sur décision de l'administrateur.
    const libre = l.classe.classe === "non_lie" && !adoptable && !l.ressource;
    if (!adoptable && !orphelin && !libre) return undefined;
    const action = adoptable ? "adopter" : "supprimer";
    const explication = !estAdmin ? `Réservé à l'administrateur Keycloak (votre droit : ${droit})` : mode !== "ecriture" ? "Mode écriture requis (DEPLOYER_KEYCLOAK_MODE=ecriture)" : "";
    return { action, actif: estAdmin && mode === "ecriture", explication, onClick: () => onAdmin({ action, realm: r.realm, ligne: l }) };
  };
  const [sp, setSp] = useSearchParams();
  const ouvrir = (id: string) => setSp((p) => { const n = new URLSearchParams(p); n.set("client", id); return n; });
  const fermer = () => setSp((p) => { const n = new URLSearchParams(p); n.delete("client"); return n; }, { replace: true });
  const choisi = r.clients.find((x) => x.client.client_id === sp.get("client"));
  const carte = (l: LigneClient) => <CarteClient key={l.client.uuid} onOuvrir={ouvrir} l={l} famille={famille(l)} peutLier={peutLier} variables={duRealm.filter((v) => v.client_id === l.client.client_id)} onLier={() => onLier({ realm: r.realm, client_id: l.client.client_id })} admin={actionAdmin(l)} />;
  const rien = !r.erreur && affiches.length === 0;
  const aide = r.erreur ? indice(r.erreur) : null;
  return (
    <EtatVariablesCtx.Provider value={etatVars}>
    <section className="space-y-4" data-testid={`realm-${r.realm}`} aria-busy={etatVars === "chargement" || etatVars === "rafraichissement"}>
      {mode !== "off" && (
        <div role="status" aria-live="polite" className={`flex flex-wrap items-center gap-2 text-xs rounded-box px-3 py-1.5 border ${etatVars === "erreur" ? "alerte-ambre" : "border-base-300 bg-base-100 text-base-content/80"} ${etatVars === "chargement" || etatVars === "rafraichissement" ? "keycloak-progression" : ""}`} data-testid="verification-variables">
          {etatVars === "chargement" && <><span className="loading loading-spinner loading-xs" />Vérification des variables d'environnement dans Coolify… (les états s'affichent à la fin de la lecture)</>}
          {etatVars === "rafraichissement" && <><span className="loading loading-spinner loading-xs" />Revérification en cours, l'état précédent reste affiché.</>}
          {etatVars === "erreur" && <><TriangleAlert size={14} /><span className="flex-1">Vérification des variables impossible : {(vars.error as Error | undefined)?.message ?? "lecture échouée"}.</span></>}
          {etatVars === "pret" && <><CircleCheck size={14} className="text-success" />Variables vérifiées.</>}
          <button type="button" className="btn btn-xs btn-ghost ml-auto gap-1" onClick={() => void reverifier()} disabled={etatVars === "chargement" || reverif} data-testid="reverifier-variables">
            {reverif || etatVars === "chargement" ? <span className="loading loading-spinner loading-xs" /> : <RefreshCw size={12} />}{etatVars === "erreur" ? "Réessayer" : "Revérifier"}
          </button>
        </div>
      )}
      {aReprendre > 0 && (
        <div role="status" className="alerte-ambre text-sm items-center" data-testid="variables-divergentes">
          <TriangleAlert size={16} /><span className="flex-1">{aReprendre} variable(s) injectée(s) absente(s) ou divergente(s) dans Coolify.{reprise && <> {reprise}</>}</span>
          {mode === "ecriture" && peutLier
            ? <button className="btn btn-sm" onClick={() => void reprendre()} data-testid="reprendre-injection">Reprendre</button>
            : <span className="text-xs">Mode écriture et droit opérateur requis pour reprendre.</span>}
        </div>
      )}
      <header className="rounded-box border border-base-300 bg-gradient-to-br from-base-100 to-base-200/60 p-4">
        <div className="flex flex-wrap items-center gap-3">
          <div className="grid place-items-center size-11 rounded-xl bg-primary/10 text-primary ring-1 ring-primary/20" aria-hidden><KeyRound size={22} /></div>
          <div className="min-w-0">
            <h2 className="text-lg font-semibold leading-tight truncate">{r.realm}</h2>
            <p className="text-xs text-base-content/60">{r.clients.length} client{r.clients.length > 1 ? "s" : ""} · realm couvert</p>
          </div>
          <div className="flex flex-wrap items-center gap-2 ml-auto">
            <Compteur icone={ShieldCheck} n={tous("gere")} label="liés" ton="text-success" />
            <Compteur icone={Unlink} n={tous("non_lie")} label="non liés" ton="text-info" />
            {tous("a_examiner") > 0 && <Compteur icone={ShieldAlert} n={tous("a_examiner")} label="à examiner" ton="text-ambre" />}
            <Compteur icone={Lock} n={tous("systeme")} label="système" ton="text-base-content/70" />
            {peutLier && mode !== "off" && tous("gere") > 0 && <button type="button" className="btn btn-soft btn-sm" onClick={() => onResync(r.clients.filter((l) => famille(l) === "gere").map((l) => ({ realm: r.realm, client_id: l.client.client_id })), `${tous("gere")} client(s) lié(s) du realm ${r.realm}`)} data-testid="resync-realm"><RefreshCcw size={14} /> Resynchroniser</button>}
            <AccesKeycloak r={r} />
          </div>
        </div>
        {r.erreur && (
          <div role="alert" className="mt-3 rounded-box border border-error/30 bg-error/10 p-3 text-sm space-y-1" data-testid="realm-erreur">
            <p className="flex items-start gap-2 font-medium text-error"><TriangleAlert size={16} className="mt-0.5 shrink-0" />Keycloak refuse l'accès au deployer pour ce realm</p>
            <p className="text-base-content/80 break-words">{r.erreur}</p>
            {aide && <p className="text-base-content/70">À faire : {aide}</p>}
          </div>
        )}
      </header>
      {!r.erreur && (rien
        ? (q || filtre !== "tout"
            ? <EtatVide icone={Search} titre="Rien ne correspond… pour l'instant" texte="Essayez un autre mot, ou revenez au filtre « Tous » pour revoir tous les clients de ce realm." />
            : <EtatVide icone={Boxes} titre="Ce realm est encore tout calme" texte="Aucun client n'a été lu. Un clic sur « Actualiser » relève l'inventaire, sans rien modifier." />)
        : (
          <div className="space-y-5">
            {ressourcesTriees.length > 0 && (
              <Section id="onglet-ressources" icone={Boxes} titre="Ressources" n={ressourcesTriees.length} ton="text-success">
                <div className={GRILLE_DENSE} data-testid="grille-ressources">
                  {ressourcesTriees.map(([res, ls]) => <CarteRessource key={res} onOuvrir={ouvrir} ressource={res} clients={ls.map((l) => ({ l, famille: famille(l), variables: duRealm.filter((v) => v.client_id === l.client.client_id), admin: actionAdmin(l) }))} />)}
                </div>
              </Section>
            )}
            {sansRessource.length > 0 && (
              <Section id="onglet-sans-ressource" icone={Unlink} titre="Sans ressource" n={sansRessource.length} ton="text-info">
                <p className="text-xs text-base-content/60">Clients non liés ou à examiner : lie-les à une ressource, ou résous l'ambiguïté (aucune écriture tant qu'elle persiste).</p>
                <div className={GRILLE_DENSE}>{sansRessource.map(carte)}</div>
              </Section>
            )}
            {systeme.length > 0 && (
              <Section id="onglet-systeme" icone={Lock} titre="Système (lecture seule)" n={systeme.length} ton="text-base-content/80">
                <p className="text-xs text-base-content/60 flex items-center gap-1"><Lock size={12} />Ces clients ne sont jamais modifiés par le deployer : aucune action n'est proposée.</p>
                <div className={GRILLE_DENSE}>{systeme.map(carte)}</div>
              </Section>
            )}
          </div>
        ))}
      {choisi && <DrawerClient key={choisi.client.uuid} item={{ l: choisi, famille: famille(choisi), variables: duRealm.filter((v) => v.client_id === choisi.client.client_id), admin: actionAdmin(choisi), peutLier: peutLier, onLier: () => onLier({ realm: r.realm, client_id: choisi.client.client_id }), onResync: peutLier && mode !== "off" && famille(choisi) === "gere" ? (portee) => { const res = ressourceDe(choisi); const ls = portee === "ressource" && res ? r.clients.filter((l) => famille(l) === "gere" && ressourceDe(l) === res) : [choisi]; onResync(ls.map((l) => ({ realm: r.realm, client_id: l.client.client_id })), portee === "ressource" && res ? `ressource ${res}` : choisi.client.client_id); } : undefined, ressource: ressourceDe(choisi) }} onFermer={fermer} />}
    </section>
    </EtatVariablesCtx.Provider>
  );
}

const CLE_REALM = "deployer-keycloak-realm";
const memo = { lire: () => { try { return localStorage.getItem(CLE_REALM) ?? ""; } catch { return ""; } }, ecrire: (n: string) => { try { localStorage.setItem(CLE_REALM, n); } catch { /* stockage indisponible : sans importance */ } } };

/** Deux niveaux : /keycloak (choix du realm, grandes cartes) puis /keycloak/:realm (clients de ce realm). Le realm est dans l'URL (lien partageable, retour du navigateur) et mémorisé. */
export default function Keycloak() {
  const { realm: realmUrl } = useParams();
  const [query, setQuery] = useSearchParams();
  const realm = realmUrl ? decodeURIComponent(realmUrl) : "";
  const nav = useNavigate();
  const statut = useAsync<StatutKeycloak>(keycloakApi.statut, []);
  const inv = useAsync(keycloakApi.inventaire, []);
  // Le catalogue sert à choisir la ressource d'un lien ; sans lui, la saisie reste libre (le serveur valide).
  const diagram = useAsync(() => api.diagram().catch(() => null), []);
  const ressources = useMemo(() => Object.keys(diagram.data?.catalog.nodes ?? {}).sort(), [diagram.data]);
  const brouillon = useAsync(() => keycloakApi.brouillon().catch(() => null), []);
  const [lecture, setLecture] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const [filtre, setFiltre] = useState<Filtre>("tout");
  const [requete, setRequete] = useState("");
  const [lier, setLier] = useState<CibleLien | "choix" | null>(null);
  const [admin, setAdmin] = useState<CibleAdmin | null>(null);
  const [planOuvert, setPlanOuvert] = useState(false);
  // Retour d'action (comme « Liens Coolify ») : le message reste affiché sur la liste quand l'assistant se ferme.
  const [info, setInfo] = useState<string>();
  const ajoute = (message?: string) => { void brouillon.reload(); if (message) setInfo(message); };
  const [resync, setResync] = useState<{ cibles: CibleResync[]; titre: string } | null>(null);
  const declarations = useAsync(() => keycloakApi.liens().then((x) => x.declarations).catch(() => []), []);
  const geree = (re: string, id: string) => (declarations.data ?? []).some((d) => d.realm === re && d.client_id === id && d.mode === "gere");
  const ouvrir = (n: string) => { setRequete(""); setFiltre("tout"); if (n) memo.ecrire(n); nav(n ? `/keycloak/${encodeURIComponent(n)}` : "/keycloak"); };
  const lire = async () => {
    setLecture(true); setErreur(undefined);
    try { await keycloakApi.lire(); await inv.reload(); await statut.reload(); }
    catch (e) { setErreur((e as Error).message); }
    finally { setLecture(false); }
  };
  // Inventaire absent (redémarrage du service, première visite) : chargement automatique, une seule fois par visite. Le serveur n'admet
  // qu'une lecture à la fois (une autre en cours → 409) : on attend alors qu'elle publie l'inventaire au lieu d'insister.
  const autoLecture = useRef(false);
  useEffect(() => {
    if (autoLecture.current || !statut.data || statut.data.mode === "off" || inv.loading || inv.error || inv.data) return;
    autoLecture.current = true;
    void (async () => {
      setLecture(true); setErreur(undefined);
      try { await keycloakApi.lire(); }
      catch (e) {
        if (e instanceof ApiError && e.status === 409) {
          for (let i = 0; i < 20; i++) { await new Promise((r) => setTimeout(r, 1500)); const x = await keycloakApi.inventaire().catch(() => null); if (x) break; }
        } else { setErreur(`Chargement automatique impossible : ${(e as Error).message}`); setLecture(false); return; }
      }
      await inv.reload(); await statut.reload(); setLecture(false);
    })();
  }, [statut.data, inv.loading, inv.error, inv.data]);
  if (statut.error instanceof ApiError && statut.error.status === 404) return <EtatVide icone={KeyRound} titre="Gestion Keycloak non montée" texte="La gestion des clients Keycloak n'est pas montée sur ce service." />;
  if (statut.error) return <ErreurChargement erreur={statut.error} reload={statut.reload} />;
  if (!statut.data) return <div className="space-y-5"><div className="skeleton h-16 w-full" /><SqueletteCartes n={3} /></div>;
  const s = statut.data;
  const peutLier = s.role_keycloak === "operateur" || s.role_keycloak === "admin";
  const inventaire = inv.data;
  const realms = inventaire?.realms ?? [];
  const courant = realms.find((r) => r.realm === realm);
  const compte = (f: Famille) => (courant?.clients ?? []).filter((l) => famille(l) === f).length;
  const filtres: [Filtre, string, typeof Boxes, number | null][] = [
    ["tout", "Tous", Boxes, null], ["a_examiner", "À examiner", ShieldAlert, compte("a_examiner")], ["non_lies", "Non liés", Unlink, compte("non_lie")],
    ["geres", "Liés", ShieldCheck, compte("gere")], ["systeme", "Système", Lock, compte("systeme")],
  ];
  const barre = brouillon.data && <BarreBrouillon titre="Liens Keycloak" nombre={Math.max(brouillon.data.suivi.total, brouillon.data.fichiers.length)} vers="/keycloak/valider" />;
  if (query.has("step_up")) return <KeycloakPlanValidation key={`${query.get("step_up")}:${query.get("validation")}`} mode={s.mode} peut={peutLier && s.mode !== "off"} onFermer={() => { const q = new URLSearchParams(query); q.delete("step_up"); q.delete("validation"); setQuery(q, { replace: true }); setPlanOuvert(false); }} />;
  if (planOuvert) return <KeycloakPlanWizard mode={s.mode} peut={peutLier && s.mode !== "off"} onFermer={() => setPlanOuvert(false)} onFait={() => void lire()} />;
  if (resync) return <><KeycloakResync cibles={resync.cibles} titre={resync.titre} peut={peutLier && s.mode !== "off"} onFermer={() => setResync(null)} onAjoute={ajoute} />{barre}</>;
  if (admin) return <KeycloakAdmin cible={admin} onFermer={() => setAdmin(null)} onFait={() => void lire()} />;
  if (lier && inventaire) return <><KeycloakLier inventaire={inventaire} ressources={ressources} realm={realm || undefined} initial={lier === "choix" ? undefined : lier} peutLier={peutLier} mode={s.mode} onFermer={() => setLier(null)} onAjoute={ajoute} />{barre}</>;
  const precedent = memo.lire();
  return (
    <div className="space-y-5 keycloak-page">
      <header className="keycloak-hero flex flex-wrap items-center gap-4">
        <div className="grid place-items-center size-16 rounded-2xl bg-base-100 ring-1 ring-base-300 shadow-md relative z-10" aria-hidden><NodeIcon name="keycloak" kind="stack" size={40} /></div>
        <div className="min-w-0">
          <FilArianeHero />
          {realm && <Link to="/keycloak" className="inline-flex items-center gap-1 text-xs link link-hover mb-0.5" data-testid="retour-realms"><ArrowLeft size={12} />Realms</Link>}
          <h1 className="text-3xl font-bold tracking-tight leading-tight">{realm || "Realms"}</h1>
          <p className="text-base-content/70 text-sm">{realm ? "Les clients de ce realm, reliés à vos ressources. Lecture seule : rien n'est écrit dans Keycloak depuis cette page." : "Bienvenue : choisissez un realm pour voir ses clients et leur lien avec vos ressources. Lecture seule."}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2 ml-auto">
          <span className={`badge badge-sm ${s.mode === "off" ? "badge-ghost" : s.mode === "lecture" ? "badge-info badge-soft" : "badge-warning badge-soft"}`} data-testid="mode" title="Réglage global de l'instance (DEPLOYER_KEYCLOAK_MODE), indépendant de vos droits">Instance : {s.mode === "off" ? "désactivée" : s.mode === "lecture" ? "lecture seule" : "écriture activée"}</span>
          {s.role_keycloak !== "aucun" && <span className="badge badge-sm badge-ghost gap-1" data-testid="role-keycloak" title="Vos permissions effectives, voir Diagnostic > Mes droits"><ShieldCheck size={12} />Vos droits : {{ lecture: "consultation", operateur: "opération", admin: "administration" }[s.role_keycloak]}{s.perimetres?.length ? ` (${s.perimetres.join(", ")})` : ""}</span>}
          {inventaire && <span className="text-xs text-base-content/60" data-testid="lu-a">lu le {fmtDate(inventaire.lu_a)}</span>}
          {inventaire && peutLier && (!realm || courant) && <button className="btn btn-soft btn-sm" onClick={() => setLier("choix")} data-testid="ouvrir-assistant"><Link2 size={14} /> Lier un client</button>}
          <button className="btn btn-primary btn-sm" onClick={() => void lire()} disabled={lecture || s.mode === "off"} data-testid="lire">
            {lecture ? <span className="loading loading-spinner loading-xs" /> : <RefreshCw size={14} />} Actualiser
          </button>
        </div>
      </header>
      {s.role_keycloak === "aucun" && <DroitAucun d={s.diagnostic_droit} />}
      {s.mode === "off" && <div className="alert text-sm" data-testid="mode-off">La fonctionnalité est désactivée (<code>DEPLOYER_KEYCLOAK_MODE=off</code>) : aucun appel n'est fait à Keycloak.</div>}
      {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="erreur-lecture">{erreur}</div>}
      {info && <div role="status" className="alert alert-success alert-soft text-sm flex justify-between" data-testid="ajoute">{info}<button className="btn btn-ghost btn-xs" onClick={() => setInfo(undefined)} aria-label="Fermer">Fermer</button></div>}
      {inventaire?.problemes.map((p) => <div key={p} className="alerte-ambre text-sm" data-testid="probleme"><TriangleAlert size={15} />{p}</div>)}
      {!inventaire ? (
        s.mode !== "off" && (lecture || inv.loading
          ? <SqueletteCartes n={3} />
          : <div data-testid="pas-d-inventaire"><EtatVide icone={KeyRound} titre="Aucun inventaire chargé" texte="Le chargement automatique n'a pas abouti : « Actualiser » relève les clients de chaque realm couvert, sans rien modifier. Rien n'est écrit." /></div>)
      ) : realms.length === 0 ? (
        <EtatVide icone={Boxes} titre="Aucun client Keycloak dans votre périmètre" texte={<>Aucun realm ne contient de client rattaché à vos périmètres. Si un realm devrait apparaître, vérifiez sa déclaration dans le fichier central <code>keycloak.yaml</code> du dépôt.</>} />
      ) : !realm ? (
        <div className="space-y-4" data-testid="niveau-realms">
          {precedent && realms.some((r) => r.realm === precedent) && (
            <button type="button" className="btn btn-ghost btn-sm gap-1.5" onClick={() => ouvrir(precedent)} data-testid="reprendre"><Undo2 size={14} />Reprendre : {precedent}</button>
          )}
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">{realms.map((r) => <CarteRealm key={r.realm} r={r} onOuvrir={() => ouvrir(r.realm)} />)}</div>
          <Derive />
          <KeycloakPlan peut={peutLier && s.mode !== "off"} admin={s.role_keycloak === "admin"} onOuvrir={() => setPlanOuvert(true)} />
        </div>
      ) : !courant ? (
        <EtatVide icone={Search} titre="Realm inconnu" texte={<>Le realm <code>{realm}</code> n'est pas couvert. <Link className="link link-primary" to="/keycloak">Retour aux realms</Link></>} />
      ) : (
        <>
          <div className="flex flex-wrap gap-1.5" role="group" aria-label="Changer de realm" data-testid="pastilles-realm">
            {realms.map((r) => (
              <button key={r.realm} type="button" className={`btn btn-xs rounded-full gap-1 ${realm === r.realm ? "btn-primary" : "btn-ghost border border-base-300"}`} aria-pressed={realm === r.realm} aria-current={realm === r.realm ? "page" : undefined} onClick={() => ouvrir(r.realm)} data-testid={`filtre-realm-${r.realm}`}>
                {r.erreur ? <CircleX size={12} /> : <KeyRound size={12} />}{r.realm}
              </button>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-3" role="search">
            <label className="input input-sm input-bordered flex items-center gap-2 w-full sm:w-72">
              <Search size={14} className="text-base-content/50" />
              <input type="search" className="grow" placeholder="Rechercher un client ou une ressource" value={requete} onChange={(e) => setRequete(e.target.value)} aria-label="Rechercher un client" data-testid="recherche" />
              {requete && <button type="button" className="btn btn-ghost btn-xs btn-circle" onClick={() => setRequete("")} aria-label="Effacer la recherche"><X size={12} /></button>}
            </label>
            <div className="flex flex-wrap gap-1.5 sm:ml-auto" role="group" aria-label="Filtrer par état">
              {filtres.map(([id, label, Icone, n]) => (
                <button key={id} type="button" className={`btn btn-xs rounded-full gap-1 ${filtre === id ? "btn-neutral" : "btn-ghost border border-base-300"}`} aria-pressed={filtre === id} onClick={() => setFiltre(id)} data-testid={`onglet-${id}`}>
                  <Icone size={12} />{label}{n !== null && <span className="opacity-60">{n}</span>}
                </button>
              ))}
            </div>
          </div>
          <Realm key={courant.realm} r={courant} filtre={filtre} requete={requete} peutLier={peutLier} onLier={setLier} onResync={(cibles, titre) => setResync({ cibles, titre })} mode={s.mode} estAdmin={s.role_keycloak === "admin"} droit={s.role_keycloak} geree={geree} onAdmin={setAdmin} />
        </>
      )}
      {barre}
    </div>
  );
}
