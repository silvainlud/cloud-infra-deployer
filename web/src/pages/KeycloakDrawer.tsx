// Panneau latéral (drawer) de consultation d'un client : fiche complète, état détaillé des variables, classification, actions.
// <dialog> natif (focus piégé et rendu au déclencheur, Échap, aria-modal) ; clic hors panneau ou bouton pour fermer. Ce n'est PAS un wizard :
// les assistants restent des pages pleines. L'inventaire ne lit pas rôles ni mappers : ils sont dans l'assistant « Lier » (lecture complète).
import { Fingerprint, Globe, KeyRound, Link2, Network, Settings2, ShieldAlert, ShieldCheck, Lock, Users, X, type LucideIcon } from "lucide-react";
import { useEffect, useRef } from "react";
import { Link } from "react-router-dom";
import StackIcon from "../components/StackIcon";
import type { LigneClient, LigneVariable } from "../keycloakApi";
import { BoutonAdmin, IconeClient, LIBELLES_VARIABLE, PastillesClient, Pastille, Redirections, raisonDe, type ActionAdminCarte, type Famille } from "./KeycloakCartes";

export interface ClientPanneau { l: LigneClient; famille: Famille; variables: LigneVariable[]; admin?: ActionAdminCarte; peutLier: boolean; onLier: () => void }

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

export default function DrawerClient({ item, onFermer }: { item: ClientPanneau; onFermer: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const { l, famille, variables, admin, peutLier, onLier } = item;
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
            <h2 id={titre} className="text-lg font-bold leading-tight truncate">{l.client.nom || l.client.client_id}</h2>
            <p className="font-mono text-xs text-base-content/60 truncate">{l.client.client_id} · {l.client.realm}</p>
            <div className="mt-1.5"><PastillesClient l={l} /></div>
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
            <ul className="flex flex-wrap gap-1.5"><Valeur k="client" v={l.client.client_id} /><Valeur k="realm" v={l.client.realm} />{l.client.nom && <Valeur k="nom" v={l.client.nom} />}<Valeur k="uuid" v={l.client.uuid} /></ul>
          </Bloc>
          <Bloc titre="Accès et flux" Icone={KeyRound} ton="info">
            <ul className="flex flex-wrap gap-1.5"><Valeur k="protocole" v={l.client.protocole} /><Valeur k="type" v={l.client.bearer_only ? "bearer-only" : l.client.public ? "public" : "confidentiel"} /><Valeur k="état" v={l.client.actif ? "actif" : "désactivé"} /><Valeur k="compte de service" v={l.client.compte_de_service ? "oui" : "non"} /></ul>
          </Bloc>
          <Bloc titre={`Redirections (${l.client.redirections.length})`} Icone={Globe} ton="secondary">
            {l.client.redirections.length ? <Redirections urls={l.client.redirections} tout /> : <p className="text-xs text-base-content/60">Aucune URL de redirection.</p>}
          </Bloc>
          <Bloc titre="Rôles, mappers, configuration" Icone={Users}>
            <p className="text-xs text-base-content/70">L'inventaire ne lit pas ces éléments. L'assistant « Lier » lit la configuration complète du client (rôles, mappers, profil) et la reporte dans le keycloak.yaml.</p>
          </Bloc>
          {variables.length > 0 && (
            <Bloc titre={`Variables injectées (${variables.length})`} Icone={Settings2} ton="info">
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
        {(admin || (famille === "non_lie" && !l.ressource)) && (
          <footer className="keycloak-drawer-pied">
            {famille === "non_lie" && !l.ressource && (peutLier
              ? <button className="btn btn-primary btn-soft btn-sm" onClick={() => { ref.current?.close(); onLier(); }} data-testid={`lier-panneau-${l.client.client_id}`}><Link2 size={14} />Lier</button>
              : <button className="btn btn-sm btn-soft" disabled><Link2 size={14} />Lier (droit opérateur requis)</button>)}
            {admin && <BoutonAdmin l={l} admin={{ ...admin, onClick: () => { ref.current?.close(); admin.onClick(); } }} />}
          </footer>
        )}
      </div>
    </dialog>
  );
}
