// Page Keycloak (étapes 1 et 2) : clients de chaque realm couvert, présentés en cartes (jamais en tableau), classés
// À examiner / Non liés / Liés / Système. Lecture seule côté Keycloak : « Lire Keycloak » lance la tâche `keycloak-lecture`,
// « Lier » la tâche `keycloak-lien` (base du deployer seulement). Les cartes Système n'ont aucune action.
// Aucun secret n'existe dans les données reçues.
import { Boxes, ChevronRight, CircleCheck, CircleX, KeyRound, Link2, Lock, RefreshCw, Search, ShieldAlert, ShieldCheck, TriangleAlert, Undo2, Unlink, X } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { NodeIcon } from "../diagram/icons";
import { keycloakApi, type InventaireRealm, type LigneClient, type LigneVariable, type StatutKeycloak } from "../keycloakApi";
import { CarteClient, EtatVide, type ActionAdminCarte, SqueletteCartes, type Famille } from "./KeycloakCartes";
import ValidationBrouillon from "../components/ValidationBrouillon";
import KeycloakPlan from "./KeycloakPlan";
import KeycloakPlanWizard from "./KeycloakPlanWizard";
import KeycloakLier, { type CibleLien } from "./KeycloakLier";
import KeycloakAdmin, { type CibleAdmin } from "./KeycloakAdmin";

type Filtre = "tout" | "geres" | "non_lies" | "a_examiner" | "systeme";

/** Un client non lié mais déclaré `mode: observe` dans le dépôt est « lié » (carte et filtre « Liés »). */
const famille = (l: LigneClient): Famille => (l.classe.classe === "non_lie" && l.ressource ? "gere" : l.classe.classe);
const GRILLE = "grid gap-3 sm:grid-cols-2 xl:grid-cols-3";

function Section({ id, icone: Icone, titre, n, ton = "", children, repliable = false, ouvert = true }: {
  id: string; icone: typeof Boxes; titre: string; n: number; ton?: string; children: ReactNode; repliable?: boolean; ouvert?: boolean;
}) {
  const entete = <span className={`flex items-center gap-2 text-sm font-medium ${ton}`}><Icone size={15} />{titre}<span className="badge badge-sm badge-ghost">{n}</span></span>;
  if (repliable) return (
    <details className="group space-y-2" open={ouvert} data-testid={id}>
      <summary className="cursor-pointer list-none select-none rounded focus-visible:outline-2 outline-primary [&::-webkit-details-marker]:hidden">{entete}</summary>
      <div className="pt-2 space-y-3">{children}</div>
    </details>
  );
  return <section className="space-y-2" data-testid={id}>{entete}{children}</section>;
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
    <button type="button" onClick={onOuvrir} className="group text-left rounded-box border border-base-300 bg-gradient-to-br from-base-100 to-base-200/60 p-5 space-y-4 transition-all hover:shadow-md hover:-translate-y-0.5 hover:border-primary/40 focus-visible:outline-2 outline-primary outline-offset-2" data-testid={`carte-realm-${r.realm}`} aria-label={`Ouvrir le realm ${r.realm}`}>
      <div className="flex items-center gap-3">
        <div className="grid place-items-center size-12 rounded-xl bg-primary/10 text-primary ring-1 ring-primary/20" aria-hidden><KeyRound size={24} /></div>
        <div className="min-w-0 flex-1"><h2 className="text-lg font-semibold leading-tight truncate">{r.realm}</h2><p className="text-xs text-base-content/60">{r.erreur ? "inventaire indisponible" : `${r.clients.length} client${r.clients.length > 1 ? "s" : ""}`}</p></div>
        <ChevronRight size={18} className="text-base-content/40 transition-transform group-hover:translate-x-0.5" aria-hidden />
      </div>
      {r.erreur
        ? <p className="flex items-start gap-2 text-sm text-error"><TriangleAlert size={15} className="mt-0.5 shrink-0" />Accès refusé : ouvrir pour voir la cause.</p>
        : <div className="flex flex-wrap gap-2"><Compteur icone={ShieldCheck} n={n("gere")} label="liés" ton="text-success" /><Compteur icone={Unlink} n={n("non_lie")} label="non liés" ton="text-info" />{n("a_examiner") > 0 && <Compteur icone={ShieldAlert} n={n("a_examiner")} label="à examiner" ton="text-warning" />}<Compteur icone={Lock} n={n("systeme")} label="système" ton="text-base-content/70" /></div>}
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
    <div role="status" className="alert alert-warning text-sm items-start" data-testid="derive">
      <TriangleAlert size={16} className="mt-0.5" />
      <div className="flex-1">
        <strong>{d.data.ecarts} écart{d.data.ecarts > 1 ? "s" : ""} avec le dépôt</strong>
        <span className="text-base-content/70"> — {[...par].map(([r, n]) => `${r} : ${n}`).join(" · ")}. Calculez le plan ci-dessous pour le détail.</span>
      </div>
    </div>
  );
}

