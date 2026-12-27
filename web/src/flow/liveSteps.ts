import type { Run, StepReport, StepStatus } from "../types";

/** Statut d'une étape vue en direct : les trois issues du rapport, plus « en cours » (étape ouverte, pas encore dans le rapport). */
export type LiveStatus = StepStatus | "running";
export interface StepView extends Omit<StepReport, "status"> { status: LiveStatus }

/**
 * Étapes d'une tâche telles que la supervision les montre : celles du rapport (déjà terminées) puis, tant que la tâche tourne,
 * celles qui ont tracé « début » sans être refermées. Le serveur n'a pas à annoncer l'étape en cours : elle se lit dans les traces.
 */
export function stepViews(run: Run, now: number): StepView[] {
  const done: StepView[] = run.report?.steps ?? [];
  if (run.status !== "running") return done;
  const known = new Set(done.map((s) => s.name));
  const out: StepView[] = [...done];
  for (const e of run.events) {
    if (e.message !== "début" || known.has(e.step)) continue;
    known.add(e.step);
    const at = new Date(e.at).getTime();
    out.push({ name: e.step, status: "running", duration_ms: Math.max(0, now - at), detail: "en cours", started_at: e.at });
  }
  return out;
}
