import { api, type StepUpPreparation } from "./api";

export interface StepUpContext {
  preparation: StepUpPreparation;
  retour: string;
  variables: string[];
  runId?: string;
  soumissionEnCours?: boolean;
  injectionRunId?: string;
  injectionEnCours?: boolean;
  wizard?: "keycloak-plan";
}

const key = (id: string) => `deployer-step-up-${id}`;

export function lireStepUp(id: string): StepUpContext | null {
  const raw = sessionStorage.getItem(key(id));
  if (!raw) return null;
  return JSON.parse(raw) as StepUpContext;
}

export function enregistrerStepUp(context: StepUpContext) {
  sessionStorage.setItem(key(context.preparation.id), JSON.stringify(context));
}

export function supprimerStepUp(id: string) {
  sessionStorage.removeItem(key(id));
}

export async function creerIntentionStepUp(pipeline: string, params: Record<string, unknown>, retour: string, variables: string[] = []): Promise<StepUpContext> {
  const preparation = await api.stepUpStart(pipeline, params);
  const context = { preparation, retour, variables };
  enregistrerStepUp(context);
  return context;
}

export async function preparerStepUp(pipeline: string, params: Record<string, unknown>, retour: string, variables: string[] = []) {
  const { preparation } = await creerIntentionStepUp(pipeline, params, retour, variables);
  window.location.assign(`/step-up?prepare=${encodeURIComponent(preparation.id)}`);
}
