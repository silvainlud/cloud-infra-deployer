// Types et état d'une route Traefik (déclarée dans un endpoint.md), partagés par la page et son panneau de détail.
export interface Route_ { stack: string; service: string | null; domaine: string | null; port: string | null; middlewares: string[]; reseau: "public" | "restreint_vpn"; auth: "aucune" | "oidc_forward_auth"; middlewares_inconnus: string[]; dns_headscale: boolean | null; etat?: "url" | "aucune_exposition" | "url_non_renseignee"; fichier?: string; espace_reserve?: string }

/** Gravité d'une route, pour la bande latérale : restreint = ok, public = info, à examiner (URL ou DNS manquant, middleware inconnu), non publiée = neutre. */
export type Accent = "ui-ok" | "ui-info" | "ui-examiner" | "ui-neutre";
export const accentRoute = (r: Route_): Accent =>
  r.etat === "aucune_exposition" ? "ui-neutre" : r.etat === "url_non_renseignee" || r.dns_headscale === false || r.middlewares_inconnus.length > 0 ? "ui-examiner" : r.reseau === "restreint_vpn" ? "ui-ok" : "ui-info";
