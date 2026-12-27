// Cartes de la page Keycloak : un client = une carte (icône de la ressource liée, nom, pastilles, redirections dépliables).
// Aucune table. Les cartes « Système » n'ont aucune action ; « Non lié » propose Lier ; Adopter / Supprimer sont réservés à l'administrateur en mode écriture (la raison exacte s'affiche sous le bouton quand il est inactif).
import { AppWindow, Bot, Check, Copy, Globe, KeyRound, Link2, Lock, Network, ServerCog, ShieldAlert, Trash2 , UserCheck } from "lucide-react";
import { createContext, useContext, useState } from "react";
import { Link } from "react-router-dom";
import { Loader2 } from "lucide-react";
import StackIcon from "../components/StackIcon";
import { logoFor } from "../diagram/logos";
import { RAISONS_SYSTEME, type LigneClient, type LigneVariable } from "../keycloakApi";

export type Famille = "gere" | "non_lie" | "a_examiner" | "systeme";

const ACCENT: Record<Famille, string> = {
  gere: "border-l-success", non_lie: "border-l-info", a_examiner: "border-l-warning", systeme: "border-l-base-300",
};

export const typeClient = (l: LigneClient) => (l.client.bearer_only ? "bearer-only" : l.client.public ? "public" : "confidentiel");

/** Nom d'hôte d'une URL de redirection (le reste est dans le détail dépliable). */
export const hote = (u: string) => { try { return new URL(u.replace("*", "x")).host; } catch { return u; } };

/** Logo connu pour ce client (ressource liée, client_id, ou premier mot du client_id), sinon icône lucide selon le type. */
export function IconeClient({ l, taille = 22 }: { l: LigneClient; taille?: number }) {
  const ressource = l.ressource ?? (l.classe.classe === "gere" ? l.classe.ressource : null);
  if (ressource) return <StackIcon stack={ressource} server={ressource.split("/")[0]} size={taille} />;
  const id = l.client.client_id.toLowerCase();
  const hit = [id, ...id.split(/[-_.]/)].find((c) => c.length > 2 && logoFor(c));
  if (hit) return <img src={logoFor(hit)} alt="" width={taille} height={taille} className="object-contain" draggable={false} />;
  if (l.client.bearer_only) return <ServerCog size={taille} className="text-base-content/60" />;
  if (l.client.public) return <Globe size={taille} className="text-info" />;
  return <KeyRound size={taille} className="text-primary" />;
}

export function Pastille({ children, ton = "ghost", titre, teinte }: { children: React.ReactNode; ton?: "ghost" | "ok" | "info" | "warn"; titre?: string; teinte?: "primary" | "info" | "secondary" | "neutre" }) {
  const t = { ghost: "badge-ghost", ok: "badge-success badge-soft", info: "badge-info badge-soft", warn: "badge-warning badge-soft" }[ton];
  if (teinte) return <span className="badge badge-sm gap-1 keycloak-pastille" data-ton={teinte} title={titre}>{children}</span>;
  return <span className={`badge badge-sm gap-1 ${t}`} title={titre}>{children}</span>;
}

export function Redirections({ urls, tout = false }: { urls: string[]; tout?: boolean }) {
  const [copie, setCopie] = useState<string>();
  if (urls.length === 0) return null;
  const visibles = tout ? urls : urls.slice(0, 3), reste = tout ? [] : urls.slice(3);
  const copier = (u: string) => void navigator.clipboard?.writeText(u).then(() => { setCopie(u); setTimeout(() => setCopie(undefined), 1500); });
  return (
    <ul className="flex flex-wrap gap-1.5" aria-label="Redirections" data-testid="redirections">
      {visibles.map((u) => (
        <li key={u} className="keycloak-url" title={u}>
          <Globe size={11} className="text-base-content/60 shrink-0" /><span className={`${tout ? "break-all" : "truncate max-w-48"} font-mono`}>{tout ? u : hote(u)}</span>
          <button type="button" className="btn btn-ghost btn-xs btn-circle size-5 min-h-0" aria-label={`Copier ${u}`} onClick={() => copier(u)}>{copie === u ? <Check size={11} /> : <Copy size={11} />}</button>
        </li>
      ))}
      {reste.length > 0 && <li className="keycloak-url pr-2" title={reste.join("\n")}>+{reste.length} autres</li>}
    </ul>
  );
}

