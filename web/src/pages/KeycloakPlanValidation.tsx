import { ArrowLeft, CircleAlert, KeyRound, Loader2, RotateCcw, ShieldCheck } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { api, type StepUpAction, type TaskResult } from "../api";
import { enregistrerStepUp, lireStepUp, supprimerStepUp, type StepUpContext } from "../stepUp";
import KeycloakEtapes from "./KeycloakEtapes";
import { ETAPES } from "./KeycloakPlanWizard";

function useResultat(id?: string) {
  const [resultat, setResultat] = useState<TaskResult>();
  const [erreur, setErreur] = useState<string>();
  useEffect(() => {
    if (!id) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const lire = async () => {
      try {
        const r = await api.taskResult(id);
        if (!active) return;
        setResultat(r);
        if (!r.termine) timer = setTimeout(lire, 800);
      } catch (e: unknown) {
        if (active) setErreur(e instanceof Error ? e.message : "Lecture de la tâche impossible.");
      }
    };
    void lire();
    return () => { active = false; clearTimeout(timer); };
  }, [id]);
  return { resultat, erreur };
}

function details(action: StepUpAction | undefined) {
  if (!action || action.pipeline !== "keycloak-application") return null;
  const { empreinte, lignes, confirmation_forte } = action.params;
  if (typeof empreinte !== "string" || empreinte.length < 8 || !Array.isArray(lignes)
    || !lignes.length || !lignes.every((ligne): ligne is string => typeof ligne === "string")
    || typeof confirmation_forte !== "boolean") return null;
  return { empreinte, lignes, forte: confirmation_forte };
}

