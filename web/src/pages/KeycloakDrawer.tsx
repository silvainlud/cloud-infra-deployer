// Panneau latéral (drawer) de consultation d'un client : fiche complète, état détaillé des variables, classification, actions.
// <dialog> natif (focus piégé et rendu au déclencheur, Échap, aria-modal) ; clic hors panneau ou bouton pour fermer. Ce n'est PAS un wizard :
// les assistants restent des pages pleines. L'inventaire ne lit pas rôles ni mappers : ils sont dans l'assistant « Lier » (lecture complète).
import { Loader2, Fingerprint, Globe, KeyRound, Link2, Network, RefreshCcw, Settings2, ShieldAlert, ShieldCheck, Lock, Users, X, type LucideIcon } from "lucide-react";
import { useContext, useEffect, useRef } from "react";
import { useAsync } from "../hooks";
import { keycloakApi } from "../keycloakApi";
import FicheEntree from "./KeycloakFiche";
import { entreesAjoutees } from "./KeycloakValidation";
import { Link } from "react-router-dom";
import StackIcon from "../components/StackIcon";
import type { LigneClient, LigneVariable } from "../keycloakApi";
import { EtatVariablesCtx, BoutonAdmin, IconeClient, LIBELLES_VARIABLE, PastillesClient, Pastille, Redirections, raisonDe, type ActionAdminCarte, type Famille } from "./KeycloakCartes";

export interface ClientPanneau { l: LigneClient; famille: Famille; variables: LigneVariable[]; admin?: ActionAdminCarte; peutLier: boolean; onLier: () => void; onResync?: (portee: "client" | "ressource") => void; ressource?: string | null }

const FAMILLES: Record<Famille, { libelle: string; texte: string; Icone: LucideIcon }> = {
  gere: { libelle: "Géré", texte: "Déclaré dans un keycloak.yaml du dépôt.", Icone: ShieldCheck },
  non_lie: { libelle: "Non lié", texte: "Aucune déclaration dans le dépôt : lie-le à une ressource.", Icone: Link2 },
  a_examiner: { libelle: "À examiner", texte: "Situation ambiguë : aucune écriture tant qu'elle persiste.", Icone: ShieldAlert },
  systeme: { libelle: "Système", texte: "Jamais modifié par le deployer : lecture seule.", Icone: Lock },
};

function Bloc({ titre, Icone, ton = "neutre", children }: { titre: string; Icone: LucideIcon; ton?: string; children: React.ReactNode }) {
  return (
    <section className="keycloak-fiche-bloc" aria-label={titre}>
      <h4><span className="keycloak-pastille keycloak-fiche-icone" data-ton={ton} aria-hidden><Icone size={14} /></span>{titre}</h4>
      {children}
    </section>
  );
}
const Valeur = ({ k, v }: { k: string; v: string }) => <li className="keycloak-valeur"><span className="text-base-content/60">{k}</span><span className="font-mono">{v}</span></li>;