export const LIBELLES_VARIABLE: Record<LigneVariable["etat"], string> = { ok: "identique", divergent: "différente", absent: "absente de Coolify", illisible: "présente, valeur masquée", non_verifiable: "présente, non vérifiable" };

export interface ActionAdminCarte { action: "adopter" | "supprimer"; actif: boolean; explication: string; onClick: () => void }

/** Pastilles, redirections, variables injectées, raison et action d'administration d'un client (partagé par la carte client et la carte ressource). */
/** Résumé d'une ligne de variables en une pastille (« 2 variables ok », « 1 à reprendre »…). Le détail est dans le panneau. */
/** Où en est la lecture des variables injectées (Coolify, parfois lente) : jamais « absente » avant la fin de la première lecture. */
export type EtatVariables = "chargement" | "rafraichissement" | "erreur" | "pret";
export const EtatVariablesCtx = createContext<EtatVariables>("pret");

export function ResumeVariables({ variables, id, concerne = true }: { variables: LigneVariable[]; id: string; concerne?: boolean }) {
  const etat = useContext(EtatVariablesCtx);
  if (etat === "chargement" && concerne) return <div data-testid={`variables-${id}`} aria-busy="true" aria-live="polite" className="keycloak-attente"><Loader2 size={12} className="animate-spin" aria-hidden />Vérification des variables…</div>;
  if (etat === "erreur" && variables.length === 0) return concerne ? <div data-testid={`variables-${id}`}><Pastille ton="info" titre="La vérification a échoué : voir le bandeau du realm"><KeyRound size={11} />variables non vérifiées</Pastille></div> : null;
  if (variables.length === 0) return null;
  const mauvais = variables.filter((v) => v.etat === "absent" || v.etat === "divergent").length;
  const flous = variables.filter((v) => v.etat === "illisible" || v.etat === "non_verifiable").length;
  const n = variables.length, mot = `variable${n > 1 ? "s" : ""}`;
  const [ton, texte] = mauvais ? ["warn", `${mauvais} à reprendre sur ${n} ${mot}`] as const : flous ? ["info", `${n} ${mot} · ${flous} non vérifiée${flous > 1 ? "s" : ""}`] as const : ["ok", `${n} ${mot} ok`] as const;
  return <div data-testid={`variables-${id}`} className="flex items-center gap-1.5"><Pastille ton={ton} titre="Détail dans le panneau du client"><KeyRound size={11} />{texte}</Pastille>{etat === "rafraichissement" && <Loader2 size={12} className="animate-spin text-base-content/60" aria-label="Revérification en cours" />}</div>;
}

export function PastillesClient({ l }: { l: LigneClient }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      <Pastille teinte={l.client.bearer_only ? "neutre" : l.client.public ? "info" : "primary"} titre="Type de client">{l.client.bearer_only ? <ServerCog size={11} /> : l.client.public ? <Globe size={11} /> : <KeyRound size={11} />}{typeClient(l)}</Pastille>
      <Pastille ton={l.client.actif ? "ok" : "ghost"}><span className={`size-1.5 rounded-full ${l.client.actif ? "bg-success" : "bg-base-content/40"}`} />{l.client.actif ? "actif" : "désactivé"}</Pastille>
      {l.classe.classe === "non_lie" && l.ressource && <Pastille ton="ok" titre="Déclaré mode: observe dans un keycloak.yaml du dépôt : lié, jamais modifié par le deployer"><Link2 size={11} />lié · observé</Pastille>}
      {l.client.compte_de_service && <Pastille teinte="secondary" titre="Compte de service activé"><Bot size={11} />service</Pastille>}
    </div>
  );
}

