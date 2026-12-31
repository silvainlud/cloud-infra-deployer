// Droits d'un groupe rangés par section : une carte par section, un interrupteur par droit avec une pastille Lecture / Action / Administration.
// Cocher une action coche aussi la lecture de la section (le serveur fait de même) ; décocher la lecture décoche les actions.
import { Boxes, DatabaseBackup, FileCheck2, History, KeyRound, Network, Package, Rocket, Timer, type LucideIcon } from "lucide-react";
import type { DroitAcces } from "../accesApi";

const SECTIONS: Record<string, { libelle: string; icone: LucideIcon }> = {
  applications: { libelle: "Applications", icone: Package },
  executions: { libelle: "Exécutions", icone: History },
  backups: { libelle: "Sauvegardes", icone: DatabaseBackup },
  diagram: { libelle: "Diagramme", icone: Network },
  keycloak: { libelle: "Keycloak", icone: KeyRound },
  clusters: { libelle: "Clusters", icone: Boxes },
  "docker-images": { libelle: "Images Docker", icone: FileCheck2 },
  crons: { libelle: "Crons", icone: Timer },
};
export const sectionDe = (nom: string) => nom.split(".")[0];
export const niveauDe = (nom: string): "read" | "operate" | "admin" => (nom.endsWith(".read") ? "read" : nom.endsWith(".admin") ? "admin" : "operate");
const NIVEAU = { read: { libelle: "Lecture", ton: "info" }, operate: { libelle: "Action", ton: "warn" }, admin: { libelle: "Administration", ton: "bad" } } as const;

/** Ajoute/retire un droit en gardant la cohérence lecture ⇄ actions de la section. */
export function basculerDroit(choix: string[], nom: string, coche: boolean): string[] {
  const sec = sectionDe(nom);
  const set = new Set(choix);
  if (coche) { set.add(nom); if (niveauDe(nom) !== "read") set.add(`${sec}.read`); }
  else { set.delete(nom); if (niveauDe(nom) === "read") [...set].filter((x) => sectionDe(x) === sec).forEach((x) => set.delete(x)); }
  return [...set];
}

export default function DroitsParSection({ catalogue, choix, onChange, lecture = false }: { catalogue: DroitAcces[]; choix: string[]; onChange?: (c: string[]) => void; lecture?: boolean }) {
  const sections = new Map<string, DroitAcces[]>();
  catalogue.forEach((c) => sections.set(sectionDe(c.nom), [...(sections.get(sectionDe(c.nom)) ?? []), c]));
  const entrees = [...sections.entries()].filter(([, items]) => !lecture || items.some((c) => choix.includes(c.nom)));
  if (entrees.length === 0) return <p className="text-sm text-base-content/60">Aucun droit.</p>;
  return (
    <div className="grid gap-3 md:grid-cols-2" data-testid="droits-par-section">
      {entrees.map(([sec, items]) => {
        const meta = SECTIONS[sec] ?? { libelle: sec, icone: Rocket };
        const Icone = meta.icone;
        const actifs = items.filter((c) => choix.includes(c.nom)).length;
        return (
          <fieldset key={sec} className={`rounded-box border p-4 transition-colors ${actifs > 0 ? "border-primary/40 bg-primary/5" : "border-base-300 bg-base-100"}`}>
            <legend className="sr-only">{meta.libelle}</legend>
            <div className="mb-2 flex items-center gap-2.5">
              <span className="grid place-items-center size-8 rounded-lg bg-base-200 text-base-content/70" aria-hidden><Icone size={16} /></span>
              <span className="font-semibold">{meta.libelle}</span>
              <span className="ml-auto text-xs text-base-content/50">{lecture ? `${actifs} droit${actifs > 1 ? "s" : ""}` : `${actifs}/${items.length}`}</span>
            </div>
            <ul className="space-y-1">
              {items.filter((c) => !lecture || choix.includes(c.nom)).map((c) => {
                const n = NIVEAU[niveauDe(c.nom)];
                return (
                  <li key={c.nom}>
                    <label className={`flex items-start gap-3 rounded-lg px-2 py-1.5 ${lecture ? "" : "cursor-pointer hover:bg-base-200/60"}`}>
                      {!lecture && <input type="checkbox" className="toggle toggle-sm toggle-primary mt-0.5 shrink-0" checked={choix.includes(c.nom)} onChange={(e) => onChange?.(basculerDroit(choix, c.nom, e.target.checked))} aria-label={c.nom} />}
                      <span className="min-w-0 flex-1">
                        <span className="flex flex-wrap items-center gap-2"><span className="ui-pastille" data-ton={n.ton}>{n.libelle}</span><code className="text-xs text-base-content/60">{c.nom}</code></span>
                        <span className="block text-xs text-base-content/60 mt-0.5">{c.description}</span>
                      </span>
                    </label>
                  </li>
                );
              })}
            </ul>
          </fieldset>
        );
      })}
    </div>
  );
}
