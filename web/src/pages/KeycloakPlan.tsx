// Entrée du flux « Plan » (page des realms) : ouvre l'assistant en pleine page et garde le journal d'audit (administrateur).
import { ClipboardList } from "lucide-react";
import { useState } from "react";
import { keycloakApi } from "../keycloakApi";
import { fmtDate } from "../format";

export default function KeycloakPlan({ peut, admin, onOuvrir }: { peut: boolean; admin: boolean; onOuvrir: () => void }) {
  const [audit, setAudit] = useState<Awaited<ReturnType<typeof keycloakApi.audit>>>();
  const [erreur, setErreur] = useState<string>();
  return (
    <section className="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" aria-label="Plan" data-testid="plan">
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="font-semibold flex items-center gap-2"><ClipboardList size={16} className="text-primary" />Plan</h2>
        <span className="text-xs text-base-content/60">Compare les keycloak.yaml, Keycloak et Coolify ; vous choisissez ce qui est appliqué. Rien n'est écrit avant la confirmation.</span>
        <button className="btn btn-sm btn-soft ml-auto" onClick={onOuvrir} disabled={!peut} data-testid="calculer-plan"><ClipboardList size={14} /> Planifier les changements</button>
      </header>
      {erreur && <div role="alert" className="alert alert-error text-sm">{erreur}</div>}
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
