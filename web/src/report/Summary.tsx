import { ArrowUpRight, CircleAlert, CirclePlus, CircleSlash, FileText, GitBranch, Link2, RefreshCw, TriangleAlert, CircleCheck, Trash2 } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import type { Run, StepElement, StepReport, StepStatus } from "../types";

/** Un élément et l'étape qui l'a produit. */
export interface Row { e: StepElement; step: string }
export const rowsOf = (steps: StepReport[]): Row[] => steps.flatMap((s) => (s.elements ?? []).map((e) => ({ e, step: s.name })));

const ACTIONS: Record<string, { label: string; icon: ReactNode; cls: string }> = {
  créé: { label: "créés", icon: <CirclePlus size={16} />, cls: "text-success" },
  "mis à jour": { label: "mis à jour", icon: <RefreshCw size={16} />, cls: "text-info" },
  inchangé: { label: "inchangés", icon: <CircleSlash size={16} />, cls: "text-base-content/60" },
  orphelin: { label: "orphelins", icon: <Trash2 size={16} />, cls: "text-warning" },
  supprimé: { label: "supprimés", icon: <Trash2 size={16} />, cls: "text-warning" },
};
const norm = (a: string) => a.toLowerCase();

/** Bilan chiffré : par action pour les éléments sans problème, puis échecs et avertissements. */
export function Tally({ run }: { run: Run }) {
  const rows = rowsOf(run.report?.steps ?? []);
  const counts = new Map<string, number>();
  rows.filter((r) => r.e.status === "ok").forEach((r) => counts.set(norm(r.e.action), (counts.get(norm(r.e.action)) ?? 0) + 1));
  const failed = rows.filter((r) => r.e.status === "failed").length;
  const warn = rows.filter((r) => r.e.status === "warning").length;
  const tiles: { k: string; n: number; label: string; icon: ReactNode; cls: string }[] = [];
  if (failed) tiles.push({ k: "echec", n: failed, label: "en échec", icon: <CircleAlert size={16} />, cls: "text-error" });
  if (warn) tiles.push({ k: "avert", n: warn, label: "avertissements", icon: <TriangleAlert size={16} />, cls: "text-warning" });
  for (const [a, n] of counts) {
    const m = ACTIONS[a];
    tiles.push({ k: a, n, label: m?.label ?? a, icon: m?.icon ?? <CircleCheck size={16} />, cls: m?.cls ?? "text-success" });
  }
  if (!tiles.length) return null;
  return (
    <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-6 gap-3" data-testid="bilan">
      {tiles.map((t) => (
        <div key={t.k} className="rounded-box border border-base-300 bg-base-100 px-4 py-3">
          <div className={`flex items-center gap-1.5 text-xs ${t.cls}`}>{t.icon}{t.label}</div>
          <div className="text-2xl font-semibold tabular-nums">{t.n}</div>
        </div>
      ))}
    </div>
  );
}

const TYPE_LABEL: Record<string, string> = { databasus: "Databasus", zerobyte: "Zerobyte", healthchecks: "Healthchecks", coolify: "Coolify", diagramme: "Diagramme", depot: "Dépôt", run: "Exécution" };

export function LinkChip({ l }: { l: NonNullable<StepElement["liens"]>[number] }) {
  const internal = l.url.startsWith("/");
  const cls = "badge badge-outline badge-sm gap-1 hover:bg-base-200";
  const inner = <>{l.type === "depot" ? <GitBranch size={12} /> : internal ? <Link2 size={12} /> : <ArrowUpRight size={12} />}{l.libelle}</>;
  return internal
    ? <Link to={l.url} className={cls} title={TYPE_LABEL[l.type] ?? l.type}>{inner}</Link>
    : <a href={l.url} target="_blank" rel="noreferrer noopener" className={cls} title={TYPE_LABEL[l.type] ?? l.type}>{inner}</a>;
}