/** Rôles, mappers et configuration : lus à l'ouverture (lecture seule), squelette puis fiche ; erreur claire avec « Réessayer ». */
function FicheLue({ realm, clientId }: { realm: string; clientId: string }) {
  const f = useAsync(() => keycloakApi.ficheClient(realm, clientId), [realm, clientId]);
  if (f.loading && !f.data) return (
    <section className="keycloak-fiche-bloc" aria-busy="true" aria-live="polite" data-testid="fiche-chargement">
      <h4><span className="keycloak-pastille keycloak-fiche-icone" data-ton="neutre" aria-hidden><Users size={14} /></span>Lecture de la configuration…</h4>
      <div className="skeleton h-4 w-3/4" /><div className="skeleton h-4 w-1/2" /><div className="skeleton h-4 w-2/3" />
    </section>
  );
  if (f.error || !f.data) return (
    <section className="keycloak-fiche-bloc" role="alert" data-testid="fiche-erreur">
      <h4><span className="keycloak-pastille keycloak-fiche-icone" data-ton="neutre" aria-hidden><Users size={14} /></span>Configuration non lue</h4>
      <p className="text-xs text-base-content/70">{(f.error as Error | undefined)?.message ?? "Lecture impossible."}</p>
      <button type="button" className="btn btn-sm btn-soft self-start" onClick={() => void f.reload()}>Réessayer</button>
    </section>
  );
  const entree = entreesAjoutees(f.data.entree.split("\n").map((x) => `+${x}`).join("\n"))[0];
  return (
    <>
      {!f.data.lue && <p className="text-xs text-base-content/70 rounded-box border border-base-300 p-2" data-testid="fiche-non-lue">Configuration détaillée non lue{f.data.rapport[0] ? ` : ${f.data.rapport[0].detail}` : ""}. Seule l'identité est connue.</p>}
      {entree && f.data.lue && <FicheEntree e={entree} seulement={["roles", "mappers", "avance"]} />}
      {f.data.lue && f.data.rapport.some((r) => r.origine === "non_repris") && (
        <ul className="space-y-1" aria-label="Non repris">{f.data.rapport.filter((r) => r.origine === "non_repris").map((r, i) => <li key={i} className="keycloak-puce" style={{ ["--keycloak-puce" as string]: "color-mix(in oklab, var(--color-warning) 85%, var(--color-base-content))" }}><span className="font-mono text-base-content/70">{r.section}</span> {r.detail}</li>)}</ul>
      )}
    </>
  );
}

export default function DrawerClient({ item, onFermer }: { item: ClientPanneau; onFermer: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const { l, famille, variables, admin, peutLier, onLier, onResync } = item;
  const etatVars = useContext(EtatVariablesCtx);
  useEffect(() => { const d = ref.current; if (d && !d.open) d.showModal(); }, []);
  const ressource = l.ressource ?? (l.classe.classe === "gere" ? l.classe.ressource : null);
  const f = FAMILLES[famille], raison = raisonDe(l), titre = `drawer-${l.client.client_id}`;
  return (
    <dialog ref={ref} className="keycloak-drawer" aria-labelledby={titre} data-testid="drawer-client" onClose={onFermer}
      onClick={(e) => { if (e.target === ref.current) ref.current?.close(); }}>
      <div className="keycloak-drawer-panneau keycloak-page">
        <header className="keycloak-drawer-entete">
          <div className="grid place-items-center size-12 shrink-0 rounded-2xl bg-base-200 ring-1 ring-base-300" aria-hidden><IconeClient l={l} taille={26} /></div>
          <div className="min-w-0 flex-1">
            <h2 id={titre} className="text-lg font-bold leading-tight truncate">{famille === "systeme" ? l.client.client_id : (l.client.nom || l.client.client_id)}</h2>
            <p className="font-mono text-xs text-base-content/60 truncate">{l.client.client_id} · {l.client.realm}</p>
            {famille !== "systeme" && <div className="mt-1.5"><PastillesClient l={l} /></div>}
          </div>
          <button type="button" className="btn btn-ghost btn-sm btn-square" aria-label="Fermer le panneau" onClick={() => ref.current?.close()} data-testid="drawer-fermer"><X size={18} /></button>
        </header>
        <div className="keycloak-drawer-corps">
          <Bloc titre="Classification" Icone={f.Icone} ton={famille === "a_examiner" ? "secondary" : "info"}>
            <p className="text-sm"><strong>{f.libelle}</strong> · <span className="text-base-content/70">{f.texte}</span></p>
            {raison && <p className="text-xs text-base-content/70" data-testid="raison">{raison}</p>}
            {ressource
              ? <Link className="inline-flex items-center gap-1.5 text-xs link link-hover" to={`/diagramme?focus=${encodeURIComponent(ressource)}`}><StackIcon stack={ressource} server={ressource.split("/")[0]} size={14} /><span className="font-mono">{ressource}</span><Network size={11} /></Link>
              : <p className="text-xs text-base-content/60">Aucune ressource liée.</p>}
          </Bloc>
          <Bloc titre="Identité" Icone={Fingerprint} ton="primary">
            <ul className="flex flex-wrap gap-1.5"><Valeur k="client" v={l.client.client_id} /><Valeur k="realm" v={l.client.realm} />{famille !== "systeme" && l.client.nom && <Valeur k="nom" v={l.client.nom} />}{famille !== "systeme" && <Valeur k="uuid" v={l.client.uuid} />}</ul>
          </Bloc>
          {famille !== "systeme" && <>
            <Bloc titre="Accès et flux" Icone={KeyRound} ton="info">
              <ul className="flex flex-wrap gap-1.5"><Valeur k="protocole" v={l.client.protocole} /><Valeur k="type" v={l.client.bearer_only ? "bearer-only" : l.client.public ? "public" : "confidentiel"} /><Valeur k="état" v={l.client.actif ? "actif" : "désactivé"} /><Valeur k="compte de service" v={l.client.compte_de_service ? "oui" : "non"} /></ul>
            </Bloc>
            <Bloc titre={`Redirections (${l.client.redirections.length})`} Icone={Globe} ton="secondary">
              {l.client.redirections.length ? <Redirections urls={l.client.redirections} tout /> : <p className="text-xs text-base-content/60">Aucune URL de redirection.</p>}
            </Bloc>
            <FicheLue realm={l.client.realm} clientId={l.client.client_id} />
          </>}
          {etatVars === "chargement" && (l.ressource || (l.classe.classe === "gere" && l.classe.ressource)) && (
            <section className="keycloak-fiche-bloc" aria-busy="true" aria-live="polite" data-testid="variables-chargement">
              <h4><span className="keycloak-pastille keycloak-fiche-icone" data-ton="info" aria-hidden><Settings2 size={14} /></span>Variables injectées</h4>
              <p className="keycloak-attente"><Loader2 size={12} className="animate-spin" aria-hidden />Vérification des variables d'environnement dans Coolify…</p>
              <div className="skeleton h-4 w-2/3" /><div className="skeleton h-4 w-1/2" />
            </section>
          )}
          {etatVars === "erreur" && variables.length === 0 && <p className="text-xs text-base-content/70 rounded-box border border-base-300 p-2" role="status">Variables non vérifiées : la lecture a échoué (voir le bandeau du realm, « Revérifier »).</p>}
          {variables.length > 0 && (
            <Bloc titre={`Variables injectées (${variables.length})${etatVars === "rafraichissement" ? " · revérification…" : ""}`} Icone={Settings2} ton="info">
              <ul className="space-y-2" data-testid={`variables-motifs-${l.client.client_id}`}>
                {variables.map((v) => (
                  <li key={`${v.ressource}:${v.variable}`} className="space-y-0.5">
                    <Pastille ton={v.etat === "ok" ? "ok" : v.etat === "absent" || v.etat === "divergent" ? "warn" : "info"}><KeyRound size={11} /><span className="font-mono">{v.variable}</span> · {LIBELLES_VARIABLE[v.etat]}</Pastille>
                    <p className="text-xs text-base-content/70">{v.motif}</p>
                    <p className="text-xs text-base-content/60">{v.coolify ? <>Coolify « {v.coolify.nom} » ({v.coolify.type}, équipe {v.coolify.equipe}, <span className="font-mono">{v.coolify.uuid}</span>)</> : <>Ressource {v.ressource}</>} · aucune valeur affichée</p>
                  </li>
                ))}
              </ul>
            </Bloc>
          )}
        </div>
        {!admin && (famille === "systeme" || famille === "gere" || !!l.ressource) && (
          <p className="text-xs text-base-content/70 px-4 pb-3" data-testid="suppression-impossible">
            Suppression impossible depuis le deployer : {famille === "systeme" ? "client système protégé (jamais supprimable ici)." : "ce client est déclaré dans un keycloak.yaml. Retirez d'abord son entrée (assistant de liens puis pull request), attendez que le dépôt soit à jour, puis il pourra être supprimé."}
          </p>
        )}
        {(admin || onResync || (famille === "non_lie" && !l.ressource)) && (
          <footer className="keycloak-drawer-pied">
            {onResync && <button className="btn btn-soft btn-sm" onClick={() => { ref.current?.close(); onResync("client"); }} data-testid={`resync-panneau-${l.client.client_id}`}><RefreshCcw size={14} />Resynchroniser</button>}
            {onResync && item.ressource && <button className="btn btn-ghost btn-sm" onClick={() => { ref.current?.close(); onResync("ressource"); }} data-testid="resync-ressource" title="Tous les clients liés à cette ressource">Toute la ressource</button>}
            {admin && <BoutonAdmin l={l} admin={{ ...admin, onClick: () => { ref.current?.close(); admin.onClick(); } }} />}
            {famille === "non_lie" && !l.ressource && (peutLier
              ? <button className="btn btn-primary btn-soft btn-sm" onClick={() => { ref.current?.close(); onLier(); }} data-testid={`lier-panneau-${l.client.client_id}`}><Link2 size={14} />Lier</button>
              : <button className="btn btn-sm btn-soft" disabled><Link2 size={14} />Lier (droit opérateur requis)</button>)}
          </footer>
        )}
      </div>
    </dialog>
  );
}
