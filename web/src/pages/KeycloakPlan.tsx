// Plan Keycloak (étape 3) : ce que le deployer ferait, sans rien écrire. Calculé à la demande (tâche `keycloak-plan`), valable 15 minutes.
import { CircleCheck, CircleX, ClipboardList, Hammer, Lock, PlusCircle, ShieldAlert } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../api";
import { keycloakApi, type ActionPlan, type PlanKeycloak } from "../keycloakApi";
import { fmtDate } from "../format";

const ACTIONS: Record<ActionPlan, { libelle: string; ton: string; Icone: typeof Lock }> = {
  creer: { libelle: "à créer", ton: "badge-success", Icone: PlusCircle },
  mettre_a_jour: { libelle: "à mettre à jour", ton: "badge-info", Icone: Hammer },
  conforme: { libelle: "conforme", ton: "badge-ghost", Icone: CircleCheck },
  adoption_requise: { libelle: "adoption requise", ton: "badge-warning", Icone: ShieldAlert },
  refuse: { libelle: "refusé", ton: "badge-error", Icone: Lock },
};

export default function KeycloakPlan({ peut, mode, admin }: { peut: boolean; mode: string; admin: boolean }) {
  const [plan, setPlan] = useState<PlanKeycloak>();
  const [calcul, setCalcul] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const lancer = async () => {
    setCalcul(true); setErreur(undefined);
    try { setPlan(await keycloakApi.planifier()); } catch (e) { setErreur(e instanceof ApiError ? e.message : (e as Error).message); } finally { setCalcul(false); }
  };
  const [saisie, setSaisie] = useState("");
  const [forte, setForte] = useState(false);
  const [besoinForte, setBesoinForte] = useState(false);
  const [applique, setApplique] = useState<string[]>();
  const [audit, setAudit] = useState<Awaited<ReturnType<typeof keycloakApi.audit>>>();
  const nb = plan ? plan.lignes.filter((l) => l.action === "creer" || l.action === "mettre_a_jour").length : 0;
  const appliquer = async () => {
    if (!plan) return;
    setCalcul(true); setErreur(undefined);
    try { const r = await keycloakApi.appliquer(plan.empreinte, forte); setApplique(r.appliques); setPlan(undefined); setSaisie(""); if (admin) setAudit(await keycloakApi.audit()); }
    catch (e) { if (e instanceof ApiError && (e.code === "plafond_journalier" || e.code === "confirmation_requise")) setBesoinForte(true); setErreur(e instanceof ApiError ? e.message : (e as Error).message); } finally { setCalcul(false); }
  };
  const expire = plan ? new Date(plan.expire_a).getTime() <= Date.now() : false;
  return (
    <section className="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" aria-label="Plan" data-testid="plan">
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="font-semibold flex items-center gap-2"><ClipboardList size={16} className="text-primary" />Plan (sans écriture)</h2>
        <span className="text-xs text-base-content/60">Valide les keycloak.yaml, lit Keycloak et dit ce qui serait fait. Rien n'est écrit.</span>
        <button className="btn btn-sm btn-soft ml-auto" onClick={() => void lancer()} disabled={!peut || calcul} data-testid="calculer-plan">
          {calcul ? <span className="loading loading-spinner loading-xs" /> : <ClipboardList size={14} />} Calculer le plan
        </button>
      </header>
      {erreur && <div role="alert" className="alert alert-error text-sm" data-testid="plan-erreur"><CircleX size={16} />{erreur}</div>}
      {applique && <div role="status" className="alert alert-success text-sm" data-testid="plan-applique"><CircleCheck size={16} />{applique.length} changement(s) écrit(s) : {applique.join(", ")}</div>}
      {plan && (
        <div className="space-y-2" data-testid="plan-resultat">
          <p className="text-xs text-base-content/60">Empreinte <code>{plan.empreinte.slice(0, 12)}</code> · calculé le {fmtDate(plan.cree_a)} · {expire ? <span className="text-warning">expiré</span> : <>valable jusqu'à {fmtDate(plan.expire_a)}</>}</p>
          {plan.lignes.length === 0 && <p className="text-sm text-base-content/60">Aucun client géré n'est déclaré : rien à planifier.</p>}
          <ul className="divide-y divide-base-300 rounded-box border border-base-300">
            {plan.lignes.map((l) => {
              const a = ACTIONS[l.action];
              return (
                <li key={`${l.realm}/${l.client_id}`} className="px-3 py-2 space-y-1" data-testid="plan-ligne" data-action={l.action}>
                  <div className="flex flex-wrap items-center gap-2"><span className={`badge badge-sm gap-1 ${a.ton} badge-soft`}><a.Icone size={11} />{a.libelle}</span><span className="font-mono text-sm">{l.client_id}</span><span className="text-xs text-base-content/60">{l.realm} · {l.fichier}</span></div>
                  {l.raison && <p className="text-xs text-base-content/70">{l.raison}</p>}
                  {l.ecarts.length > 0 && <ul className="text-xs font-mono space-y-0.5">{l.ecarts.map((e) => <li key={e.champ}><span className="text-base-content/60">{e.champ}</span> : <span className="text-error">{e.actuel || "∅"}</span> → <span className="text-success">{e.voulu || "∅"}</span></li>)}</ul>}
                </li>
              );
            })}
          </ul>
          {nb > 0 && (
            mode === "ecriture"
              ? (
                <div className="rounded-box border border-warning/40 p-3 space-y-2 text-sm" data-testid="plan-appliquer">
                  <p className="font-medium">Appliquer ce plan écrit {nb} changement(s) dans Keycloak.</p>
                  <label className="block">Tapez les 8 premiers caractères de l'empreinte (<code>{plan.empreinte.slice(0, 8)}</code>) pour confirmer
                    <input className="input input-sm input-bordered w-full sm:max-w-xs mt-1 font-mono" value={saisie} onChange={(e) => setSaisie(e.target.value.trim())} data-testid="plan-confirmation" />
                  </label>
                  {(nb > 10 || besoinForte) && <label className="flex items-center gap-2"><input type="checkbox" className="checkbox checkbox-sm" checked={forte} onChange={(e) => setForte(e.target.checked)} data-testid="plan-forte" />Confirmation forte : seuil de changements ou plafond journalier dépassé</label>}
                  <button className="btn btn-sm btn-warning" disabled={!peut || calcul || expire || saisie !== plan.empreinte.slice(0, 8) || ((nb > 10 || besoinForte) && !forte)} onClick={() => void appliquer()} data-testid="appliquer-plan">Appliquer le plan</button>
                </div>
              )
              : <p className="text-xs text-base-content/60" data-testid="plan-lecture">Mode {mode} : l'application est désactivée (DEPLOYER_KEYCLOAK_MODE=ecriture requis, réglé dans Coolify).</p>
          )}
        </div>
      )}
      {admin && (
        <div className="space-y-2">
          <button className="btn btn-xs btn-ghost" onClick={async () => { try { setAudit(await keycloakApi.audit()); } catch (e) { setErreur((e as Error).message); } }} data-testid="voir-audit">Journal d'audit</button>
          {audit && (
            <div data-testid="audit">
              <p className={`text-xs ${audit.chaine.intacte ? "text-success" : "text-error"}`}>{audit.chaine.intacte ? "Chaîne de hachage intacte." : `Chaîne altérée à partir de l'entrée ${audit.chaine.premiere_alteree}.`}</p>
              <ul className="text-xs font-mono max-h-60 overflow-y-auto divide-y divide-base-300">{audit.entrees.map((a) => <li key={a.id} className="py-1">{fmtDate(a.at)} · {a.acteur} · {a.action} {a.realm}/{a.client_id} · {a.resultat}</li>)}</ul>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
