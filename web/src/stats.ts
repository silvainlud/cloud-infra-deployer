// Calculs du tableau de bord et des exécutions : bilans par fenêtre de temps, médiane, histogramme horaire, activité par pipeline.
// Tout vient de `GET /api/tasks` : aucun agrégat côté serveur.
import type { RunStatus, RunSummary } from "./types";

export const HOUR = 3_600_000;
export const DAY = 24 * HOUR;

export const STATUTS: { id: RunStatus; label: string }[] = [
  { id: "running", label: "En cours" }, { id: "succeeded", label: "Réussi" }, { id: "failed", label: "Échec" }, { id: "interrupted", label: "Interrompue" },
];

/** Périodes prédéfinies (relatives à l'instant de la requête) ; `perso` utilise les dates `depuis` / `avant`. */
export const PERIODES: { id: string; label: string; ms: number | null }[] = [
  { id: "1h", label: "Dernière heure", ms: HOUR }, { id: "24h", label: "24 heures", ms: DAY }, { id: "7j", label: "7 jours", ms: 7 * DAY },
  { id: "30j", label: "30 jours", ms: 30 * DAY }, { id: "tout", label: "Tout l'historique", ms: null },
];

export const ORIGINES: { id: string; label: string }[] = [
  { id: "manual", label: "Interface web" }, { id: "github", label: "Workflow GitHub" }, { id: "schedule", label: "Planificateur" }, { id: "webhook", label: "Webhook" }, { id: "api", label: "API directe" },
];

export function median(xs: number[]): number | null {
  if (xs.length === 0) return null;
  const s = [...xs].sort((a, b) => a - b), m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

export function durationMs(t: RunSummary): number | null {
  if (!t.finished_at) return null;
  const d = new Date(t.finished_at).getTime() - new Date(t.started_at).getTime();
  return Number.isFinite(d) && d >= 0 ? d : null;
}

export function fmtMs(ms: number | null): string {
  if (ms === null) return "—";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`;
  const m = Math.floor(ms / 60_000), s = Math.round((ms % 60_000) / 1000);
  if (m < 60) return s ? `${m} min ${s} s` : `${m} min`;
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")}`;
}

export interface Bilan { total: number; succeeded: number; failed: number; interrupted: number; running: number; medianMs: number | null; rate: number | null }

/** Bilan d'une liste de tâches : décomptes par état, durée médiane des tâches terminées (réussies ou en échec), taux de réussite des tâches finies. */
export function bilan(tasks: RunSummary[]): Bilan {
  const c = { succeeded: 0, failed: 0, interrupted: 0, running: 0 };
  const durs: number[] = [];
  for (const t of tasks) {
    c[t.status] += 1;
    if (t.status === "succeeded" || t.status === "failed") { const d = durationMs(t); if (d !== null) durs.push(d); }
  }
  const done = c.succeeded + c.failed + c.interrupted;
  return { total: tasks.length, ...c, medianMs: median(durs), rate: done ? c.succeeded / done : null };
}

/** Tâches démarrées depuis `ms` millisecondes. */
export const within = (tasks: RunSummary[], now: number, ms: number) => tasks.filter((t) => now - new Date(t.started_at).getTime() <= ms);

export interface Bucket { start: number; ok: number; ko: number; other: number }
/** Histogramme horaire des `hours` dernières heures (la dernière barre est l'heure en cours). */
export function hourly(tasks: RunSummary[], now: number, hours = 24): Bucket[] {
  const end = Math.floor(now / HOUR) * HOUR + HOUR;
  const buckets: Bucket[] = Array.from({ length: hours }, (_, i) => ({ start: end - (hours - i) * HOUR, ok: 0, ko: 0, other: 0 }));
  for (const t of tasks) {
    const i = hours - 1 - Math.floor((end - 1 - new Date(t.started_at).getTime()) / HOUR);
    const b = buckets[i];
    if (!b) continue;
    if (t.status === "succeeded") b.ok++; else if (t.status === "failed") b.ko++; else b.other++;
  }
  return buckets;
}

export interface Activite { pipeline: string; total: number; ok: number; ko: number; other: number; last: RunSummary }
/** Activité par pipeline : décomptes et dernière tâche (les tâches arrivent des plus récentes aux plus anciennes). */
export function parPipeline(tasks: RunSummary[]): Activite[] {
  const m = new Map<string, Activite>();
  for (const t of tasks) {
    const a = m.get(t.pipeline) ?? { pipeline: t.pipeline, total: 0, ok: 0, ko: 0, other: 0, last: t };
    a.total++;
    if (t.status === "succeeded") a.ok++; else if (t.status === "failed") a.ko++; else a.other++;
    if (new Date(t.started_at) > new Date(a.last.started_at)) a.last = t;
    m.set(t.pipeline, a);
  }
  return [...m.values()].sort((a, b) => b.ko - a.ko || b.total - a.total || a.pipeline.localeCompare(b.pipeline));
}

/** Lien vers la liste filtrée des exécutions. */
export function execLink(f: Record<string, string | undefined>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(f)) if (v) p.set(k, v);
  const s = p.toString();
  return `/executions${s ? `?${s}` : ""}`;
}
