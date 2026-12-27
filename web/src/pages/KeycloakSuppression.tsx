// Assistant « Supprimer un client » (pleine page, jamais une modale) : 1 Impact › 2 Confirmer › Résultat.
// Réservé à l'administrateur Keycloak, mode écriture, connexion récente. Le serveur revérifie TOUT (éligibilité, client_id ET realm retapés,
// case cochée, délai minimal depuis l'ouverture de l'étape finale) : l'interface ne fait que guider. Aucun secret n'est affiché.
import { ArrowLeft, ArrowRight, CircleAlert, CircleCheck, ClipboardList, Hourglass, Loader2, ShieldAlert, Trash2, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { ApiError } from "../api";
import { keycloakApi, type ImpactSuppression } from "../keycloakApi";
import { useAsync } from "../hooks";
import KeycloakEtapes from "./KeycloakEtapes";
import FicheEntree from "./KeycloakFiche";
import { Redirections } from "./KeycloakCartes";
import { entreesAjoutees } from "./KeycloakValidation";
import type { CibleAdmin } from "./KeycloakAdmin";

const ETAPES = [{ label: "Impact", icone: ClipboardList }, { label: "Confirmer", icone: ShieldAlert }, { label: "Résultat", icone: CircleCheck }] as const;

function Erreur({ e }: { e: { message: string; code?: string } }) {
  const reauth = e.code === "validation_supplementaire_requise";
  return (
    <div role="alert" className="alerte-ambre text-sm items-start" data-testid="suppression-erreur">
      <TriangleAlert size={16} className="mt-0.5" /><span className="flex-1">{e.message}{e.code ? <span className="block text-xs opacity-70 font-mono">{e.code}</span> : null}</span>
      {reauth && <a className="btn btn-sm" href={`/auth/login?reauth=1&next=${encodeURIComponent(window.location.pathname + window.location.search)}`} data-testid="se-reconnecter">Se reconnecter</a>}
    </div>
  );
}

export default function KeycloakSuppression({ cible, onFermer, onFait }: { cible: CibleAdmin; onFermer: () => void; onFait: () => void }) {
  const { realm, ligne } = cible;
  const id = ligne.client.client_id;
  const [etape, setEtape] = useState(0);
  const [fait, setFait] = useState(false);
  return (
    <section className="max-w-3xl mx-auto space-y-5 keycloak-page" data-testid="admin-supprimer">
      <button type="button" className="btn btn-ghost btn-sm gap-1.5" onClick={onFermer}><ArrowLeft size={14} />Retour au realm {realm}</button>
      <header className="flex items-center gap-3">
        <div className="grid place-items-center size-12 rounded-xl ring-1 bg-error/10 text-error ring-error/20" aria-hidden><Trash2 size={24} /></div>
        <div><h2 className="text-lg font-semibold leading-tight">Supprimer ce client</h2><p className="text-xs text-base-content/60">Réservé à l'administrateur Keycloak · mode écriture · connexion récente</p></div>
      </header>
      <KeycloakEtapes etapes={ETAPES} courante={fait ? 2 : etape} libelle="Étapes de la suppression" terminee={fait} />
      <div className="rounded-box border border-base-300 p-3 font-mono text-sm break-all">{realm} / {id}</div>
      {etape === 0 && !fait && <Impact manuel={ligne.classe.classe === "non_lie"} realm={realm} id={id} onSuite={() => setEtape(1)} onAnnuler={onFermer} />}
      {etape === 1 && !fait && <Confirmer realm={realm} id={id} onRetour={() => setEtape(0)} onFait={() => { setFait(true); onFait(); }} onAnnuler={onFermer} />}
      {fait && (
        <div className="space-y-3" data-testid="admin-resultat">
          <div role="status" className="alert alert-success"><CircleCheck size={18} /><span>Client supprimé de Keycloak. La suppression est journalisée dans l'audit. Relancez la lecture pour voir le nouvel état.</span></div>
          <p className="text-sm text-base-content/70">Les variables Coolify liées ne sont pas effacées : elles apparaissent « secret orphelin » jusqu'à nettoyage manuel.</p>
          <button className="btn btn-primary" onClick={onFermer}>Retour au realm</button>
        </div>
      )}
    </section>
  );
}

function Impact({ manuel, realm, id, onSuite, onAnnuler }: { manuel: boolean; realm: string; id: string; onSuite: () => void; onAnnuler: () => void }) {
  const q = useAsync(() => keycloakApi.preparerSuppression(realm, id), [realm, id]);
  if (q.loading) return <div className="space-y-2" aria-busy data-testid="impact-chargement"><p className="text-sm flex items-center gap-2"><Loader2 size={14} className="animate-spin" />Vérification de l'éligibilité et calcul de l'impact…</p><div className="skeleton h-16 w-full" /><div className="skeleton h-24 w-full" /></div>;
  if (q.error || !q.data) {
    const e = q.error as ApiError | undefined;
    return (
      <div className="space-y-3">
        <Erreur e={{ message: e?.message ?? "Impact indisponible.", code: e?.code }} />
        <div className="flex gap-2"><button className="btn btn-soft" onClick={() => void q.reload()}>Réessayer</button><button className="btn btn-ghost" onClick={onAnnuler}>Annuler</button></div>
      </div>
    );
  }
  return <ImpactVue manuel={manuel} i={q.data} onSuite={onSuite} onAnnuler={onAnnuler} />;
}

function ImpactVue({ manuel, i, onSuite, onAnnuler }: { manuel: boolean; i: ImpactSuppression; onSuite: () => void; onAnnuler: () => void }) {
  const entree = i.fiche.lue ? entreesAjoutees(i.fiche.entree.split("\n").map((x) => `+${x}`).join("\n"))[0] : undefined;
  return (
    <div className="space-y-4" data-testid="impact">
      <div role="alert" className="alerte-ambre text-sm items-start" data-testid="avertissement-irreversible">
        <ShieldAlert size={18} className="mt-0.5 shrink-0" />
        <div className="space-y-1">
          <p className="font-semibold">Suppression irréversible</p>
          <p>Le secret et toute la configuration du client sont perdus définitivement. Les applications qui l'utilisent cesseront de s'authentifier. Seul un client non système et absent de tout keycloak.yaml peut être supprimé.</p>
          {manuel && <p className="font-semibold" data-testid="avertissement-non-cree">Ce client n'a pas été créé par le deployer : il a été créé à la main ou par un autre outil. Vérifiez qu'aucune application ne l'utilise avant de continuer.</p>}
        </div>
      </div>
      <section className="keycloak-fiche-bloc"><h4>Client</h4>
        <p className="text-sm">{i.nom || i.client_id} · {i.actif ? "actif" : "désactivé"}</p>
      </section>
      <section className="keycloak-fiche-bloc" data-testid="impact-redirections"><h4>Redirections ({i.redirections.length})</h4>
        {i.redirections.length ? <Redirections urls={i.redirections} tout /> : <p className="text-xs text-base-content/60">Aucune.</p>}
      </section>
      <section className="keycloak-fiche-bloc" data-testid="impact-variables"><h4>Variables Coolify liées ({i.variables.length})</h4>
        {i.variables.length ? <ul className="flex flex-wrap gap-1.5">{i.variables.map((v) => <li key={v} className="keycloak-valeur">{v}</li>)}</ul> : <p className="text-xs text-base-content/60">Aucune variable liée connue (état lu dans Coolify, noms seulement).</p>}
        <p className="text-xs text-base-content/60">Elles ne sont pas effacées : elles deviennent des « secrets orphelins ».</p>
      </section>
      {entree ? <FicheEntree e={entree} seulement={["roles", "compte", "mappers", "avance"]} /> : <p className="text-xs text-base-content/70 rounded-box border border-base-300 p-2">Rôles et mappers non lus{i.fiche.rapport[0] ? ` : ${i.fiche.rapport[0].detail}` : ""}.</p>}
      <p className="text-xs text-base-content/60 flex items-start gap-1.5"><CircleAlert size={13} className="mt-0.5 shrink-0" />État de liaison : {manuel ? "client non lié, non marqué deployer.managed" : "client marqué deployer.managed"}, absent de tout keycloak.yaml. Dernière activité : non disponible via l'API d'administration.</p>
      <div className="flex gap-2"><button className="btn btn-error" onClick={onSuite} data-testid="impact-continuer">Continuer vers la confirmation<ArrowRight size={16} /></button><button className="btn btn-ghost" onClick={onAnnuler}>Annuler</button></div>
    </div>
  );
}

function Confirmer({ realm, id, onRetour, onFait, onAnnuler }: { realm: string; id: string; onRetour: () => void; onFait: () => void; onAnnuler: () => void }) {
  // L'ouverture de l'étape finale démarre le délai CÔTÉ SERVEUR (préparation) ; le compte à rebours n'est que son reflet.
  const q = useAsync(() => keycloakApi.preparerSuppression(realm, id), [realm, id]);
  const delai = q.data?.delai_minimal_s ?? 0;
  const [restant, setRestant] = useState<number | null>(null);
  useEffect(() => {
    if (!q.data) return;
    setRestant(q.data.delai_minimal_s);
    const t = setInterval(() => setRestant((r) => (r !== null && r > 0 ? r - 1 : r)), 1000);
    return () => clearInterval(t);
  }, [q.data]);
  const [idSaisi, setIdSaisi] = useState("");
  const [realmSaisi, setRealmSaisi] = useState("");
  const [comprend, setComprend] = useState(false);
  const [encours, setEncours] = useState(false);
  const [erreur, setErreur] = useState<{ message: string; code?: string }>();
  const pret = idSaisi === id && realmSaisi === realm && comprend && restant === 0 && !encours;
  const lancer = async () => {
    setEncours(true); setErreur(undefined);
    try { await keycloakApi.supprimer(realm, id, { client_id: idSaisi, realm: realmSaisi, comprend }); onFait(); }
    catch (e) { const a = e as ApiError; setErreur({ message: a.message, code: a.code }); }
    finally { setEncours(false); }
  };
  if (q.loading) return <p className="text-sm flex items-center gap-2" aria-busy><Loader2 size={14} className="animate-spin" />Ouverture de l'étape finale…</p>;
  if (q.error) { const e = q.error as ApiError; return <div className="space-y-3"><Erreur e={{ message: e.message, code: e.code }} /><div className="flex gap-2"><button className="btn btn-soft" onClick={() => void q.reload()}>Réessayer</button><button className="btn btn-ghost" onClick={onRetour}>Retour</button></div></div>; }
  const raison = restant !== 0 ? `Patientez ${restant ?? delai} s` : idSaisi !== id ? "Retapez le client_id" : realmSaisi !== realm ? "Retapez le nom du realm" : !comprend ? "Cochez la case de confirmation" : "";
  return (
    <div className="space-y-4" data-testid="confirmer">
      <div role="alert" className="alerte-ambre text-sm items-start"><ShieldAlert size={18} className="mt-0.5 shrink-0" /><span>Dernière étape : rien n'est supprimé avant le clic final. Cette action est <strong>irréversible</strong>.</span></div>
      <label className="block text-sm">Retapez le client_id <code className="font-mono">{id}</code>
        <input className="input input-bordered w-full mt-1 font-mono" value={idSaisi} onChange={(e) => setIdSaisi(e.target.value)} autoFocus autoComplete="off" spellCheck={false} data-testid="confirmation-client" />
      </label>
      <label className="block text-sm">Retapez le nom du realm <code className="font-mono">{realm}</code>
        <input className="input input-bordered w-full mt-1 font-mono" value={realmSaisi} onChange={(e) => setRealmSaisi(e.target.value)} autoComplete="off" spellCheck={false} data-testid="confirmation-realm" />
      </label>
      <label className="flex items-start gap-2 text-sm cursor-pointer">
        <input type="checkbox" className="checkbox checkbox-error checkbox-sm mt-0.5" checked={comprend} onChange={(e) => setComprend(e.target.checked)} data-testid="confirmation-case" />
        <span>Je comprends que le secret et la configuration seront perdus et que les applications qui utilisent ce client cesseront de s'authentifier.</span>
      </label>
      {erreur && <Erreur e={erreur} />}
      <div className="flex flex-wrap items-center gap-2">
        <span className={pret || !raison ? "" : "tooltip tooltip-top"} data-tip={raison || undefined}>
          <button className="btn btn-error" disabled={!pret} onClick={() => void lancer()} data-testid="suppression-valider">
            {encours ? <span className="loading loading-spinner loading-sm" /> : restant ? <Hourglass size={16} /> : <Trash2 size={16} />}
            {restant ? `Supprimer définitivement (${restant} s)` : "Supprimer définitivement"}
          </button>
        </span>
        <button className="btn btn-ghost" onClick={onRetour}>Retour</button><button className="btn btn-ghost" onClick={onAnnuler}>Annuler</button>
      </div>
      {raison && !encours && <p className="text-xs text-base-content/70" role="status" data-testid="suppression-raison">Bouton inactif : {raison.charAt(0).toLowerCase() + raison.slice(1)}.</p>}
      <p className="text-xs text-base-content/60 flex items-start gap-1.5"><CircleAlert size={13} className="mt-0.5 shrink-0" />La demande et le résultat sont journalisés dans l'audit chaîné. Le serveur revérifie tout (éligibilité, saisies, case, délai de {delai} s).</p>
    </div>
  );
}
