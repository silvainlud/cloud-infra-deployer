// En-tête commun des pages (dégradé discret, grande icône, titre, sous-titre, actions à droite) et état vide illustré.
import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { FilArianeHero } from "./FilAriane";

export function PageHero({ icon: Icon, visuel, titre, sousTitre, children, actions, testId }: { icon?: LucideIcon; visuel?: ReactNode; titre: ReactNode; sousTitre?: ReactNode; children?: ReactNode; actions?: ReactNode; testId?: string }) {
  return (
    <header className="ui-hero flex flex-wrap items-center gap-4" data-testid={testId}>
      {visuel ?? (Icon && <div className="ui-hero-icone" aria-hidden><Icon size={30} strokeWidth={1.75} /></div>)}
      <div className="min-w-0">
        <FilArianeHero />
        <h1 className="text-2xl font-bold tracking-tight leading-tight">{titre}</h1>
        {sousTitre && <p className="text-sm text-base-content/70">{sousTitre}</p>}
      </div>
      {children}
      {actions && <div className="flex flex-wrap items-center gap-2 ml-auto">{actions}</div>}
    </header>
  );
}

export function EtatVide({ icon: Icon, titre, children, testId }: { icon: LucideIcon; titre: string; children?: ReactNode; testId?: string }) {
  return (
    <div className="ui-vide flex flex-col items-center gap-3 px-6 py-10 text-center" data-testid={testId}>
      <div className="ui-vide-icone grid place-items-center size-14 rounded-full" aria-hidden><Icon size={28} strokeWidth={1.75} /></div>
      <h2 className="text-lg font-semibold">{titre}</h2>
      {children && <div className="text-sm text-base-content/70 max-w-prose">{children}</div>}
    </div>
  );
}

export type TonPastille = "primary" | "ok" | "warn" | "bad" | "info" | "neutre";
export function PastilleUi({ ton = "neutre", icon: Icon, children, testId }: { ton?: TonPastille; icon?: LucideIcon; children: ReactNode; testId?: string }) {
  return <span className="ui-pastille" data-ton={ton} data-testid={testId}>{Icon && <Icon size={12} aria-hidden />}{children}</span>;
}