function Realm({ r, filtre, requete, peutLier, onLier, mode, estAdmin, geree, onAdmin }: { r: InventaireRealm; filtre: Filtre; requete: string; peutLier: boolean; onLier: (c: CibleLien) => void; mode: string; estAdmin: boolean; geree: (realm: string, client_id: string) => boolean; onAdmin: (c: CibleAdmin) => void }) {
  // État des variables injectées : indisponible (injection non configurée, mode off) = rien d'affiché, sans bruit.
  const vars = useAsync(() => keycloakApi.variables().catch(() => [] as LigneVariable[]), [r.realm]);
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
  const de = (f: Famille) => visibles.filter((l) => famille(l) === f);
  const tous = (f: Famille) => r.clients.filter((l) => famille(l) === f).length;
  const geres = de("gere"), nonLies = de("non_lie"), examiner = de("a_examiner"), systeme = de("systeme");
  const montre = (f: Filtre) => filtre === "tout" || filtre === f;
  const parRessource = new Map<string, LigneClient[]>();
  for (const l of geres) { const k = l.ressource ?? (l.classe.classe === "gere" ? l.classe.ressource : null) ?? "sans ressource"; parRessource.set(k, [...(parRessource.get(k) ?? []), l]); }
  // Adopter : client non lié ayant une déclaration gérée. Supprimer : client marqué par le deployer et absent de tout keycloak.yaml.
  const actionAdmin = (l: LigneClient): ActionAdminCarte | undefined => {
    const adoptable = l.classe.classe === "non_lie" && geree(r.realm, l.client.client_id);
    const orphelin = l.classe.classe === "a_examiner" && l.classe.raison.includes("absent de tout keycloak.yaml");
    if (!adoptable && !orphelin) return undefined;
    const action = adoptable ? "adopter" : "supprimer";
    const explication = !estAdmin ? "Réservé à l'administrateur Keycloak" : mode !== "ecriture" ? "Mode écriture requis (DEPLOYER_KEYCLOAK_MODE=ecriture)" : "";
    return { action, actif: estAdmin && mode === "ecriture", explication, onClick: () => onAdmin({ action, realm: r.realm, ligne: l }) };
  };
  const carte = (l: LigneClient) => <CarteClient key={l.client.uuid} l={l} famille={famille(l)} peutLier={peutLier} variables={duRealm.filter((v) => v.client_id === l.client.client_id)} onLier={() => onLier({ realm: r.realm, client_id: l.client.client_id })} admin={actionAdmin(l)} />;
  const rien = !r.erreur && [montre("a_examiner") && examiner.length, montre("non_lies") && nonLies.length, montre("geres") && geres.length, montre("systeme") && systeme.length].every((n) => !n);
  const aide = r.erreur ? indice(r.erreur) : null;
  return (
    <section className="space-y-4" data-testid={`realm-${r.realm}`}>
      {aReprendre > 0 && (
        <div role="status" className="alert alert-warning text-sm items-center" data-testid="variables-divergentes">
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
            {tous("a_examiner") > 0 && <Compteur icone={ShieldAlert} n={tous("a_examiner")} label="à examiner" ton="text-warning" />}
            <Compteur icone={Lock} n={tous("systeme")} label="système" ton="text-base-content/70" />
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
            ? <EtatVide icone={Search} titre="Aucun client ne correspond" texte="Modifie la recherche ou le filtre pour voir les autres clients de ce realm." />
            : <EtatVide icone={Boxes} titre="Aucun client dans ce realm" texte="Aucun client n'a été lu : lance « Lire Keycloak » pour actualiser l'inventaire." />)
        : (
          <div className="space-y-5">
            {montre("a_examiner") && examiner.length > 0 && (
              <Section id="a-examiner" icone={ShieldAlert} titre="À examiner" n={examiner.length} ton="text-warning">
                <p className="text-xs text-base-content/60">Aucune écriture tant que l'ambiguïté n'est pas résolue (déclarer le client, ou corriger l'attribut dans Keycloak).</p>
                <div className={GRILLE}>{examiner.map(carte)}</div>
              </Section>
            )}
            {montre("non_lies") && (nonLies.length > 0 || filtre === "non_lies") && (
              <Section id="onglet-non-lies" icone={Unlink} titre="Non liés" n={nonLies.length} ton="text-info">
                {nonLies.length ? <div className={GRILLE}>{nonLies.map(carte)}</div> : <EtatVide icone={Link2} titre="Tout est lié" texte="Aucun client non lié dans ce realm." />}
              </Section>
            )}
            {montre("geres") && (geres.length > 0 || filtre === "geres") && (
              <Section id="onglet-geres" icone={ShieldCheck} titre="Liés à une ressource" n={geres.length} ton="text-success">
                {geres.length === 0
                  ? <EtatVide icone={ShieldCheck} titre="Aucun client géré" texte={<>Le deployer n'en gère aucun à ce stade : les clients se déclarent dans un <code>keycloak.yaml</code> de stack.</>} />
                  : [...parRessource.entries()].map(([res, ls]) => (
                      <div key={res} className="space-y-2">
                        <h3 className="text-xs font-mono text-base-content/70 flex items-center gap-1.5">{res !== "sans ressource" ? <NodeIcon name={res.split("/").pop() ?? res} kind="stack" size={14} /> : <Boxes size={14} />}{res}</h3>
                        <div className={GRILLE}>{ls.map(carte)}</div>
                      </div>
                    ))}
              </Section>
            )}
            {montre("systeme") && systeme.length > 0 && (
              <Section id="onglet-systeme" icone={Lock} titre="Système (lecture seule)" n={systeme.length} repliable ouvert={filtre === "systeme" || !!q}>
                <p className="text-xs text-base-content/60 flex items-center gap-1"><Lock size={12} />Ces clients ne sont jamais modifiés par le deployer : aucune action n'est proposée.</p>
                <div className={GRILLE}>{systeme.map(carte)}</div>
              </Section>
            )}
          </div>
        ))}
    </section>
  );
}

const CLE_REALM = "deployer-keycloak-realm";
const memo = { lire: () => { try { return localStorage.getItem(CLE_REALM) ?? ""; } catch { return ""; } }, ecrire: (n: string) => { try { localStorage.setItem(CLE_REALM, n); } catch { /* stockage indisponible : sans importance */ } } };

/** Deux niveaux : /keycloak (choix du realm, grandes cartes) puis /keycloak/:realm (clients de ce realm). Le realm est dans l'URL (lien partageable, retour du navigateur) et mémorisé. */
export default function Keycloak() {
  const { realm: realmUrl } = useParams();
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
  const declarations = useAsync(() => keycloakApi.liens().then((x) => x.declarations).catch(() => []), []);
  const geree = (re: string, id: string) => (declarations.data ?? []).some((d) => d.realm === re && d.client_id === id && d.mode === "gere");
  const ouvrir = (n: string) => { setRequete(""); setFiltre("tout"); if (n) memo.ecrire(n); nav(n ? `/keycloak/${encodeURIComponent(n)}` : "/keycloak"); };
  const lire = async () => {
    setLecture(true); setErreur(undefined);
    try { await keycloakApi.lire(); await inv.reload(); await statut.reload(); }
    catch (e) { setErreur((e as Error).message); }
    finally { setLecture(false); }
  };
  if (statut.error instanceof ApiError && statut.error.status === 404) return <EtatVide icone={KeyRound} titre="Gestion Keycloak non montée" texte="La gestion des clients Keycloak n'est pas montée sur ce service." />;
  if (statut.error) return <div role="alert" className="alert alert-error">{statut.error.message}</div>;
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
  const barre = brouillon.data && <ValidationBrouillon titre="Liens Keycloak" suivi={brouillon.data.suivi} canEdit={peutLier}
    elements={brouillon.data.fichiers.map((f) => ({ id: f.fichier, titre: f.fichier, detail: f.liens.join(", ") }))}
    retirer={async (id) => { await keycloakApi.retirerBrouillon(id); await brouillon.reload(); }} creer={keycloakApi.proposerPr} apresCreation={() => brouillon.reload()} />;
  if (planOuvert) return <KeycloakPlanWizard mode={s.mode} peut={peutLier && s.mode !== "off"} onFermer={() => setPlanOuvert(false)} onFait={() => void lire()} />;
  if (admin) return <KeycloakAdmin cible={admin} onFermer={() => setAdmin(null)} onFait={() => void lire()} />;
  if (lier && inventaire) return <><KeycloakLier inventaire={inventaire} ressources={ressources} realm={realm || undefined} initial={lier === "choix" ? undefined : lier} peutLier={peutLier} mode={s.mode} onFermer={() => setLier(null)} onAjoute={() => void brouillon.reload()} />{barre}</>;
  const precedent = memo.lire();
  return (
    <div className="space-y-5">
      <header className="flex flex-wrap items-center gap-4">
        <div className="grid place-items-center size-12 rounded-2xl bg-base-100 ring-1 ring-base-300 shadow-sm" aria-hidden><NodeIcon name="keycloak" kind="stack" size={30} /></div>
        <div className="min-w-0">
          <nav aria-label="Fil d'Ariane" className="text-sm breadcrumbs py-0"><ul>
            <li>{realm ? <Link to="/keycloak" data-testid="retour-realms">Keycloak</Link> : <span>Keycloak</span>}</li>
            <li>{realm ? <span aria-current="page" className="font-medium">{realm}</span> : <span>Choisir un realm</span>}</li>
          </ul></nav>
          <h1 className="text-2xl font-semibold leading-tight">{realm || "Realms"}</h1>
          <p className="text-base-content/70 text-sm">{realm ? "Clients de ce realm. Lecture seule : rien n'est écrit dans Keycloak depuis cette page." : "Choisis un realm pour voir ses clients. Lecture seule."}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2 ml-auto">
          <span className={`badge badge-sm ${s.mode === "off" ? "badge-ghost" : s.mode === "lecture" ? "badge-info badge-soft" : "badge-warning badge-soft"}`} data-testid="mode">mode {s.mode}</span>
          <span className="badge badge-sm badge-ghost gap-1" data-testid="role-keycloak"><ShieldCheck size={12} />droit Keycloak : {s.role_keycloak}</span>
          {inventaire && <span className="text-xs text-base-content/60" data-testid="lu-a">lu le {fmtDate(inventaire.lu_a)}</span>}
          {inventaire && peutLier && (!realm || courant) && <button className="btn btn-soft btn-sm" onClick={() => setLier("choix")} data-testid="ouvrir-assistant"><Link2 size={14} /> Lier un client</button>}
          <button className="btn btn-primary btn-sm" onClick={() => void lire()} disabled={lecture || s.mode === "off"} data-testid="lire">
            {lecture ? <span className="loading loading-spinner loading-xs" /> : <RefreshCw size={14} />} Actualiser
          </button>
        </div>
      </header>
      {s.mode === "off" && <div className="alert text-sm" data-testid="mode-off">La fonctionnalité est désactivée (<code>DEPLOYER_KEYCLOAK_MODE=off</code>) : aucun appel n'est fait à Keycloak.</div>}
      {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="erreur-lecture">{erreur}</div>}
      {inventaire?.problemes.map((p) => <div key={p} className="alert alert-warning text-sm" data-testid="probleme"><TriangleAlert size={15} />{p}</div>)}
      {!inventaire ? (
        s.mode !== "off" && (lecture || inv.loading
          ? <SqueletteCartes n={3} />
          : <div data-testid="pas-d-inventaire"><EtatVide icone={KeyRound} titre="Aucune lecture depuis le démarrage" texte="« Actualiser » relève les clients de chaque realm couvert, sans rien modifier." /></div>)
      ) : realms.length === 0 ? (
        <EtatVide icone={Boxes} titre="Aucun realm couvert" texte={<>Voir le fichier central <code>keycloak.yaml</code> du dépôt.</>} />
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
          <Realm key={courant.realm} r={courant} filtre={filtre} requete={requete} peutLier={peutLier} onLier={setLier} mode={s.mode} estAdmin={s.role_keycloak === "admin"} geree={geree} onAdmin={setAdmin} />
        </>
      )}
      {barre}
    </div>
  );
}
