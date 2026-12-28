import { useEffect, useState } from "react";
import { Link, Navigate, useSearchParams } from "react-router-dom";
import { api, type StepUpAction, type TaskResult } from "../api";
import { enregistrerStepUp, lireStepUp, supprimerStepUp, type StepUpContext } from "../stepUp";

export default function StepUp() {
  const [query] = useSearchParams();
  const id = query.get("prepare") ?? query.get("intention") ?? "";
  let context: StepUpContext | null = null;
  try { context = lireStepUp(id); } catch { /* Le parcours générique affiche une erreur de contexte. */ }
  if (context?.wizard === "keycloak-plan" && context.preparation.pipeline === "keycloak-application") {
    try {
      const retour = new URL(context.retour, window.location.origin);
      if (retour.origin === window.location.origin && /^\/keycloak(?:\/[^/]+)?$/.test(retour.pathname)) {
        retour.searchParams.set("step_up", id);
        retour.searchParams.set("validation", query.has("erreur") ? "refusee" : query.has("prepare") ? "preparee" : "retour");
        return <Navigate to={`${retour.pathname}${retour.search}`} replace />;
      }
    } catch { /* Le parcours générique signale le contexte invalide. */ }
  }
  if (context?.preparation.pipeline === "cluster-redemarrage" && typeof context.preparation.params.cluster === "string") {
    const chemin = `/clusters/${encodeURIComponent(context.preparation.params.cluster)}/redemarrage`;
    try {
      const retour = new URL(context.retour, window.location.origin);
      if (retour.origin === window.location.origin && retour.pathname === chemin) {
        retour.searchParams.set("step_up", id);
        retour.searchParams.set("validation", query.has("erreur") ? "refusee" : query.has("prepare") ? "preparee" : "retour");
        return <Navigate to={`${retour.pathname}${retour.search}`} replace />;
      }
    } catch { /* Le parcours générique signale le contexte invalide. */ }
  }
  return <StepUpGenerique />;
}