export function BoutonAdmin({ l, admin }: { l: LigneClient; admin: ActionAdminCarte }) {
  return (
    <span className="inline-flex flex-col items-end gap-1">
      <button className={`btn btn-sm ${admin.action === "supprimer" ? "btn-error btn-soft" : "btn-primary btn-soft"}`} disabled={!admin.actif} onClick={admin.onClick} title={admin.actif ? undefined : admin.explication} data-testid={`${admin.action}-${l.client.client_id}`}>
        {admin.action === "supprimer" ? <Trash2 size={14} /> : <UserCheck size={14} />}{admin.action === "supprimer" ? "Supprimer" : "Adopter"}
      </button>
      {!admin.actif && <span className="text-xs text-base-content/70" data-testid={`raison-${admin.action}-${l.client.client_id}`}>{admin.explication}</span>}
    </span>
  );
}

/** Carte SYNTHÉTIQUE : pastilles, résumé des variables, raison courte, action admin. Redirections, rôles, détail : dans le panneau (clic sur la carte). */
export function DetailsClient({ l, famille, variables, admin, raison }: { l: LigneClient; famille: Famille; variables: LigneVariable[]; admin?: ActionAdminCarte; raison: string | null }) {
  if (famille === "systeme") {
    return raison ? <p className="text-xs flex items-start gap-1.5 text-base-content/60" data-testid="raison"><Lock size={12} className="mt-0.5 shrink-0" /><span>{raison}</span></p> : null;
  }
  return (
    <>
      <PastillesClient l={l} />
      <ResumeVariables variables={variables} id={l.client.client_id} concerne={!!(l.ressource || (l.classe.classe === "gere" && l.classe.ressource))} />
      {raison && <p className={`text-xs flex items-start gap-1.5 ${famille === "a_examiner" ? "text-ambre" : "text-base-content/60"}`}>{famille === "a_examiner" ? <ShieldAlert size={13} className="mt-0.5 shrink-0" /> : <Lock size={12} className="mt-0.5 shrink-0" />}<span data-testid="raison">{raison}</span></p>}
      {/* La suppression n'a lieu que dans le panneau (pied de page, à côté de Lier) ; seule l'adoption reste sur la carte. */}
      {admin?.action === "adopter" && <div className="flex justify-end pt-2 border-t border-base-300/70 relative z-10"><BoutonAdmin l={l} admin={admin} /></div>}
    </>
  );
}

/** Titre de carte : le bouton couvre toute la carte (lien étendu) ; les actions de la carte restent au-dessus (relative z-10). */
function OuvrirPanneau({ nom, id, onOuvrir }: { nom: string; id: string; onOuvrir?: (id: string) => void }) {
  if (!onOuvrir) return <>{nom}</>;
  return <button type="button" className="text-left font-semibold leading-tight truncate max-w-full after:absolute after:inset-0 after:content-[''] after:rounded-[inherit] focus-visible:outline-none" aria-haspopup="dialog" onClick={() => onOuvrir(id)} data-testid={`ouvrir-${id}`}>{nom}</button>;
}