export default function KeycloakPlanValidation({ mode, peut, onFermer }: { mode: string; peut: boolean; onFermer: () => void }) {
  const [query] = useSearchParams();
  const id = query.get("step_up") ?? "";
  const phase = query.get("validation");
  const [contexte, setContexte] = useState<StepUpContext | null>(() => {
    try {
      const c = lireStepUp(id);
      return c?.wizard === "keycloak-plan" && c.preparation.pipeline === "keycloak-application" ? c : null;
    } catch { return null; }
  });
  const [action, setAction] = useState<StepUpAction>();
  const [erreur, setErreur] = useState<string>();
  const [lecture, setLecture] = useState(false);
  const [saisie, setSaisie] = useState("");
  const [encours, setEncours] = useState(false);
  const verrou = useRef(false);
  const navigation = useRef<HTMLDivElement>(null);
  const application = useResultat(contexte?.runId);
  const injection = useResultat(contexte?.injectionRunId);

  useEffect(() => {
    const zone = navigation.current;
    const active = zone?.querySelector<HTMLElement>('[aria-current="step"]');
    if (!zone || !active) return;
    const zoneRect = zone.getBoundingClientRect();
    const activeRect = active.getBoundingClientRect();
    zone.scrollLeft += activeRect.left + activeRect.width / 2 - zoneRect.left - zoneRect.width / 2;
  }, [contexte?.runId]);

  useEffect(() => {
    if (!contexte || phase !== "retour" || contexte.runId || contexte.soumissionEnCours) return;
    let active = true;
    setLecture(true);
    api.stepUpAction(id).then((a) => {
      if (!active) return;
      if (!details(a)) setErreur("L'action validée est incomplète ou ne correspond pas au plan Keycloak. Recommencez.");
      else setAction(a);
    }).catch((e: unknown) => {
      if (active) setErreur(e instanceof Error ? e.message : "Vérification de la validation impossible.");
    }).finally(() => { if (active) setLecture(false); });
    return () => { active = false; };
  }, [id, phase, contexte]);

  const sauvegarder = (c: StepUpContext) => { enregistrerStepUp(c); setContexte(c); };
  const recap = details(action ?? (phase === "preparee" ? contexte?.preparation : undefined));
  const succes = application.resultat?.termine && application.resultat.statut === "succeeded" && !application.resultat.resultat?.erreur;

  const lancer = async () => {
    if (verrou.current || !contexte || !action || !recap || saisie !== recap.empreinte.slice(0, 8) || !peut || mode !== "ecriture") return;
    verrou.current = true; setEncours(true); setErreur(undefined);
    try {
      const enCours = { ...contexte, soumissionEnCours: true };
      sauvegarder(enCours);
      const { id: runId } = await api.submitTask(action.pipeline, action.params, id);
      sauvegarder({ ...enCours, runId, soumissionEnCours: false });
    } catch (e: unknown) {
      setErreur(`${e instanceof Error ? e.message : "Soumission impossible."} Consultez l'historique des tâches avant toute nouvelle tentative.`);
    } finally { setEncours(false); verrou.current = false; }
  };

  const injecter = async () => {
    if (verrou.current || !contexte || !succes || !contexte.variables.length || contexte.injectionEnCours || contexte.injectionRunId) return;
    verrou.current = true; setEncours(true); setErreur(undefined);
    try {
      const enCours = { ...contexte, injectionEnCours: true };
      sauvegarder(enCours);
      const { id: injectionRunId } = await api.submitTask("keycloak-injection", { lignes: contexte.variables });
      sauvegarder({ ...enCours, injectionRunId, injectionEnCours: false });
    } catch (e: unknown) {
      setErreur(`${e instanceof Error ? e.message : "Injection impossible."} Consultez l'historique des tâches avant toute nouvelle tentative.`);
    } finally { setEncours(false); verrou.current = false; }
  };

  const fermer = () => {
    if (contexte && !contexte.runId && !contexte.soumissionEnCours) supprimerStepUp(id);
    onFermer();
  };

  return (
    <section className="max-w-3xl mx-auto space-y-5 keycloak-page" data-testid="assistant-plan">
      <button type="button" className="btn btn-ghost btn-sm gap-1.5" onClick={fermer} disabled={encours}><ArrowLeft size={14} />Retour aux realms</button>
      <div ref={navigation} className="overflow-x-auto pb-2" data-testid="navigation-etapes"><div className="min-w-136"><KeycloakEtapes etapes={ETAPES} courante={contexte?.runId ? 4 : 3} libelle="Étapes du plan" /></div></div>
      {erreur && <div role="alert" className="alert alert-error text-sm"><CircleAlert size={16} /><span>{erreur}</span></div>}
      {!contexte?.runId && <div className="space-y-4" data-testid="etape-confirmation">
        <div><h2 className="font-semibold">Confirmation du plan Keycloak</h2><p className="text-sm text-base-content/70">Validez votre identité avec Keycloak, puis confirmez l'application du plan.</p></div>
        <div className="alert alert-info text-sm"><KeyRound size={16} /><span>Cette validation est temporaire et ne peut servir qu'une fois. L'application ne commence qu'après votre confirmation finale.</span></div>
        {phase === "refusee" && <div role="alert" className="alert alert-error text-sm">Validation refusée ou annulée, identité différente ou groupes modifiés. Aucune tâche n'a été lancée.</div>}
        {!contexte && <div role="alert" className="alert alert-error text-sm">Le contexte de validation est absent dans cet onglet. Recommencez depuis l'assistant.</div>}
        {lecture && <div role="status" className="flex items-center gap-2 text-sm"><Loader2 size={16} className="animate-spin" />Vérification du retour Keycloak…</div>}
        {phase === "preparee" && contexte && !recap && <div role="alert" className="alert alert-error text-sm">Les détails du plan préparé sont incomplets. Recommencez.</div>}
        {recap && <div className="rounded-box border border-base-300 bg-base-100 p-4 space-y-2" data-testid="validation-recap">
          <div className="flex flex-wrap justify-between gap-2"><h3 className="font-semibold">Application du plan</h3><span className="badge badge-soft badge-info">{action ? "Identité validée" : "Validation requise"}</span></div>
          <span className={`badge badge-soft ${recap.forte ? "badge-warning" : "badge-ghost"}`}>Confirmation forte : {recap.forte ? "oui" : "non"}</span>
          <h4 className="text-sm font-semibold">Changements sélectionnés</h4>
          <ul className="text-sm list-disc pl-5">{recap.lignes.map((ligne) => <li key={ligne} className="break-all">{ligne}</li>)}</ul>
          {!!contexte?.variables.length && <p className="text-sm text-base-content/70">Variables à injecter séparément après l'application : {contexte.variables.join(", ")}.</p>}
        </div>}
        {contexte?.soumissionEnCours && <div role="alert" className="alert alert-warning text-sm">Résultat de soumission inconnu. <Link className="link" to="/executions">Consultez l'historique</Link> avant de recommencer.</div>}
        {action && recap && !contexte?.soumissionEnCours && <label className="block text-sm">Tapez les 8 premiers caractères de l'empreinte (<code>{recap.empreinte.slice(0, 8)}</code>) pour confirmer
          <input className="input input-bordered w-full sm:max-w-xs mt-1 font-mono" value={saisie} onChange={(e) => setSaisie(e.target.value.trim())} autoComplete="off" spellCheck={false} data-testid="plan-confirmation" />
        </label>}
        <div className="flex flex-wrap gap-2">
          <button className="btn btn-ghost" onClick={fermer} disabled={encours}><ArrowLeft size={16} />Recommencer</button>
          {phase === "preparee" && contexte && recap && <button className="btn btn-primary" disabled={mode !== "ecriture" || !peut} onClick={() => window.location.assign(contexte.preparation.url)}><KeyRound size={16} />Valider avec Keycloak</button>}
          {action && recap && contexte && !contexte.soumissionEnCours && <button className="btn btn-error" disabled={encours || mode !== "ecriture" || !peut || saisie !== recap.empreinte.slice(0, 8)} onClick={() => void lancer()}>{encours ? <Loader2 size={16} className="animate-spin" /> : <ShieldCheck size={16} />}Appliquer le plan</button>}
        </div>
      </div>}
      {contexte?.runId && <div className="space-y-3" data-testid="etape-resultat">
        <h2 className="font-semibold">Résultat</h2>
        <p>Tâche : <Link className="link" to={`/runs/${encodeURIComponent(contexte.runId)}`}>{contexte.runId}</Link> — {application.resultat?.termine ? application.resultat.resume ?? application.resultat.statut : "en cours…"}</p>
        {application.erreur && <div role="alert" className="alert alert-error text-sm">{application.erreur}</div>}
        {application.resultat?.resultat?.erreur && <div role="alert" className="alert alert-error text-sm">{application.resultat.resultat.erreur.message}</div>}
        {application.resultat?.termine && !succes && <div role="alert" className="alert alert-error text-sm">L'application a échoué. Les variables n'ont pas été injectées.</div>}
        {!!contexte.variables.length && <p className="text-sm">Variables sélectionnées : {contexte.variables.join(", ")}</p>}
        {succes && !!contexte.variables.length && !contexte.injectionRunId && !contexte.injectionEnCours && <button className="btn btn-primary" disabled={encours || mode !== "ecriture" || !peut} onClick={() => void injecter()}>Injecter les variables sélectionnées</button>}
        {contexte.injectionEnCours && !contexte.injectionRunId && <div role="alert" className="alert alert-warning text-sm">Résultat de l'injection inconnu. Consultez l'historique avant de recommencer.</div>}
        {contexte.injectionRunId && <p>Injection : <Link className="link" to={`/runs/${encodeURIComponent(contexte.injectionRunId)}`}>{contexte.injectionRunId}</Link> — {injection.resultat?.termine ? injection.resultat.resume ?? injection.resultat.statut : "en cours…"}</p>}
        {injection.erreur && <div role="alert" className="alert alert-error text-sm">{injection.erreur}</div>}
        {injection.resultat?.resultat?.erreur && <div role="alert" className="alert alert-error text-sm">{injection.resultat.resultat.erreur.message}</div>}
        {injection.resultat?.termine && injection.resultat.statut !== "succeeded" && <div role="alert" className="alert alert-error text-sm">L'injection a échoué.</div>}
        <div><button className="btn btn-ghost" onClick={fermer}><RotateCcw size={16} />Terminer</button></div>
      </div>}
    </section>
  );
}
