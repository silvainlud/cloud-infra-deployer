// En-tête discret et extensible des pages Liens Coolify et Confirmations : une ligne mince (titre, petites pastilles, actions),
// un chevron pour déplier le détail (équipes Coolify, brouillon, dépôt, dernière pull request).
import { ChevronDown } from "lucide-react";
import { useState, type ReactNode } from "react";
import { FilArianeHero } from "./FilAriane";

export interface Pastille { id: string; label: string; valeur?: number | string; ton?: "ok" | "warn" | "bad" | "info" | "muted"; chargement?: boolean; testId?: string; data?: Record<string, string | number> }

const TON: Record<NonNullable<Pastille["ton"]>, string> = { ok: "badge-success badge-soft", warn: "badge-warning badge-soft", bad: "badge-error badge-soft", info: "badge-primary badge-soft", muted: "badge-ghost" };

export default function EnTete({ icon: Icon, titre, pastilles, actions, children, testId = "entete", ouvert = false }: {
  icon: typeof ChevronDown; titre: string; pastilles: Pastille[]; actions?: ReactNode; children?: ReactNode; testId?: string; ouvert?: boolean;
}) {
  const [open, setOpen] = useState(ouvert);
  return (
    <header className="rounded-box border border-base-300 bg-base-100" data-testid={testId} data-ouvert={open ? "oui" : "non"}>
      <div className="px-3 pt-1.5"><FilArianeHero /></div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 pb-1.5 pt-0.5 min-h-10">
        <h1 className="text-sm font-semibold flex items-center gap-1.5 shrink-0"><Icon size={15} className="text-base-content/60" /> {titre}</h1>
        <div className="flex flex-wrap items-center gap-1.5 min-w-0 flex-1" data-testid={`${testId}-pastilles`}>
          {pastilles.map((p) => (
            <span key={p.id} className={`badge badge-sm gap-1 ${TON[p.ton ?? "muted"]}`} data-testid={p.testId} data-pastille={p.id} {...Object.fromEntries(Object.entries(p.data ?? {}).map(([k, v]) => [`data-${k}`, v]))}>
              {p.chargement && <span className="loading loading-spinner loading-xs" />}
              {p.valeur !== undefined && <strong>{p.valeur}</strong>} {p.label}
            </span>
          ))}
        </div>
        {actions && <div className="flex items-center gap-2 shrink-0">{actions}</div>}
        {children && (
          <button className="btn btn-ghost btn-xs btn-square" aria-expanded={open} aria-label={open ? "Replier le détail" : "Déplier le détail"} onClick={() => setOpen(!open)} data-testid="entete-deplier">
            <ChevronDown size={14} className={`transition-transform ${open ? "rotate-180" : ""}`} />
          </button>
        )}
      </div>
      {open && children && <div className="border-t border-base-300 px-3 py-2 space-y-2 text-sm" data-testid="entete-detail">{children}</div>}
    </header>
  );
}