export function CarteClient({ l, famille, peutLier, onLier, variables = [], admin, onOuvrir }: {
  l: LigneClient; famille: Famille; peutLier: boolean; onLier: () => void; variables?: LigneVariable[]; admin?: ActionAdminCarte; onOuvrir?: (clientId: string) => void;
}) {
  const sys = famille === "systeme";
  const raison = l.classe.classe === "systeme" ? (RAISONS_SYSTEME[l.classe.raison] ?? l.classe.raison) : l.classe.classe === "a_examiner" ? l.classe.raison : null;
  const ressource = l.ressource ?? (l.classe.classe === "gere" ? l.classe.ressource : null);
  return (
    <article className={`group card relative bg-base-100 border border-base-300 border-l-4 ${ACCENT[famille]} transition-shadow hover:shadow-md ${onOuvrir ? "keycloak-cliquable hover:border-primary/40 focus-within:ring-2 ring-primary" : ""} ${sys ? "opacity-80" : ""}`}
      data-testid={sys ? `systeme-${l.client.client_id}` : `ligne-${l.client.client_id}`} data-famille={famille}>
      <div className="card-body p-4 gap-2.5">
        <div className="flex items-start gap-3">
          <div className="grid place-items-center size-11 shrink-0 rounded-xl bg-base-200 ring-1 ring-base-300" aria-hidden><IconeClient l={l} /></div>
          <div className="min-w-0 flex-1">
            <h4 className="font-semibold leading-tight truncate" title={l.client.client_id}><OuvrirPanneau nom={sys ? l.client.client_id : (l.client.nom || l.client.client_id)} id={l.client.client_id} onOuvrir={onOuvrir} /></h4>
            <div className="font-mono text-xs text-base-content/60 truncate" title={l.client.client_id}>{sys ? `${l.client.client_id} · ${l.client.realm}` : l.client.client_id}</div>
          </div>
          {sys && <Lock size={15} className="text-base-content/50 mt-1 shrink-0" aria-label="Protégé : lecture seule" />}
        </div>
        <DetailsClient l={l} famille={famille} variables={variables} admin={admin} raison={raison} />
        {(ressource || famille === "non_lie") && (
          <div className="flex items-center justify-between gap-2 pt-2 border-t border-base-300/70 min-h-9 relative z-10">
            {ressource
              ? <Link className="inline-flex items-center gap-1.5 text-xs link link-hover min-w-0" to={`/diagramme?focus=${encodeURIComponent(ressource)}`} data-testid="ressource-liee">
                  <StackIcon stack={ressource} server={ressource.split("/")[0]} size={14} /><span className="font-mono truncate">{ressource}</span><Network size={11} className="text-base-content/40 shrink-0" />
                </Link>
              : <span className="text-xs text-base-content/50" data-testid="ressource-liee">Aucune ressource liée</span>}
            {famille === "non_lie" && (
              <div className="flex items-center gap-1.5 shrink-0">
                {peutLier
                  ? <button className="btn btn-sm btn-primary btn-soft" onClick={onLier} data-testid={`lier-${l.client.client_id}`}><Link2 size={14} /> Lier</button>
                  : <span className="tooltip tooltip-left" data-tip="Droit opérateur Keycloak requis"><button className="btn btn-sm btn-soft" disabled><Link2 size={14} /> Lier</button></span>}
              </div>
            )}
          </div>
        )}
      </div>
    </article>
  );
}

export const raisonDe = (l: LigneClient) => (l.classe.classe === "systeme" ? (RAISONS_SYSTEME[l.classe.raison] ?? l.classe.raison) : l.classe.classe === "a_examiner" ? l.classe.raison : null);

export interface ClientDeRessource { l: LigneClient; famille: Famille; variables: LigneVariable[]; admin?: ActionAdminCarte }

