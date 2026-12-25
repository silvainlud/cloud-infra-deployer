// Page Applications : applications enregistrées dans ressources.yaml dont la version (tag) se change depuis l'interface.
// Le changement est une tâche (`deploiement-application`, POST /api/tasks) : elle se retrouve avec ses traces dans l'historique.
import { ExternalLink, GitBranch, Rocket, TriangleAlert } from "lucide-react";
import { useRef, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { api, ApiError } from "../api";
import { StatusBadge } from "../components/Badges";
import { fmtDate } from "../format";
import { useAsync } from "../hooks";
import type { Application, Me } from "../types";

/** Contrôle côté navigateur du motif ancré de la ressource ; le serveur reste l'autorité (un motif non transposable n'est pas contrôlé ici). */
function matches(motif: string, value: string): boolean {
  try { return new RegExp(motif).test(value); } catch { return true; }
}

function ChangeVersion({ app, canDeploy, busy }: { app: Application; canDeploy: boolean; busy: boolean }) {
  const nav = useNavigate();
  const dialog = useRef<HTMLDialogElement>(null);
  const [value, setValue] = useState("");
  const [error, setError] = useState<string>();
  const [sending, setSending] = useState(false);
  const v = value.trim();
  const invalid = v !== "" && !matches(app.motif, v);
  const same = v !== "" && v === app.valeur_courante;
  const tip = !canDeploy ? "Rôle opérateur requis" : busy ? "Un déploiement est déjà en cours" : undefined;

  const open = () => { setValue(""); setError(undefined); dialog.current?.showModal(); };
  const submit = async () => {
    setSending(true); setError(undefined);
    try {
      const { id } = await api.submitTask("deploiement-application", { ressource: app.alias, valeur: v });
      nav(`/runs/${id}`);
    } catch (e) { setError(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setSending(false); }
  };

  return (
    <>
      <span className={tip ? "tooltip tooltip-left" : ""} data-tip={tip}>
        <button className="btn btn-primary btn-sm" disabled={!canDeploy || busy} onClick={open} data-testid={`changer-${app.alias}`}><Rocket size={15} /> Changer de version</button>
      </span>
      <dialog ref={dialog} className="modal" data-testid={`dialogue-${app.alias}`}>
        <form method="dialog" className="modal-box" onSubmit={(e) => { e.preventDefault(); if (v && !invalid && !same && !sending) void submit(); }}>
          <h3 className="font-semibold text-lg">Déployer {app.alias}</h3>
          <p className="text-sm text-base-content/70 mt-1">
            Écrit la variable <code>{app.variable}</code> dans Coolify puis déclenche le déploiement.
            {app.valeur_courante && <> Version actuelle : <code>{app.valeur_courante}</code>.</>}
          </p>
          <label className="form-control mt-4 block">
            <span className="label-text text-sm">Nouvelle valeur</span>
            <input className={`input input-bordered w-full mt-1 font-mono ${invalid ? "input-error" : ""}`} value={value} onChange={(e) => setValue(e.target.value)}
              autoFocus spellCheck={false} placeholder="ex. 1.4.2" data-testid="nouvelle-valeur" aria-invalid={invalid} />
            <span className={`text-xs mt-1 block ${invalid ? "text-error" : "text-base-content/60"}`}>Motif accepté : <code>{app.motif}</code></span>
          </label>
          {same && <div className="text-xs text-warning mt-2">C'est déjà la version actuelle : le déploiement relancera simplement l'application.</div>}
          {error && <div role="alert" className="alert alert-error mt-3 text-sm" data-testid="erreur-deploiement">{error}</div>}
          <div className="modal-action">
            <button type="button" className="btn btn-ghost" onClick={() => dialog.current?.close()}>Annuler</button>
            <button type="submit" className="btn btn-primary" disabled={!v || invalid || sending} data-testid="confirmer-deploiement">
              {sending ? <span className="loading loading-spinner loading-sm" /> : <Rocket size={15} />} Déployer
            </button>
          </div>
        </form>
        <form method="dialog" className="modal-backdrop"><button aria-label="Fermer">fermer</button></form>
      </dialog>
    </>
  );
}

function Row({ app, canDeploy }: { app: Application; canDeploy: boolean }) {
  const last = app.dernier;
  const busy = last?.statut === "running";
  return (
    <tr className="align-top" data-testid={`app-${app.alias}`}>
      <td>
        <div className="font-medium">{app.alias}</div>
        <div className="text-xs text-base-content/60">{app.serveur}</div>
      </td>
      <td>
        {app.valeur_courante
          ? <code className="text-sm" data-testid="valeur-courante">{app.valeur_courante}</code>
          : <span className="text-base-content/50 text-sm">inconnue</span>}
        <div className="text-xs text-base-content/60 font-mono">{app.variable}</div>
        {app.erreur && <div className="text-xs text-warning flex items-center gap-1 mt-1"><TriangleAlert size={12} />{app.erreur}</div>}
      </td>
      <td>
        <div className="flex flex-col gap-1">
          {app.depots.map((d) => (
            <a key={d.nom} className="link link-hover text-sm inline-flex items-center gap-1" href={d.url} target="_blank" rel="noreferrer"><GitBranch size={13} />{d.nom}</a>
          ))}
        </div>
      </td>
      <td>
        {app.coolify_url
          ? <a className="link link-hover text-sm inline-flex items-center gap-1" href={app.coolify_url} target="_blank" rel="noreferrer">Coolify <ExternalLink size={12} /></a>
          : <span className="text-base-content/50 text-sm" title={`COOLIFY_${app.coolify}_URL n'est pas défini`}>—</span>}
      </td>
      <td>
        {last ? (
          <div className="text-sm space-y-0.5">
            <div className="flex items-center gap-2"><StatusBadge status={last.statut} />{last.valeur && <code>{last.valeur}</code>}</div>
            <div className="text-xs text-base-content/60">{fmtDate(last.debut)} · {last.acteur}</div>
            <Link className="link link-primary text-xs" to={`/runs/${last.id}`}>Voir l'exécution</Link>
          </div>
        ) : <span className="text-base-content/50 text-sm">aucun depuis l'interface</span>}
      </td>
      <td className="text-right"><ChangeVersion app={app} canDeploy={canDeploy} busy={busy} /></td>
    </tr>
  );
}

export default function Applications({ me }: { me: Me }) {
  const v = useAsync(api.applications, [], (d) => (d?.applications.some((a) => a.dernier?.statut === "running") ? 3000 : null));
  if (v.error) return <div role="alert" className="alert alert-error">{v.error.message}</div>;
  if (!v.data) return <span className="loading loading-spinner" />;
  const canDeploy = v.data.peut_deployer && me.role === "operator";
  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-2xl font-semibold">Applications</h1>
        <p className="text-base-content/70 text-sm">Applications déployables par changement de version. Chaque déploiement est une tâche, avec ses traces et son rapport.</p>
      </div>
      {!v.data.actif ? (
        <div className="alert" data-testid="applications-inactives">Aucune application : <code>DEPLOY_RESSOURCES_FILE</code> (ressources.yaml) n'est pas défini sur ce service.</div>
      ) : (
        <div className="overflow-x-auto bg-base-100 border border-base-300 rounded-box">
          <table className="table">
            <thead><tr><th>Application</th><th>Version actuelle</th><th>Dépôt</th><th>Coolify</th><th>Dernier changement</th><th /></tr></thead>
            <tbody>
              {v.data.applications.length === 0 && <tr><td colSpan={6} className="text-base-content/60">Aucune application enregistrée.</td></tr>}
              {v.data.applications.map((a) => <Row key={a.alias} app={a} canDeploy={canDeploy} />)}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
