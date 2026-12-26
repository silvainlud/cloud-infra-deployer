// Page « Pipelines » : les pipelines existantes (GET /api/pipelines), leur fiche d'entrées et le lancement (opérateur).
import { History, Play, Workflow } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { api } from "../api";
import { FicheEntrees } from "../components/Entrees";
import { PageHero, SECTION } from "../components/PageHero";
import { useAsync } from "../hooks";
import { execLink } from "../stats";
import type { Me } from "../types";

export default function Pipelines({ me }: { me: Me }) {
  const nav = useNavigate();
  const pipelines = useAsync(api.pipelines, []);
  const [launching, setLaunching] = useState<string>();
  const [error, setError] = useState<string>();
  const canLaunch = me.role === "operator";

  const launch = async (id: string) => {
    setLaunching(id); setError(undefined);
    try { const { id: runId } = await api.launch(id); nav(`/runs/${runId}`); }
    catch (e) { setError((e as Error).message); }
    finally { setLaunching(undefined); }
  };

  return (
    <div className="space-y-6">
      <PageHero icon={Workflow} titre="Pipelines" chemin={[{ label: SECTION.deploiement }, { label: "Pipelines" }]} sousTitre="Les pipelines disponibles, leurs entrées et leur lancement." />
      {/* Les pipelines à entrées obligatoires (ex. déploiement d'une application) se lancent depuis leur page dédiée. */}
      {error && <div role="alert" className="alert alert-error">{error}</div>}
      {pipelines.error && <div role="alert" data-testid="erreur-pipelines" className="alert alert-error">Pipelines indisponibles : {pipelines.error.message}</div>}
      {pipelines.loading && <span className="loading loading-spinner" />}
      <div className="grid gap-4 md:grid-cols-2">
        {pipelines.data?.filter((p) => !p.inputs?.some((i) => i.required)).map((p) => (
          <div key={p.id} className={`card bg-base-100 border border-base-300 ui-carte ui-entree ${p.read_only ? "ui-info" : "ui-ok"}`}>
            <div className="card-body">
              <h2 className="card-title">{p.title}{p.read_only && <span className="badge badge-outline badge-sm">lecture seule</span>}</h2>
              <p className="text-base-content/70">{p.description}</p>
              <FicheEntrees p={p} />
              <div className="card-actions justify-end">
                <Link className="btn btn-ghost btn-sm" to={execLink({ pipeline: p.id })} data-testid={`historique-${p.id}`}><History size={16} /> Historique</Link>
                <button className="btn btn-primary btn-sm" disabled={!canLaunch || !p.launchable || launching === p.id} onClick={() => launch(p.id)}
                  title={canLaunch ? "" : "Rôle opérateur requis"}>
                  <Play size={16} /> Lancer
                </button>
              </div>
            </div>
          </div>
        ))}
      </div>
      {pipelines.data?.some((p) => p.inputs?.some((i) => i.required)) && (
        <div className="space-y-3" data-testid="pipelines-a-entrees">
          <h2 className="text-lg font-semibold">Pipelines à entrées obligatoires</h2>
          <div className="grid gap-4 md:grid-cols-2">
            {pipelines.data.filter((p) => p.inputs?.some((i) => i.required)).map((p) => (
              <div key={p.id} className="card bg-base-100 border border-base-300 ui-carte ui-entree ui-examiner"><div className="card-body">
                <h3 className="card-title text-base">{p.title}<span className="badge badge-ghost badge-sm font-mono">{p.id}</span></h3>
                <p className="text-base-content/70">{p.description}</p>
                <FicheEntrees p={p} />
                <div className="card-actions justify-end">
                  <Link className="btn btn-ghost btn-sm" to={execLink({ pipeline: p.id })} data-testid={`historique-${p.id}`}><History size={16} /> Historique</Link>
                </div>
              </div></div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
