// Page Keycloak (étapes 1 et 2) : clients de chaque realm couvert, présentés en cartes (jamais en tableau), classés
// À examiner / Non liés / Gérés / Système. Lecture seule côté Keycloak : « Lire Keycloak » lance la tâche `keycloak-lecture`,
// « Lier » la tâche `keycloak-lien` (base du deployer seulement). Les cartes Système n'ont aucune action.
// Aucun secret n'existe dans les données reçues.
import { Boxes, CircleCheck, CircleX, KeyRound, Link2, Lock, RefreshCw, Search, ShieldAlert, ShieldCheck, TriangleAlert, Unlink, X } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { api, ApiError } from "../api";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import { NodeIcon } from "../diagram/icons";
import { keycloakApi, type InventaireRealm, type LigneClient, type StatutKeycloak } from "../keycloakApi";
import { CarteClient, EtatVide, SqueletteCartes, type Famille } from "./KeycloakCartes";
import KeycloakLier, { type CibleLien } from "./KeycloakLier";

type Filtre = "tout" | "geres" | "non_lies" | "a_examiner" | "systeme";

const famille = (l: LigneClient): Famille => l.classe.classe;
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

function Realm({ r, filtre, requete, peutLier, onLier }: { r: InventaireRealm; filtre: Filtre; requete: string; peutLier: boolean; onLier: (c: CibleLien) => void }) {
  const q = requete.trim().toLowerCase();
  const visibles = r.clients.filter((l) => !q || [l.client.client_id, l.client.nom ?? "", l.ressource ?? "", l.classe.classe === "gere" ? (l.classe.ressource ?? "") : ""].some((s) => s.toLowerCase().includes(q)));
  const de = (f: Famille) => visibles.filter((l) => famille(l) === f);
  const tous = (f: Famille) => r.clients.filter((l) => famille(l) === f).length;
  const geres = de("gere"), nonLies = de("non_lie"), examiner = de("a_examiner"), systeme = de("systeme");
  const montre = (f: Filtre) => filtre === "tout" || filtre === f;
  const parRessource = new Map<string, LigneClient[]>();
  for (const l of geres) { const k = l.ressource ?? (l.classe.classe === "gere" ? l.classe.ressource : null) ?? "sans ressource"; parRessource.set(k, [...(parRessource.get(k) ?? []), l]); }
  const carte = (l: LigneClient) => <CarteClient key={l.client.uuid} l={l} famille={famille(l)} peutLier={peutLier} onLier={() => onLier({ realm: r.realm, client_id: l.client.client_id })} />;
  const rien = !r.erreur && [montre("a_examiner") && examiner.length, montre("non_lies") && nonLies.length, montre("geres") && geres.length, montre("systeme") && systeme.length].every((n) => !n);
  const aide = r.erreur ? indice(r.erreur) : null;
  return (
    <section className="space-y-4" data-testid={`realm-${r.realm}`}>
      <header className="rounded-box border border-base-300 bg-gradient-to-br from-base-100 to-base-200/60 p-4">
        <div className="flex flex-wrap items-center gap-3">
          <div className="grid place-items-center size-11 rounded-xl bg-primary/10 text-primary ring-1 ring-primary/20" aria-hidden><KeyRound size={22} /></div>
          <div className="min-w-0">
            <h2 className="text-lg font-semibold leading-tight truncate">{r.realm}</h2>
            <p className="text-xs text-base-content/60">{r.clients.length} client{r.clients.length > 1 ? "s" : ""} · realm couvert</p>
          </div>
          <div className="flex flex-wrap items-center gap-2 ml-auto">
            <Compteur icone={ShieldCheck} n={tous("gere")} label="gérés" ton="text-success" />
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
              <Section id="onglet-geres" icone={ShieldCheck} titre="Gérés par le deployer" n={geres.length} ton="text-success">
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

export default function Keycloak() {
  const statut = useAsync<StatutKeycloak>(keycloakApi.statut, []);
  const inv = useAsync(keycloakApi.inventaire, []);
  // Le catalogue sert à choisir la ressource d'un lien ; sans lui, la saisie reste libre (le serveur valide).
  const diagram = useAsync(() => api.diagram().catch(() => null), []);
  const ressources = useMemo(() => Object.keys(diagram.data?.catalog.nodes ?? {}).sort(), [diagram.data]);
  const [lecture, setLecture] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const [filtre, setFiltre] = useState<Filtre>("tout");
  const [requete, setRequete] = useState("");
  const [realm, setRealm] = useState<string>("");
  const [lier, setLier] = useState<CibleLien | "choix" | null>(null);
  const lire = async () => {
    setLecture(true); setErreur(undefined);
    try { await keycloakApi.lire(); await inv.reload(); await statut.reload(); }
    catch (e) { setErreur((e as Error).message); }
    finally { setLecture(false); }
  };
  if (statut.error instanceof ApiError && statut.error.status === 404) return <EtatVide icone={KeyRound} titre="Gestion Keycloak non montée" texte="La gestion des clients Keycloak n'est pas montée sur ce service." />;
  if (statut.error) return <div role="alert" className="alert alert-error">{statut.error.message}</div>;
  if (!statut.data) return <div className="space-y-5"><div className="skeleton h-16 w-full" /><SqueletteCartes /></div>;
  const s = statut.data;
  const peutLier = s.role_keycloak === "operateur" || s.role_keycloak === "admin";
  const inventaire = inv.data;
  const realms = inventaire?.realms ?? [];
  const compte = (f: Famille) => realms.filter((r) => !realm || r.realm === realm).reduce((n, r) => n + r.clients.filter((l) => famille(l) === f).length, 0);
  const filtres: [Filtre, string, typeof Boxes, number | null][] = [
    ["tout", "Tous", Boxes, null], ["a_examiner", "À examiner", ShieldAlert, compte("a_examiner")], ["non_lies", "Non liés", Unlink, compte("non_lie")],
    ["geres", "Gérés", ShieldCheck, compte("gere")], ["systeme", "Système", Lock, compte("systeme")],
  ];
  if (lier && inventaire) return <KeycloakLier inventaire={inventaire} ressources={ressources} initial={lier === "choix" ? undefined : lier} peutLier={peutLier} mode={s.mode} onFermer={() => setLier(null)} onTermine={() => { void inv.reload(); void statut.reload(); }} />;
  return (
    <div className="space-y-5">
      <header className="flex flex-wrap items-center gap-4">
        <div className="grid place-items-center size-12 rounded-2xl bg-base-100 ring-1 ring-base-300 shadow-sm" aria-hidden><NodeIcon name="keycloak" kind="stack" size={30} /></div>
        <div className="min-w-0">
          <h1 className="text-2xl font-semibold leading-tight">Keycloak</h1>
          <p className="text-base-content/70 text-sm">Clients de chaque realm couvert. Lecture seule : rien n'est écrit dans Keycloak depuis cette page.</p>
        </div>
        <div className="flex flex-wrap items-center gap-2 ml-auto">
          <span className={`badge badge-sm ${s.mode === "off" ? "badge-ghost" : s.mode === "lecture" ? "badge-info badge-soft" : "badge-warning badge-soft"}`} data-testid="mode">mode {s.mode}</span>
          <span className="badge badge-sm badge-ghost gap-1" data-testid="role-keycloak"><ShieldCheck size={12} />droit Keycloak : {s.role_keycloak}</span>
          {inventaire && <span className="text-xs text-base-content/60" data-testid="lu-a">lu le {fmtDate(inventaire.lu_a)}</span>}
          {inventaire && peutLier && <button className="btn btn-soft btn-sm" onClick={() => setLier("choix")} data-testid="ouvrir-assistant"><Link2 size={14} /> Lier un client</button>}
          <button className="btn btn-primary btn-sm" onClick={() => void lire()} disabled={lecture || s.mode === "off"} data-testid="lire">
            {lecture ? <span className="loading loading-spinner loading-xs" /> : <RefreshCw size={14} />} Lire Keycloak
          </button>
        </div>
      </header>
      {s.mode === "off" && <div className="alert text-sm" data-testid="mode-off">La fonctionnalité est désactivée (<code>DEPLOYER_KEYCLOAK_MODE=off</code>) : aucun appel n'est fait à Keycloak.</div>}
      {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="erreur-lecture">{erreur}</div>}
      {inventaire?.problemes.map((p) => <div key={p} className="alert alert-warning text-sm" data-testid="probleme"><TriangleAlert size={15} />{p}</div>)}
      {!inventaire ? (
        s.mode !== "off" && (lecture || inv.loading
          ? <SqueletteCartes />
          : <div data-testid="pas-d-inventaire"><EtatVide icone={KeyRound} titre="Aucune lecture depuis le démarrage" texte="« Lire Keycloak » relève les clients de chaque realm couvert, sans rien modifier." /></div>)
      ) : realms.length === 0 ? (
        <EtatVide icone={Boxes} titre="Aucun realm couvert" texte={<>Voir le fichier central <code>keycloak.yaml</code> du dépôt.</>} />
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-3" role="search">
            <label className="input input-sm input-bordered flex items-center gap-2 w-full sm:w-72">
              <Search size={14} className="text-base-content/50" />
              <input type="search" className="grow" placeholder="Rechercher un client ou une ressource" value={requete} onChange={(e) => setRequete(e.target.value)} aria-label="Rechercher un client" data-testid="recherche" />
              {requete && <button type="button" className="btn btn-ghost btn-xs btn-circle" onClick={() => setRequete("")} aria-label="Effacer la recherche"><X size={12} /></button>}
            </label>
            {realms.length > 1 && (
              <div className="flex flex-wrap gap-1.5" role="group" aria-label="Filtrer par realm">
                {["", ...realms.map((r) => r.realm)].map((n) => (
                  <button key={n || "tous"} type="button" className={`btn btn-xs rounded-full ${realm === n ? "btn-primary" : "btn-ghost border border-base-300"}`} aria-pressed={realm === n} onClick={() => setRealm(n)} data-testid={`filtre-realm-${n || "tous"}`}>{n || "Tous les realms"}</button>
                ))}
              </div>
            )}
            <div className="flex flex-wrap gap-1.5 sm:ml-auto" role="group" aria-label="Filtrer par état">
              {filtres.map(([id, label, Icone, n]) => (
                <button key={id} type="button" className={`btn btn-xs rounded-full gap-1 ${filtre === id ? "btn-neutral" : "btn-ghost border border-base-300"}`} aria-pressed={filtre === id} onClick={() => setFiltre(id)} data-testid={`onglet-${id}`}>
                  <Icone size={12} />{label}{n !== null && <span className="opacity-60">{n}</span>}
                </button>
              ))}
            </div>
          </div>
          <div className="space-y-8">
            {realms.filter((r) => !realm || r.realm === realm).map((r) => <Realm key={r.realm} r={r} filtre={filtre} requete={requete} peutLier={peutLier} onLier={setLier} />)}
          </div>
        </>
      )}
    </div>
  );
}
