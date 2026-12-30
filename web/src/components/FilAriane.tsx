// Fil d'Ariane unique, rendu par le layout (App.tsx) sous la barre mobile : section de la navbar > page > détail,
// calculé depuis la route courante. Les pages de détail peuvent préciser le dernier libellé avec useFilAriane(libellé) ;
// à défaut, le segment d'URL est utilisé.
import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { Link, useLocation } from "react-router-dom";

/** Un maillon : sans `to`, c'est du texte (section de la navbar) ; le dernier est la page courante. */
export interface Maillon { label: string; to?: string }

export const SECTION = { deploiement: "Déploiement", infrastructure: "Infrastructure", conformite: "Conformité", documentation: "Documentation" } as const;

/** Pages à plat (même regroupement que la Sidebar). */
const PAGES: Record<string, [string, string]> = {
  "/applications": [SECTION.deploiement, "Applications"], "/pipelines": [SECTION.deploiement, "Pipelines"], "/executions": [SECTION.deploiement, "Exécutions"],
  "/sauvegardes": [SECTION.infrastructure, "Sauvegardes"], "/traefik": [SECTION.infrastructure, "Traefik"], "/crons": [SECTION.infrastructure, "Crons"],
  "/diagramme": [SECTION.infrastructure, "Diagramme réseau"], "/keycloak": [SECTION.infrastructure, "Keycloak"], "/clusters": [SECTION.infrastructure, "Clusters"],
  "/liens-coolify": [SECTION.conformite, "Liens Coolify"], "/images-docker": [SECTION.conformite, "Images Docker"], "/confirmations": [SECTION.conformite, "Confirmations"],
  "/documentation": [SECTION.documentation, "Documentation"],
};
const VALIDER = "Valider le brouillon";

/** Chemin d'une route ; `detail` : libellé fourni par la page (nom de namespace…). */
export function cheminDe(pathname: string, detail?: string): Maillon[] {
  const p = pathname.replace(/\/+$/, "") || "/";
  if (p === "/") return [{ label: "Tableau de bord" }];
  if (p === "/documentation") return [{ label: SECTION.documentation }, { label: "Choisir une documentation" }];
  if (p.startsWith("/documentation/lire/")) return [{ label: SECTION.documentation, to: "/documentation" }, { label: detail ?? "Lire la documentation" }];
  const flat = PAGES[p];
  if (flat) return detail ? [{ label: flat[0] }, { label: flat[1], to: p }, { label: detail }] : [{ label: flat[0] }, { label: flat[1] }];
  if (p === "/images-docker/assistant") return [{ label: SECTION.conformite }, { label: "Images Docker", to: "/images-docker" }, { label: "Préciser des versions" }];
  if (p.startsWith("/images-docker/")) return [{ label: SECTION.conformite }, { label: "Images Docker", to: "/images-docker" }, { label: detail ?? decodeURIComponent(p.slice("/images-docker/".length)) }];
  const run = /^\/runs\/([^/]+)$/.exec(p);
  if (run) return [{ label: SECTION.deploiement }, { label: "Exécutions", to: "/executions" }, { label: detail ?? decodeURIComponent(run[1]) }];
  const [, racine, reste] = /^(\/[^/]+)\/([^/]+)$/.exec(p) ?? [];
  const parent = racine ? PAGES[racine] : undefined;
  if (parent && reste) {
    const fin = reste === "valider" ? VALIDER : reste === "lier" ? "Lier des stacks" : detail ?? decodeURIComponent(reste);
    return [{ label: parent[0] }, { label: parent[1], to: racine }, { label: fin }];
  }
  return [{ label: decodeURIComponent(p.slice(1)) }];
}

const Ctx = createContext<{ detail?: string; setDetail: (d?: string) => void }>({ setDetail: () => {} });

export function FilArianeProvider({ children }: { children: ReactNode }) {
  const [detail, setDetail] = useState<string>();
  const v = useMemo(() => ({ detail, setDetail }), [detail]);
  return <Ctx.Provider value={v}>{children}</Ctx.Provider>;
}

/** Une page de détail précise le dernier maillon (undefined : segment d'URL). Remis à zéro au démontage. */
export function useFilAriane(detail?: string) {
  const { setDetail } = useContext(Ctx);
  useEffect(() => { setDetail(detail); return () => setDetail(undefined); }, [detail, setDetail]);
}

export function FilAriane({ chemin }: { chemin: Maillon[] }) {
  return (
    <nav aria-label="Fil d'Ariane" className="ui-ariane text-sm breadcrumbs py-0" data-testid="fil-ariane"><ul>
      {chemin.map((m, i) => {
        const dernier = i === chemin.length - 1;
        return <li key={i}>{dernier ? <span aria-current="page" className="font-medium">{m.label}</span> : m.to ? <Link to={m.to}>{m.label}</Link> : <span>{m.label}</span>}</li>;
      })}
    </ul></nav>
  );
}

/** Fil de la route courante, rendu dans un hero (PageHero, EnTete) : c'est le seul endroit où il s'affiche. */
export function FilArianeHero() {
  const { pathname } = useLocation();
  const { detail } = useContext(Ctx);
  return <FilAriane chemin={cheminDe(pathname, detail)} />;
}
