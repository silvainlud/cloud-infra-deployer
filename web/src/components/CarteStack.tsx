// Carte générique « ressource » (même langage que les cartes Keycloak et Sauvegardes) : tuile d'icône, titre cliquable
// (lien étendu sur toute la carte), sous-titre, corps encadré, pied séparé. Les actions du haut et du pied restent cliquables (z-10).
import { Network, TriangleAlert } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";

export type TonCarte = "ui-ok" | "ui-examiner" | "ui-info" | "ui-erreur" | "ui-neutre";

export default function CarteStack({ id, icone, titre, sousTitre, accent = "ui-neutre", alerte, chargement, diagramme, bordure, onOpen, corps, pied, testId, data }: {
  id: string; icone: ReactNode; titre: string; sousTitre?: ReactNode; accent?: TonCarte; alerte?: boolean; chargement?: boolean;
  /** Ressource à montrer dans le diagramme (`<serveur>/<stack>`). */
  diagramme?: string; /** Couleur CSS de la bordure gauche (remplace celle de l'accent). */ bordure?: string; onOpen?: () => void; corps?: ReactNode; pied?: ReactNode; testId?: string; data?: Record<string, string>;
}) {
  const hid = `carte-${id.replace(/\W/g, "-")}`;
  const donnees = Object.fromEntries(Object.entries(data ?? {}).map(([k, v]) => [`data-${k}`, v]));
  return (
    <article className={`card relative ui-entree bg-base-100 border border-base-300 ui-carte focus-within:ring-2 ring-primary ${accent}`} aria-labelledby={hid} style={bordure ? { borderLeftColor: bordure } : undefined} data-testid={testId} {...donnees}>
      <div className="card-body p-4 gap-3">
        <div className="flex items-center gap-3">
          <div className="grid place-items-center size-12 shrink-0 rounded-2xl bg-base-200 ring-1 ring-base-300 shadow-sm" aria-hidden>{icone}</div>
          <div className="min-w-0 flex-1">
            <h3 className="leading-tight truncate">
              {onOpen
                ? <button type="button" id={hid} className="text-left font-semibold truncate max-w-full cursor-pointer after:absolute after:inset-0 after:content-[''] after:rounded-[inherit] focus-visible:outline-none" aria-haspopup="dialog" onClick={onOpen} title={titre}>{titre}</button>
                : <span id={hid} className="font-semibold" title={titre}>{titre}</span>}
            </h3>
            {sousTitre && <div className="text-xs text-base-content/60 truncate">{sousTitre}</div>}
          </div>
          {chargement && <span className="loading loading-spinner loading-xs shrink-0" role="status" aria-label="Lecture en cours" />}
          {alerte && <TriangleAlert size={15} className="text-error shrink-0" aria-label="Demande attention" />}
          {diagramme && <Link className="btn btn-ghost btn-xs btn-square relative z-10" to={`/diagramme?focus=${encodeURIComponent(diagramme)}`} aria-label={`Voir ${diagramme} dans le diagramme`}><Network size={14} /></Link>}
        </div>
        {corps && <div className="rounded-box bg-base-200/40 ring-1 ring-base-300/60 p-2.5">{corps}</div>}
        {pied && <div className="flex flex-wrap items-center gap-1.5 pt-2 border-t border-base-300/70 min-h-9">{pied}</div>}
      </div>
    </article>
  );
}
