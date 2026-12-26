// Hero des pages Conformité (Liens Coolify, Confirmations) : fil d'Ariane, grande icône, titre, pastilles, actions,
// un chevron pour déplier le détail (équipes Coolify, brouillon, dépôt, dernière pull request).
import { ChevronDown } from "lucide-react";
import { useState, type ReactNode } from "react";
import { FilArianeHero } from "./FilAriane";

export interface Pastille { id: string; label: string; valeur?: number | string; ton?: "ok" | "warn" | "bad" | "info" | "muted"; chargement?: boolean; testId?: string; data?: Record<string, string | number> }

const TON: Record<NonNullable<Pastille["ton"]>, string> = { ok: "ok", warn: "warn", bad: "bad", info: "primary", muted: "neutre" };

export default function EnTete({ icon: Icon, titre, pastilles, actions, children, testId = "entete", ouvert = false }: {
  icon: typeof ChevronDown; titre: string; pastilles: Pastille[]; actions?: ReactNode; children?: ReactNode; testId?: string; ouvert?: boolean;
}) {
  const [open, setOpen] = useState(ouvert);
  return (
    <header className="ui-hero space-y-3" data-testid={testId} data-ouvert={open ? "oui" : "non"}>
      <div className="flex flex-wrap items-center gap-4">
        <div className="ui-hero-icone" aria-hidden><Icon size={30} strokeWidth={1.75} /></div>
        <div className="min-w-0 flex-1 space-y-1">
          <FilArianeHero />
          <h1 className="text-2xl font-bold tracking-tight leading-tight">{titre}</h1>
          <div className="flex flex-wrap items-center gap-1.5 min-w-0" data-testid={`${testId}-pastilles`}>
            {pastilles.map((p) => (
              <span key={p.id} className="ui-pastille" data-ton={TON[p.ton ?? "muted"]} data-testid={p.testId} data-pastille={p.id} {...Object.fromEntries(Object.entries(p.data ?? {}).map(([k, v]) => [`data-${k}`, v]))}>
                {p.chargement && <span className="loading loading-spinner loading-xs" />}
                {p.valeur !== undefined && <strong>{p.valeur}</strong>} {p.label}
              </span>
            ))}
          </div>
        </div>
        {actions && <div className="flex items-center gap-2 shrink-0">{actions}</div>}
        {children && (
          <button className="btn btn-ghost btn-sm btn-square" aria-expanded={open} aria-label={open ? "Replier le détail" : "Déplier le détail"} onClick={() => setOpen(!open)} data-testid="entete-deplier">
            <ChevronDown size={16} className={`transition-transform ${open ? "rotate-180" : ""}`} />
          </button>
        )}
      </div>
      {open && children && <div className="border-t border-base-300 pt-3 space-y-2 text-sm" data-testid="entete-detail">{children}</div>}
    </header>
  );
}