/** Une carte par ressource : son (ses) client(s) directement dedans. Un seul client : carte compacte sans bloc imbriqué ; plusieurs : sous-blocs légers. */
export function CarteRessource({ ressource, clients, onOuvrir }: { ressource: string; clients: ClientDeRessource[]; onOuvrir?: (clientId: string) => void }) {
  const [serveur, ...reste] = ressource.split("/");
  const multiple = clients.length > 1;
  const alerte = clients.some((c) => c.famille === "a_examiner" || c.variables.some((v) => v.etat === "absent" || v.etat === "divergent"));
  const accent = clients.some((c) => c.famille === "a_examiner") ? "border-l-warning" : "border-l-success";
  const titre = `res-${ressource.replace(/\W/g, "-")}`;
  return (
    <article className={`card relative keycloak-entree keycloak-carte bg-base-100 ${onOuvrir && !multiple ? "keycloak-cliquable" : ""} border border-base-300 border-l-4 ${accent} transition-all hover:shadow-lg hover:-translate-y-0.5`} aria-labelledby={titre} data-testid={`ressource-${ressource}`}>
      <div className="card-body p-4 gap-2.5">
        <div className="flex items-center gap-3">
          <div className="grid place-items-center size-12 shrink-0 rounded-2xl bg-base-200 ring-1 ring-base-300 shadow-sm" aria-hidden><StackIcon stack={ressource} server={serveur} size={26} /></div>
          <div className="min-w-0 flex-1">
            <h4 id={titre} className="font-semibold leading-tight truncate">{reste.join("/") || ressource}</h4>
            <div className="text-xs text-base-content/60 truncate"><span className="font-mono">{serveur}</span>{multiple && <> · {clients.length} clients</>}</div>
          </div>
          {alerte && <ShieldAlert size={15} className="text-ambre shrink-0" aria-label="Demande attention" />}
          <Link className="btn btn-ghost btn-xs btn-square relative z-10" to={`/diagramme?focus=${encodeURIComponent(ressource)}`} aria-label={`Voir ${ressource} dans le diagramme`} data-testid="ressource-liee"><Network size={14} /></Link>
        </div>
        <div className={multiple ? "space-y-2" : "space-y-2.5"}>
          {clients.map(({ l, famille, variables, admin }) => (
            <div key={l.client.uuid} className={multiple ? "relative keycloak-cliquable rounded-box bg-base-200/40 ring-1 ring-base-300/60 p-2.5 space-y-2.5" : "space-y-2.5"} data-testid={`ligne-${l.client.client_id}`} data-famille={famille}>
              <div className="min-w-0">
                <div className="flex items-center gap-1.5"><KeyRound size={13} className="text-base-content/50 shrink-0" aria-hidden /><span className="font-medium text-sm truncate" title={l.client.nom ?? l.client.client_id}><OuvrirPanneau nom={l.client.nom || l.client.client_id} id={l.client.client_id} onOuvrir={onOuvrir} /></span></div>
                <div className="font-mono text-xs text-base-content/60 truncate pl-5" title={l.client.client_id}>{l.client.client_id}</div>
              </div>
              <DetailsClient l={l} famille={famille} variables={variables} admin={admin} raison={raisonDe(l)} />
            </div>
          ))}
        </div>
      </div>
    </article>
  );
}

export function SqueletteCartes({ n = 6 }: { n?: number }) {
  return <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3" aria-busy="true" aria-label="Chargement">{Array.from({ length: n }, (_, i) => (
    <div key={i} className="card bg-base-100 border border-base-300 border-l-4 border-l-base-300"><div className="card-body p-4 gap-3">
      <div className="flex gap-3"><div className="skeleton size-11 rounded-xl" /><div className="flex-1 space-y-2"><div className="skeleton h-4 w-2/3" /><div className="skeleton h-3 w-1/2" /></div></div>
      <div className="flex gap-1.5"><div className="skeleton h-5 w-16" /><div className="skeleton h-5 w-12" /><div className="skeleton h-5 w-14" /></div>
    </div></div>
  ))}</div>;
}

export function EtatVide({ icone: Icone, titre, texte, action }: { icone: typeof AppWindow; titre: string; texte: React.ReactNode; action?: React.ReactNode }) {
  return (
    <div className="keycloak-vide keycloak-entree px-6 py-12 text-center" data-testid="etat-vide">
      <div className="mx-auto grid place-items-center size-16 rounded-full keycloak-vide-icone" aria-hidden><Icone size={28} /></div>
      <p className="mt-4 text-lg font-semibold">{titre}</p>
      <p className="mt-1 text-sm text-base-content/70 max-w-md mx-auto">{texte}</p>
      {action && <div className="mt-4 flex justify-center">{action}</div>}
    </div>
  );
}
