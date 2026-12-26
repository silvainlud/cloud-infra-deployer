// Entrées d'une pipeline : ce que la tâche a reçu (détail d'une exécution) et ce que la pipeline attend (fiche, avec un corps d'exemple).
// Aucun appel de plus : `GET /api/tasks/{id}` porte `params`, `GET /api/pipelines` porte `inputs`.
import { Check, ClipboardCopy, Info, TriangleAlert } from "lucide-react";
import { useState } from "react";
import type { Pipeline, PipelineInput, Run } from "../types";

/** Clés dont la valeur ne s'affiche jamais (le serveur n'en enregistre pas, ceci est une ceinture de sécurité). */
const SECRET = /(secret|token|jeton|password|passwd|mot_?de_?passe|api_?key|credential|authorization|private)/i;

const kindOf = (v: unknown) => (v === null ? "null" : Array.isArray(v) ? "array" : Number.isInteger(v) ? "integer" : typeof v);
const typeOk = (kind: string, v: unknown) => (kind === "boolean" ? typeof v === "boolean" : kind === "string" ? typeof v === "string" : kind === "integer" ? Number.isInteger(v) : kind === "object" ? v !== null && typeof v === "object" && !Array.isArray(v) : true);

function show(key: string, v: unknown): string {
  if (SECRET.test(key)) return "•••••• (masqué)";
  const s = typeof v === "string" ? v : JSON.stringify(v);
  return s.length > 400 ? `${s.slice(0, 400)}… (${s.length} caractères)` : s;
}

/** Valeur d'exemple d'une entrée, pour le corps de `POST /api/tasks`. */
function sample(i: PipelineInput): unknown {
  if (i.kind === "boolean") return false;
  if (i.kind === "integer") return 0;
  if (i.kind === "object") return {};
  return `<${i.name}>`;
}

export function exampleBody(p: Pipeline): string {
  const params = Object.fromEntries((p.inputs ?? []).filter((i) => i.required).map((i) => [i.name, sample(i)]));
  return JSON.stringify({ pipeline: p.id, params }, null, 2);
}

/** Verdict de validation d'une entrée reçue contre la déclaration de la pipeline (mêmes règles que le serveur). */
function verdict(key: string, v: unknown, spec?: PipelineInput[]): { ok: boolean; text: string } {
  if (!spec) return { ok: true, text: "—" };
  const d = spec.find((i) => i.name === key);
  if (!d) return { ok: false, text: "entrée inconnue" };
  return typeOk(d.kind, v) ? { ok: true, text: "conforme" } : { ok: false, text: `type ${d.kind} attendu, reçu ${kindOf(v)}` };
}

const ORIGINE: Record<string, string> = { manual: "interface web (session)", api: "appel direct de l'API", github: "workflow GitHub (jeton OIDC)", schedule: "planificateur", webhook: "webhook" };

