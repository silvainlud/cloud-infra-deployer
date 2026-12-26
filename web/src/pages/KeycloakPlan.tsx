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

export default function KeycloakPlan({ peut }: { peut: boolean }) {
  const [plan, setPlan] = useState<PlanKeycloak>();
  const [calcul, setCalcul] = useState(false);
  const [erreur, setErreur] = useState<string>();
  const lancer = async () => {
    setCalcul(true); setErreur(undefined);
    try { setPlan(await keycloakApi.planifier()); } catch (e) { setErreur(e instanceof ApiError ? e.message : (e as Error).message); } finally { setCalcul(false); }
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
        </div>
      )}
    </section>
  );
}