/** Piste de correction lisible d'après la cause (jamais de secret : la cause est déjà masquée côté serveur). */
export function hint(detail: string | undefined): string | null {
  const d = (detail ?? "").toLowerCase();
  if (!d) return null;
  if (d.includes("page html")) return "Le service répond une page web : vérifier l'adresse (schéma https://), le proxy ou une redirection vers la connexion.";
  if (d.includes("décodage") || d.includes("champ ")) return "La réponse n'a pas la forme attendue : probablement une nouvelle version de l'outil ; comparer avec le contrat du client.";
  if (d.includes("401") || d.includes("403") || d.includes("unauthorized")) return "Accès refusé : vérifier la clé d'API ou le compte de service de l'outil.";
  if (d.includes("injoignable") || d.includes("refused") || d.includes("timeout") || d.includes("délai")) return "Service injoignable : vérifier qu'il tourne, l'adresse et le réseau (Headscale).";
  if (d.includes("orphelin")) return "Ressource marquée cloud-infra-deployer sans job correspondant : supprimable avec --supprimer-orphelins.";
  return null;
}

function Card({ r }: { r: Row }) {
  const { e } = r;
  const tone = e.status === "failed" ? "border-error/60 bg-error/5" : e.status === "warning" ? "border-warning/60 bg-warning/5" : "border-base-300 bg-base-100";
  const h = e.status !== "ok" ? hint(e.detail) : null;
  return (
    <div className={`rounded-box border px-3 py-2 ${tone}`} data-testid="carte-element" data-status={e.status}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="badge badge-ghost badge-sm">{e.kind}</span>
        <span className="font-mono text-sm break-all">{e.key}</span>
        <span className="text-xs text-base-content/60">{e.action}</span>
      </div>
      {e.detail && <p className={`mt-1 text-sm ${e.status === "failed" ? "text-error" : e.status === "warning" ? "text-warning" : "text-base-content/70"}`}>{e.detail}</p>}
      {h && <p className="mt-1 text-xs text-base-content/70">Piste : {h}</p>}
      {e.liens && e.liens.length > 0 && <div className="mt-2 flex flex-wrap gap-1.5">{e.liens.map((l, i) => <LinkChip key={i} l={l} />)}</div>}
    </div>
  );
}

const ORDER: StepStatus[] = ["failed", "warning", "ok"];
const TITLE: Record<StepStatus, string> = { failed: "Échecs", warning: "Avertissements", ok: "Traités sans problème" };

/** Éléments en cartes : échecs puis avertissements, puis le reste regroupé par namespace ; le reste est replié au-delà de 12 cartes. */
export function ElementCards({ rows }: { rows: Row[] }) {
  if (!rows.length) return <p className="text-sm text-base-content/60">Aucun élément détaillé pour cette exécution : consulter l'onglet Flow ou Logs.</p>;
  return (
    <div className="space-y-5">
      {ORDER.map((st) => {
        const part = rows.filter((r) => r.e.status === st);
        if (!part.length) return null;
        const byNs = new Map<string, Row[]>();
        part.forEach((r) => byNs.set(r.e.namespace || "", [...(byNs.get(r.e.namespace || "") ?? []), r]));
        return (
          <section key={st} className="space-y-3" data-testid={`groupe-${st}`}>
            <h3 className="font-semibold flex items-center gap-2">{TITLE[st]} <span className="badge badge-sm">{part.length}</span></h3>
            {[...byNs].map(([ns, list]) => (
              <details key={ns} open={st !== "ok" || list.length <= 12} className="space-y-2">
                <summary className="cursor-pointer text-sm text-base-content/70">{ns ? `Namespace ${ns}` : "Sans namespace"} · {list.length}</summary>
                <div className="grid gap-2 md:grid-cols-2 xl:grid-cols-3 mt-2">{list.map((r, i) => <Card key={i} r={r} />)}</div>
              </details>
            ))}
          </section>
        );
      })}
    </div>
  );
}

export function FileLine({ path }: { path: string }) {
  return <span className="inline-flex items-center gap-1 font-mono text-xs"><FileText size={12} />{path}</span>;
}