function StepUpGenerique() {
  const [query] = useSearchParams();
  const id = query.get("prepare") ?? query.get("intention") ?? "";
  const preparation = query.has("prepare");
  const refused = query.has("erreur");
  const [context, setContext] = useState<StepUpContext | null>(() => {
    try { return lireStepUp(id); } catch { return null; }
  });
  const [action, setAction] = useState<StepUpAction | null>(null);
  const [result, setResult] = useState<TaskResult | null>(null);
  const [injection, setInjection] = useState<TaskResult | null>(null);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const save = (next: StepUpContext) => { enregistrerStepUp(next); setContext(next); };

  useEffect(() => {
    if (!id || preparation || refused || context?.runId || context?.soumissionEnCours) return;
    let active = true;
    api.stepUpAction(id).then((a) => { if (active) setAction(a); })
      .catch((e: unknown) => { if (active) setError(e instanceof Error ? e.message : "Validation indisponible."); });
    return () => { active = false; };
  }, [id, preparation, refused, context?.runId, context?.soumissionEnCours]);

  useEffect(() => {
    const runId = context?.runId;
    if (!runId) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const r = await api.taskResult(runId);
        if (!active) return;
        setResult(r);
        if (!r.termine) timer = setTimeout(poll, 800);
      } catch (e: unknown) { if (active) setError(e instanceof Error ? e.message : "Lecture de la tâche impossible."); }
    };
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [context?.runId]);

  useEffect(() => {
    const runId = context?.injectionRunId;
    if (!runId) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const r = await api.taskResult(runId);
        if (!active) return;
        setInjection(r);
        if (!r.termine) timer = setTimeout(poll, 800);
      } catch (e: unknown) { if (active) setError(e instanceof Error ? e.message : "Lecture de l'injection impossible."); }
    };
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [context?.injectionRunId]);

  const lancer = async () => {
    if (!context || !action) return;
    setBusy(true); setError(undefined);
    try {
      save({ ...context, soumissionEnCours: true });
      const { id: runId } = await api.submitTask(action.pipeline, action.params, id);
      save({ ...context, runId, soumissionEnCours: false });
    } catch (e: unknown) {
      setError(`${e instanceof Error ? e.message : "Soumission impossible."} Vérifiez l'historique des tâches avant toute nouvelle tentative.`);
    } finally { setBusy(false); }
  };

  const injecter = async () => {
    if (!context || !result?.termine || result.statut !== "succeeded" || result.resultat?.erreur) return;
    setBusy(true); setError(undefined);
    try {
      save({ ...context, injectionEnCours: true });
      const { id: injectionRunId } = await api.submitTask("keycloak-injection", { lignes: context.variables });
      save({ ...context, injectionRunId, injectionEnCours: false });
    } catch (e: unknown) {
      setError(`${e instanceof Error ? e.message : "Injection impossible."} Vérifiez l'historique des tâches avant toute nouvelle tentative.`);
    } finally { setBusy(false); }
  };

  const shown = action ?? context?.preparation;
  const back = context?.retour?.startsWith("/") && !context.retour.startsWith("//") ? context.retour : "/";
  const succes = result?.termine && result.statut === "succeeded" && !result.resultat?.erreur;
  return (
    <section className="space-y-4 max-w-4xl" data-testid="step-up">
      <h1 className="text-2xl font-semibold">Validation de l'action critique</h1>
      {refused && <div role="alert" className="alert alert-error">Validation refusée ou annulée, identité différente ou groupes modifiés. Reconnectez-vous si vos droits ont changé. Aucune tâche n'a été lancée.</div>}
      {!context && <div role="alert" className="alert alert-error">Contexte absent dans cet onglet. Recommencez depuis l'assistant.</div>}
      {error && <div role="alert" className="alert alert-error">{error}</div>}
      {shown && <>
        <p>Action : <strong>{shown.pipeline === "keycloak-application" ? "Appliquer le plan Keycloak" : "Redémarrer le cluster"}</strong></p>
        <div className="rounded-box border border-base-300 p-3">
          <h2 className="font-semibold">Paramètres exacts</h2>
          <pre className="text-xs overflow-auto whitespace-pre-wrap">{JSON.stringify(shown.params, null, 2)}</pre>
        </div>
        {shown.snapshot != null && <details className="rounded-box border border-base-300 p-3">
          <summary className="cursor-pointer font-semibold">Définition et liaisons Coolify associées</summary>
          <pre className="text-xs overflow-auto max-h-96 whitespace-pre-wrap">{JSON.stringify(shown.snapshot, null, 2)}</pre>
        </details>}
      </>}
      {!!context?.variables.length && <div className="alert alert-info text-sm"><span>Après l'application du plan, ces variables restent à injecter séparément : {context.variables.join(", ")}.</span></div>}
      {preparation && context && <div className="space-y-2">
        <p>Vérifiez ces éléments avant de demander une validation à Keycloak. Une validation est valable uniquement pour cette action.</p>
        <button className="btn btn-primary" onClick={() => window.location.assign(context.preparation.url)}>Valider avec Keycloak</button>
      </div>}
      {!preparation && !refused && context && action && !context.runId && !context.soumissionEnCours && <button className="btn btn-error" disabled={busy} onClick={() => void lancer()}>Lancer l'action validée</button>}
      {context?.soumissionEnCours && !context.runId && <div role="alert" className="alert alert-warning">Résultat de soumission inconnu. Consultez l'historique avant de recommencer.</div>}
      {context?.runId && <div className="space-y-2">
        <p>Tâche : <Link className="link" to={`/runs/${encodeURIComponent(context.runId)}`}>{context.runId}</Link> — {result?.termine ? result.resume ?? result.statut : "en cours…"}</p>
        {result?.resultat?.erreur && <div role="alert" className="alert alert-error">{result.resultat.erreur.message}</div>}
        {result?.termine && !succes && <div role="alert" className="alert alert-error">L'action a échoué. Les variables n'ont pas été injectées.</div>}
        {succes && !!context.variables.length && !context.injectionRunId && !context.injectionEnCours && <button className="btn btn-primary" disabled={busy} onClick={() => void injecter()}>Injecter les variables sélectionnées</button>}
        {context.injectionEnCours && !context.injectionRunId && <div role="alert" className="alert alert-warning">Résultat de l'injection inconnu. Consultez l'historique avant de recommencer.</div>}
        {context.injectionRunId && <p>Injection : <Link className="link" to={`/runs/${encodeURIComponent(context.injectionRunId)}`}>{context.injectionRunId}</Link> — {injection?.termine ? injection.resume ?? injection.statut : "en cours…"}</p>}
        {injection?.resultat?.erreur && <div role="alert" className="alert alert-error">{injection.resultat.erreur.message}</div>}
      </div>}
      <Link className="btn btn-ghost" to={back} onClick={() => { if (!context?.runId || (result?.termine && (!context.variables.length || injection?.termine))) supprimerStepUp(id); }}>Retour</Link>
    </section>
  );
}