/** Panneau « Entrées » du détail d'une exécution. `spec` est absent quand cette interface ne liste pas la pipeline (pipelines de workflow). */
export function EntreesRun({ run, spec }: { run: Run; spec?: Pipeline }) {
  const params = run.params && typeof run.params === "object" ? Object.entries(run.params) : [];
  const declared = spec?.inputs;
  const missing = (declared ?? []).filter((i) => i.required && !params.some(([k, v]) => k === i.name && v !== null));
  const bad = params.filter(([k, v]) => !verdict(k, v, declared).ok).length + missing.length;
  return (
    <section className="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" data-testid="entrees-run">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="font-semibold">Entrées</h2>
        <span className="badge badge-ghost badge-sm">{params.length}</span>
        {declared && (bad === 0
          ? <span className="badge badge-success badge-outline badge-sm gap-1" data-testid="entrees-validation"><Check size={12} />conformes à la pipeline</span>
          : <span className="badge badge-warning badge-sm gap-1" data-testid="entrees-validation"><TriangleAlert size={12} />{bad} écart{bad > 1 ? "s" : ""}</span>)}
      </div>
      <div className="text-xs text-base-content/70" data-testid="entrees-origine">
        Origine : {ORIGINE[run.trigger.kind] ?? run.trigger.kind} · acteur <span className="font-mono">{run.trigger.actor}</span>
      </div>
      {params.length === 0 && missing.length === 0
        ? <p className="text-sm text-base-content/60">Cette exécution n'a reçu aucune entrée.</p>
        : (
          <div className="grid gap-2 md:grid-cols-2">
            {params.map(([k, v]) => { const r = verdict(k, v, declared); return (
              <div key={k} className={`rounded border px-3 py-2 text-sm ${r.ok ? "border-base-300" : "border-warning/60"}`} data-testid="entree-recue" data-nom={k}>
                <div className="flex flex-wrap items-center gap-1.5"><span className="font-mono font-semibold">{k}</span><span className="badge badge-ghost badge-xs">{kindOf(v)}</span>{declared && <span className={`text-xs ${r.ok ? "text-base-content/60" : "text-warning"}`}>{r.text}</span>}</div>
                <div className="font-mono text-xs break-all whitespace-pre-wrap mt-1">{show(k, v)}</div>
              </div>
            ); })}
            {missing.map((i) => (
              <div key={i.name} className="rounded border border-warning/60 px-3 py-2 text-sm" data-testid="entree-manquante">
                <span className="font-mono font-semibold">{i.name}</span> <span className="text-warning text-xs">requise, absente</span>
              </div>
            ))}
          </div>
        )}
      {!spec && <p className="flex items-center gap-1.5 text-xs text-base-content/60"><Info size={13} />Cette interface ne liste pas la pipeline « {run.pipeline} » : les entrées sont affichées sans contrôle de déclaration.</p>}
    </section>
  );
}

export function CopierCorps({ text }: { text: string }) {
  const [done, setDone] = useState(false);
  return (
    <button type="button" className="btn btn-ghost btn-xs gap-1" data-testid="copier-corps" onClick={() => { void navigator.clipboard?.writeText(text); setDone(true); setTimeout(() => setDone(false), 1500); }}>
      {done ? <Check size={13} /> : <ClipboardCopy size={13} />}{done ? "Copié" : "Copier"}
    </button>
  );
}

/** Fiche des entrées attendues par une pipeline, avec un corps d'exemple pour `POST /api/tasks`. */
export function FicheEntrees({ p }: { p: Pipeline }) {
  const inputs = p.inputs ?? [];
  const body = exampleBody(p);
  return (
    <details className="collapse collapse-arrow border border-base-300 bg-base-200/40" data-testid={`entrees-${p.id}`}>
      <summary className="collapse-title min-h-0 py-2 text-sm font-medium">Entrées ({inputs.length}){inputs.some((i) => i.required) ? " · obligatoires" : ""}</summary>
      <div className="collapse-content space-y-3">
        {inputs.length === 0 ? <p className="text-sm text-base-content/60">Cette pipeline n'accepte aucune entrée.</p> : (
          <ul className="divide-y divide-base-300 text-sm" aria-label="Entrées attendues">
            {inputs.map((i) => (
              <li key={i.name} className="py-1.5 grid gap-x-3 gap-y-0.5 sm:grid-cols-[14rem_1fr]" data-testid="entree-attendue">
                <div className="flex flex-wrap items-center gap-1.5"><span className="font-mono font-semibold">{i.name}</span><span className="badge badge-ghost badge-xs">{i.kind}</span>{i.required ? <span className="badge badge-warning badge-xs">obligatoire</span> : <span className="text-xs text-base-content/50">facultative</span>}</div>
                <div className="text-base-content/70">{i.description}</div>
              </li>
            ))}
          </ul>
        )}
        <div>
          <div className="flex items-center justify-between"><span className="text-xs font-semibold uppercase text-base-content/60">Corps de <code className="normal-case">POST /api/tasks</code></span><CopierCorps text={body} /></div>
          <pre className="bg-neutral text-neutral-content rounded p-2 text-xs overflow-x-auto" data-testid="corps-exemple">{body}</pre>
          {inputs.some((i) => !i.required) && <p className="text-xs text-base-content/60 mt-1">Seules les entrées obligatoires figurent dans l'exemple ; les autres sont facultatives.</p>}
        </div>
      </div>
    </details>
  );
}
